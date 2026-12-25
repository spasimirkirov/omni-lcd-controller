//! Reads the CPU temperature through PawnIO (https://pawnio.eu), a signed driver that
//! only runs modules signed by its author. The two modules used here can read
//! registers of AMD and Intel processors; this file only asks for temperatures.

use std::arch::x86_64::__cpuid;
use std::ffi::CStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use omni_lcd::cpu_service::Access;
use windows_sys::Win32::Foundation::{
    CloseHandle, FARPROC, FreeLibrary, HANDLE, HMODULE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

type Open = unsafe extern "system" fn(*mut HANDLE) -> i32;
type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> i32;
type Execute = unsafe extern "system" fn(
    HANDLE,
    *const std::ffi::c_char,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type Close = unsafe extern "system" fn(HANDLE) -> i32;

/// An open module of the driver.
pub struct Module {
    library: HMODULE,
    handle: HANDLE,
    execute: Execute,
    close: Close,
}

impl Module {
    fn load(file: &str) -> Result<Self> {
        let program = std::env::current_exe()?;
        let blob = std::fs::read(program.with_file_name(file)).context(file.to_owned())?;
        let path = folder().join("PawnIOLib.dll");
        ensure!(path.is_file(), "PawnIO is not installed");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the full path of a file only administrators can change. The function
        // types are those of PawnIOLib.h.
        unsafe {
            let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
            let library = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags);
            if library.is_null() {
                return Err(std::io::Error::last_os_error()).context("PawnIOLib.dll");
            }
            let find = |name: &CStr| -> FARPROC { GetProcAddress(library, name.as_ptr().cast()) };
            let functions = (
                find(c"pawnio_open"),
                find(c"pawnio_load"),
                find(c"pawnio_execute"),
                find(c"pawnio_close"),
            );
            let (Some(open), Some(load), Some(execute), Some(close)) = functions else {
                FreeLibrary(library);
                bail!("PawnIOLib.dll is not complete");
            };
            let open = std::mem::transmute::<unsafe extern "system" fn() -> isize, Open>(open);
            let load = std::mem::transmute::<unsafe extern "system" fn() -> isize, Load>(load);
            let execute =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, Execute>(execute);
            let close = std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(close);
            let mut handle = std::ptr::null_mut();
            let result = open(&mut handle);
            if result < 0 {
                FreeLibrary(library);
                bail!("the driver cannot be opened: {result:#010x}");
            }
            let module = Self {
                library,
                handle,
                execute,
                close,
            };
            let result = load(handle, blob.as_ptr(), blob.len());
            ensure!(result >= 0, "the driver refused {file}: {result:#010x}");
            Ok(module)
        }
    }

    fn read(&self, function: &CStr, register: u64) -> Result<u32> {
        let (mut value, mut count) = (0u64, 0usize);
        // SAFETY: one number in and one out, as the functions of both modules expect.
        let result = unsafe {
            (self.execute)(
                self.handle,
                function.as_ptr(),
                &register,
                1,
                &mut value,
                1,
                &mut count,
            )
        };
        ensure!(result >= 0 && count == 1, "cannot read: {result:#010x}");
        // The upper half of the registers used here is empty or not needed.
        Ok(value as u32)
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: both were opened by `load` and are not used afterwards.
        unsafe {
            (self.close)(self.handle);
            FreeLibrary(self.library);
        }
    }
}

/// Where PawnIO is installed, as its documentation describes.
fn folder() -> PathBuf {
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO";
    let location = windows_registry::LOCAL_MACHINE
        .open(key)
        .and_then(|key| key.get_string("InstallLocation"));
    match location {
        Ok(path) if Path::new(&path).is_absolute() => path.into(),
        _ => Path::new(r"C:\Program Files").join("PawnIO"),
    }
}

/// Monitoring programs agreed on this name, because the register is read in two steps.
pub struct PciLock(HANDLE);

impl PciLock {
    fn new() -> Result<Self> {
        // Other monitoring programs run as administrators and must be able to open it.
        let access = Access::new("D:(A;;GA;;;SY)(A;;GA;;;BA)")?;
        let name: Vec<u16> = "Global\\Access_PCI\0".encode_utf16().collect();
        // SAFETY: the name is NUL-terminated; `access` outlives the call.
        let handle = unsafe { CreateMutexW(access.attributes(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error()).context("Access_PCI");
        }
        Ok(Self(handle))
    }

    fn with<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        // SAFETY: the handle lives as long as `self`; every wait that succeeds is
        // followed by one release.
        unsafe {
            let result = WaitForSingleObject(self.0, 100);
            ensure!(
                result == WAIT_OBJECT_0 || result == WAIT_ABANDONED,
                "another program uses the bus"
            );
            let value = action();
            ReleaseMutex(self.0);
            value
        }
    }
}

impl Drop for PciLock {
    fn drop(&mut self) {
        // SAFETY: created by `new` and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

pub enum Processor {
    Amd {
        module: Module,
        lock: PciLock,
        offset: f32,
    },
    Intel {
        module: Module,
        maximum: u32,
    },
}

impl Processor {
    pub fn open() -> Result<Self> {
        let (vendor, version) = (__cpuid(0), __cpuid(1).eax);
        let vendor: Vec<u8> = [vendor.ebx, vendor.edx, vendor.ecx]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        match vendor.as_slice() {
            b"AuthenticAMD" if (0x17..=0x1A).contains(&family(version)) => Ok(Self::Amd {
                module: Module::load("AMDFamily17.bin")?,
                lock: PciLock::new()?,
                offset: amd_offset(&brand()),
            }),
            // Bit 6: a sensor for the whole package.
            b"GenuineIntel" if __cpuid(0).eax >= 6 && __cpuid(6).eax & 1 << 6 != 0 => {
                let module = Module::load("IntelMSR.bin")?;
                const TEMPERATURE_TARGET: u64 = 0x1A2;
                let maximum = module.read(c"ioctl_read_msr", TEMPERATURE_TARGET)? >> 16 & 0xFF;
                ensure!(maximum > 0, "the processor does not tell its limit");
                Ok(Self::Intel { module, maximum })
            }
            _ => bail!("this processor is not supported"),
        }
    }

    pub fn temperature(&self) -> Result<f32> {
        match self {
            Self::Amd {
                module,
                lock,
                offset,
            } => {
                const CURRENT_TEMPERATURE: u64 = 0x0005_9800;
                let value = lock.with(|| module.read(c"ioctl_read_smn", CURRENT_TEMPERATURE))?;
                Ok(amd(value) + offset)
            }
            Self::Intel { module, maximum } => {
                const PACKAGE_STATUS: u64 = 0x1B1;
                Ok(intel(
                    module.read(c"ioctl_read_msr", PACKAGE_STATUS)?,
                    *maximum,
                ))
            }
        }
    }
}

/// Family from CPUID leaf 1, with the extended part.
fn family(version: u32) -> u32 {
    let base = version >> 8 & 0xF;
    if base == 0xF {
        base + (version >> 20 & 0xFF)
    } else {
        base
    }
}

fn brand() -> String {
    // Every x64 processor has these leaves.
    let leaves = (0x8000_0002..=0x8000_0004).map(__cpuid);
    let bytes: Vec<u8> = leaves
        .flat_map(|l| [l.eax, l.ebx, l.ecx, l.edx])
        .flat_map(u32::to_le_bytes)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Some early models report more than the real temperature, by a fixed amount.
fn amd_offset(brand: &str) -> f32 {
    let has = |models: &[&str]| models.iter().any(|m| brand.contains(m));
    if has(&["Threadripper 19", "Threadripper 29"]) {
        -27.0
    } else if has(&["1600X", "1700X", "1800X"]) {
        -20.0
    } else if has(&["2700X"]) {
        -10.0
    } else {
        0.0
    }
}

/// Eighths of a degree in the upper bits. The scale can start at -49 instead of 0.
fn amd(value: u32) -> f32 {
    let shifted = value & 1 << 19 != 0 || value >> 16 & 3 == 3;
    (value >> 21) as f32 / 8.0 - if shifted { 49.0 } else { 0.0 }
}

/// Degrees below the limit of the processor.
fn intel(value: u32, maximum: u32) -> f32 {
    maximum as f32 - (value >> 16 & 0x7F) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_become_degrees() {
        assert_eq!(amd(420 << 21), 52.5);
        assert_eq!(amd(812 << 21 | 1 << 19), 52.5);
        assert_eq!(amd(812 << 21 | 3 << 16), 52.5);
        assert_eq!(amd(420 << 21 | 1 << 16), 52.5);
        assert_eq!(intel(0x8830_0000, 100), 52.0);
    }

    #[test]
    fn processors_are_told_apart() {
        // Ryzen 7 9800X3D, Ryzen 7 5800X, Core i9-9900K.
        assert_eq!(family(0x00B4_0F40), 0x1A);
        assert_eq!(family(0x00A2_0F10), 0x19);
        assert_eq!(family(0x0009_06EC), 6);
        assert_eq!(amd_offset("AMD Ryzen 7 9800X3D 8-Core Processor"), 0.0);
        assert_eq!(amd_offset("AMD Ryzen 7 2700X Eight-Core Processor"), -10.0);
        assert_eq!(amd_offset("AMD Ryzen Threadripper 1950X 16-Core"), -27.0);
    }
}
