//! The CPU temperature from the optional service `omni-lcd-sensor`.
//!
//! Reading it needs administrator rights, which the program does not have. The service
//! publishes the one value in shared memory that others can only read. It accepts no
//! input at all, so nothing can be asked of it.

use std::sync::atomic::{AtomicU64, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

/// Only services and administrators may create names under `Global`, so no other
/// program can pretend to be the service.
const NAME: &str = "Global\\OmniLCD.CpuTemperature";
/// Everything for the system and administrators, reading for signed-in people.
const ACCESS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;IU)";
/// Older values are ignored, for example after the service was stopped.
const MAX_AGE_SECONDS: u32 = 5;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn now() -> u32 {
    // SAFETY: no arguments. The number of seconds fits for 136 years.
    (unsafe { GetTickCount64() } / 1000) as u32
}

/// Time and value in one number, so a reader never sees half of a change.
fn pack(seconds: u32, celsius: f32) -> u64 {
    u64::from(seconds) << 32 | u64::from(celsius.to_bits())
}

fn unpack(value: u64, now: u32) -> Option<f32> {
    let celsius = f32::from_bits(value as u32);
    let fresh = now.wrapping_sub((value >> 32) as u32) <= MAX_AGE_SECONDS;
    (fresh && (1.0..=150.0).contains(&celsius)).then_some(celsius)
}

struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Mapping {
    fn new(handle: HANDLE, access: u32) -> std::io::Result<Self> {
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the handle is valid; the size is that of the one number.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, size_of::<u64>()) };
        let mapping = Self { handle, view };
        if mapping.view.Value.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(mapping)
    }

    fn value(&self) -> &AtomicU64 {
        // SAFETY: views start at a page, hold at least eight bytes and live as long as
        // `self`. Both sides only use atomic loads and stores; a reader never stores.
        unsafe { &*self.view.Value.cast::<AtomicU64>() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: both belong to `self` and are released once.
        unsafe {
            if !self.view.Value.is_null() {
                UnmapViewOfFile(self.view);
            }
            CloseHandle(self.handle);
        }
    }
}

/// The current value; `None` when the service is not installed or has no value.
pub fn cpu_temperature() -> Option<f32> {
    let name = wide(NAME);
    // SAFETY: the name is NUL-terminated.
    let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
    let mapping = Mapping::new(handle, FILE_MAP_READ).ok()?;
    unpack(mapping.value().load(Ordering::Relaxed), now())
}

/// Access rules for a new system object, from their text form.
pub struct Access(SECURITY_ATTRIBUTES);

impl Access {
    pub fn new(rules: &str) -> std::io::Result<Self> {
        let rules = wide(rules);
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 0,
        };
        // SAFETY: the text is NUL-terminated; `drop` releases the descriptor.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rules.as_ptr(),
                SDDL_REVISION_1,
                &mut attributes.lpSecurityDescriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(attributes))
    }

    pub fn attributes(&self) -> *const SECURITY_ATTRIBUTES {
        &self.0
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and released once.
        unsafe { LocalFree(self.0.lpSecurityDescriptor) };
    }
}

/// Used by the service.
pub struct Publisher(Mapping);

impl Publisher {
    pub fn new() -> std::io::Result<Self> {
        Self::create(NAME)
    }

    fn create(name: &str) -> std::io::Result<Self> {
        let (name, access) = (wide(name), Access::new(ACCESS)?);
        // SAFETY: the name is NUL-terminated; `access` outlives the call.
        unsafe {
            let size = size_of::<u64>() as u32;
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                access.attributes(),
                PAGE_READWRITE,
                0,
                size,
                name.as_ptr(),
            );
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let error = std::io::Error::last_os_error();
            if handle.is_null() {
                return Err(error);
            }
            // Someone else's memory would have someone else's access rules.
            if existed {
                CloseHandle(handle);
                return Err(error);
            }
            Mapping::new(handle, FILE_MAP_WRITE | FILE_MAP_READ).map(Self)
        }
    }

    pub fn publish(&self, celsius: Option<f32>) {
        let value = celsius.map_or(0, |c| pack(now(), c));
        self.0.value().store(value, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_impossible_values_are_ignored() {
        assert_eq!(unpack(pack(100, 52.5), 100), Some(52.5));
        assert_eq!(unpack(pack(100, 52.5), 105), Some(52.5));
        assert_eq!(unpack(pack(100, 52.5), 106), None);
        // The value is newer than the reader's clock.
        assert_eq!(unpack(pack(100, 52.5), 99), None);
        for bad in [0.0, -5.0, 200.0, f32::NAN, f32::INFINITY] {
            assert_eq!(unpack(pack(100, bad), 100), None, "{bad}");
        }
        assert_eq!(unpack(0, 0), None);
    }

    #[test]
    fn a_name_is_published_once() {
        let name = format!("OmniLCD-test-{}", std::process::id());
        let publisher = Publisher::create(&name).unwrap();
        publisher.publish(Some(41.0));
        assert!(Publisher::create(&name).is_err());
        assert_eq!(
            unpack(publisher.0.value().load(Ordering::Relaxed), now()),
            Some(41.0)
        );
        publisher.publish(None);
        assert_eq!(
            unpack(publisher.0.value().load(Ordering::Relaxed), now()),
            None
        );
    }
}
