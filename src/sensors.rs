//! Hardware readings for overlays. Uses Windows and NVIDIA's own library only:
//! no kernel driver, no administrator rights. Nothing is read unless a visible
//! overlay asks for it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const INTERVAL: Duration = Duration::from_secs(1);
/// Readings nobody asked for during this time are no longer taken.
const IDLE: Duration = Duration::from_secs(3);
/// Older values are not shown.
const EXPIRY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensor {
    CpuLoad,
    /// Read from the round LCD itself.
    CoolantTemperature,
    GpuTemperature,
    GpuLoad,
    GpuMemory,
    GpuPower,
    MemoryUsed,
    /// Only while AIDA64 runs and shares its values.
    CpuTemperature,
}

const COUNT: usize = Sensor::CpuTemperature as usize + 1;

impl Sensor {
    pub const ALL: [Self; COUNT] = [
        Self::CpuLoad,
        Self::CoolantTemperature,
        Self::GpuTemperature,
        Self::GpuLoad,
        Self::GpuMemory,
        Self::GpuPower,
        Self::MemoryUsed,
        Self::CpuTemperature,
    ];

    pub fn unit(self) -> &'static str {
        match self {
            Self::CpuLoad | Self::GpuLoad => "%",
            Self::CoolantTemperature | Self::GpuTemperature | Self::CpuTemperature => "°C",
            Self::GpuMemory | Self::MemoryUsed => " GB",
            Self::GpuPower => " W",
        }
    }
}

/// Facts that do not change while Omni LCD runs.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Hardware {
    pub cpu_name: Option<String>,
    /// In GB, like the matching sensors.
    pub memory_total: Option<f32>,
    /// Known once a GPU value has been read.
    pub gpu_name: Option<String>,
    pub gpu_memory_total: Option<f32>,
}

#[derive(Default)]
struct Data {
    hardware: Hardware,
    values: [Option<(f32, Instant)>; COUNT],
    wanted: [Option<Instant>; COUNT],
    stop: bool,
}

impl Data {
    fn wants(&self, sensor: Sensor) -> bool {
        self.wanted[sensor as usize].is_some_and(|at| at.elapsed() < IDLE)
    }
}

#[derive(Default)]
struct Shared {
    data: Mutex<Data>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Sensors {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Sensors {
    pub fn start() -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.lock().hardware = Hardware {
            cpu_name: windows::cpu_name(),
            memory_total: windows::memory().map(|(_, total)| total),
            ..Default::default()
        };
        let worker = shared.clone();
        let thread = thread::Builder::new()
            .name("sensors".into())
            .spawn(move || poll(&worker))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// The latest value, or `None` while there is no recent one.
    pub fn read(&self, sensor: Sensor) -> Option<f32> {
        let mut data = self.shared.lock();
        if !data.wants(sensor) {
            self.shared.changed.notify_all();
        }
        data.wanted[sensor as usize] = Some(Instant::now());
        let (value, at) = data.values[sensor as usize]?;
        (at.elapsed() < EXPIRY).then_some(value)
    }

    pub fn hardware(&self) -> Hardware {
        self.shared.lock().hardware.clone()
    }

    /// Whether a display should report this value with `publish`.
    pub fn wants(&self, sensor: Sensor) -> bool {
        self.shared.lock().wants(sensor)
    }

    pub fn publish(&self, sensor: Sensor, value: f32) {
        self.shared.lock().values[sensor as usize] = Some((value, Instant::now()));
    }
}

impl Drop for Sensors {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn poll(shared: &Shared) {
    use Sensor::*;
    const GPU: [Sensor; 4] = [GpuTemperature, GpuLoad, GpuMemory, GpuPower];
    let mut gpu = None;
    let mut cpu = None;
    let mut data = shared.lock();
    while !data.stop {
        let wants_cpu = data.wants(CpuLoad);
        let wants_memory = data.wants(MemoryUsed);
        let wants_temperature = data.wants(CpuTemperature);
        let wants_gpu = GPU.iter().any(|s| data.wants(*s));
        if !(wants_cpu || wants_memory || wants_temperature || wants_gpu) {
            cpu = None;
            data = shared
                .changed
                .wait(data)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        drop(data);

        let mut readings = Vec::new();
        if wants_cpu {
            let now = windows::cpu_ticks();
            if let (Some((idle, total)), Some((idle_before, total_before))) = (now, cpu) {
                let elapsed = total.saturating_sub(total_before);
                if elapsed > 0 {
                    let busy = elapsed.saturating_sub(idle.saturating_sub(idle_before));
                    readings.push((CpuLoad, busy as f32 / elapsed as f32 * 100.0));
                }
            }
            cpu = now;
        }
        if wants_memory && let Some((gigabytes, _)) = windows::memory() {
            readings.push((MemoryUsed, gigabytes));
        }
        if wants_temperature && let Some(celsius) = aida64::cpu_temperature() {
            readings.push((CpuTemperature, celsius));
        }
        if wants_gpu {
            // Loaded on first use; a failure is not retried.
            let gpu = gpu.get_or_insert_with(nvml::Gpu::open);
            if let Some(gpu) = gpu {
                gpu.read(&mut readings);
                let mut data = shared.lock();
                if data.hardware.gpu_name.is_none() {
                    data.hardware.gpu_name = gpu.name();
                    data.hardware.gpu_memory_total = gpu.memory().map(|(_, total)| total);
                }
            }
        }

        data = shared.lock();
        let now = Instant::now();
        for (sensor, value) in readings {
            data.values[sensor as usize] = Some((value, now));
        }
        while !data.stop && now.elapsed() < INTERVAL {
            let left = INTERVAL.saturating_sub(now.elapsed());
            data = shared
                .changed
                .wait_timeout(data, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

mod windows {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    /// Idle and total time of all processors.
    pub fn cpu_ticks() -> Option<(u64, u64)> {
        let mut times = [FILETIME::default(); 3];
        let [idle, kernel, user] = &mut times;
        // SAFETY: three valid out-pointers.
        if unsafe { GetSystemTimes(idle, kernel, user) } == 0 {
            return None;
        }
        let [idle, kernel, user] =
            times.map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime));
        // Kernel time includes idle time.
        Some((idle, kernel + user))
    }

    pub fn cpu_name() -> Option<String> {
        let key = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let key = windows_registry::LOCAL_MACHINE.open(key).ok()?;
        let name = key.get_string("ProcessorNameString").ok()?;
        Some(name.trim().to_owned())
    }

    /// Used and total memory in GB.
    pub fn memory() -> Option<(f32, f32)> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure's size is set.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return None;
        }
        let gigabytes = |bytes: u64| bytes as f32 / (1u64 << 30) as f32;
        let used = status.ullTotalPhys - status.ullAvailPhys;
        Some((gigabytes(used), gigabytes(status.ullTotalPhys)))
    }
}

/// Reading the CPU temperature needs a kernel driver, which Omni LCD does not have.
/// AIDA64 has one and can share its values with other programs, as described under
/// "External Applications" in its manual: XML text in shared memory.
pub mod aida64 {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Memory::{
        FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
        VirtualQuery,
    };

    const NAME: &str = "AIDA64_SensorValues";
    /// Package, diode, then the sensor of the mainboard.
    const IDS: [&str; 3] = ["TCPUPKG", "TCPUDIO", "TCPU"];
    const MAX_BYTES: usize = 1 << 20;

    pub fn available() -> bool {
        Mapping::open(NAME).is_some()
    }

    pub fn cpu_temperature() -> Option<f32> {
        temperature(&Mapping::open(NAME)?.text()?)
    }

    fn temperature(xml: &str) -> Option<f32> {
        let read = |id: &str| {
            let (_, rest) = xml.split_once(&format!("<id>{id}</id>"))?;
            let (own, _) = rest.split_once("</value>")?;
            let (between, value) = own.rsplit_once("<value>")?;
            // Do not take the value of a later sensor.
            let value = (!between.contains("<id>")).then(|| value.trim().replace(',', "."))?;
            let value = value.parse::<f32>().ok()?;
            (1.0..=150.0).contains(&value).then_some(value)
        };
        IDS.into_iter().find_map(read)
    }

    struct Mapping(HANDLE);

    impl Mapping {
        fn open(name: &str) -> Option<Self> {
            let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
            // SAFETY: the name is NUL-terminated.
            let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
            (!handle.is_null()).then_some(Self(handle))
        }

        fn text(&self) -> Option<String> {
            let mut bytes = Vec::new();
            // SAFETY: the view is only read, within the size Windows reports, and
            // copied before it is closed. The other program may write meanwhile; a
            // torn text is harmless, because every value is checked.
            unsafe {
                let view = MapViewOfFile(self.0, FILE_MAP_READ, 0, 0, 0);
                if view.Value.is_null() {
                    return None;
                }
                let mut info = MEMORY_BASIC_INFORMATION::default();
                let size = size_of::<MEMORY_BASIC_INFORMATION>();
                if VirtualQuery(view.Value, &mut info, size) != 0 {
                    let start = view.Value.cast::<u8>();
                    let length = info.RegionSize.min(MAX_BYTES);
                    bytes.extend((0..length).map(|i| start.add(i).read_volatile()));
                }
                UnmapViewOfFile(view);
            }
            // Some versions write two bytes per character. The parts that matter
            // are plain ASCII in both cases.
            let step = if bytes.get(1) == Some(&0) { 2 } else { 1 };
            let text = bytes.into_iter().step_by(step).take_while(|b| *b != 0);
            Some(String::from_utf8_lossy(&text.collect::<Vec<_>>()).into_owned())
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            // SAFETY: opened by `open` and closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE,
        };

        const XML: &str = "<sys><id>SCPUUTI</id><label>CPU</label><value>7</value></sys>\
            <temp><id>TCPU</id><label>CPU</label><value>41</value></temp>\
            <temp><id>TCPUDIO</id><label>CPU Diode</label><value>52,5</value></temp>";

        #[test]
        fn the_best_sensor_is_used() {
            assert_eq!(temperature(XML), Some(52.5));
            assert_eq!(temperature(&XML.replace("TCPUDIO", "TGPU1")), Some(41.0));
            assert_eq!(temperature("<temp><id>TCPU</id><label>"), None);
            assert_eq!(
                temperature("<id>TCPU</id><id>TMOBO</id><value>30</value>"),
                None
            );
            assert_eq!(temperature(""), None);
        }

        #[test]
        fn shared_memory_is_read() {
            assert!(Mapping::open("OmniLCD-test-missing").is_none());
            for wide in [false, true] {
                let name = format!("OmniLCD-test-{}-{wide}", std::process::id());
                let bytes: Vec<u8> = match wide {
                    true => XML.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                    false => XML.into(),
                };
                let wide_name: Vec<u16> = name.encode_utf16().chain([0]).collect();
                // SAFETY: the new memory is larger than the text and starts empty.
                let created = unsafe {
                    let handle = CreateFileMappingW(
                        INVALID_HANDLE_VALUE,
                        std::ptr::null(),
                        PAGE_READWRITE,
                        0,
                        8192,
                        wide_name.as_ptr(),
                    );
                    let view = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, 0);
                    let target = view.Value.cast::<u8>();
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
                    UnmapViewOfFile(view);
                    Mapping(handle)
                };
                assert_eq!(Mapping::open(&name).unwrap().text().unwrap(), XML);
                drop(created);
            }
        }
    }
}

/// The few functions needed from NVIDIA's library, which the graphics driver
/// installs. Reads the first GPU.
mod nvml {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };

    use super::Sensor;

    type Device = *mut c_void;
    type ReadNumber = unsafe extern "C" fn(Device, *mut u32) -> i32;

    #[repr(C)]
    #[derive(Default)]
    struct Utilization {
        gpu: u32,
        memory: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        total: u64,
        free: u64,
        used: u64,
    }

    pub struct Gpu {
        device: Device,
        temperature: unsafe extern "C" fn(Device, i32, *mut u32) -> i32,
        utilization: unsafe extern "C" fn(Device, *mut Utilization) -> i32,
        memory: unsafe extern "C" fn(Device, *mut Memory) -> i32,
        power: ReadNumber,
        name: unsafe extern "C" fn(Device, *mut u8, u32) -> i32,
    }

    impl Gpu {
        pub fn open() -> Option<Self> {
            let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
            // SAFETY: loads by name from the system folder only. The function
            // types below follow NVIDIA's public nvml.h, and the library stays
            // loaded for the life of the process.
            unsafe {
                let library = LoadLibraryExW(
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if library.is_null() {
                    log::info!("no NVIDIA library, GPU readings are not available");
                    return None;
                }
                let init: unsafe extern "C" fn() -> i32 = function(library, b"nvmlInit_v2\0")?;
                let by_index: unsafe extern "C" fn(u32, *mut Device) -> i32 =
                    function(library, b"nvmlDeviceGetHandleByIndex_v2\0")?;
                let mut device = std::ptr::null_mut();
                let result = match init() {
                    0 => by_index(0, &mut device),
                    error => error,
                };
                if result != 0 {
                    log::warn!("NVIDIA library error {result}");
                    return None;
                }
                Some(Self {
                    device,
                    temperature: function(library, b"nvmlDeviceGetTemperature\0")?,
                    utilization: function(library, b"nvmlDeviceGetUtilizationRates\0")?,
                    memory: function(library, b"nvmlDeviceGetMemoryInfo\0")?,
                    power: function(library, b"nvmlDeviceGetPowerUsage\0")?,
                    name: function(library, b"nvmlDeviceGetName\0")?,
                })
            }
        }

        pub fn read(&self, readings: &mut Vec<(Sensor, f32)>) {
            let mut number = 0;
            let mut utilization = Utilization::default();
            // SAFETY: the device handle is valid and all out-pointers are locals.
            unsafe {
                if (self.temperature)(self.device, 0, &mut number) == 0 {
                    readings.push((Sensor::GpuTemperature, number as f32));
                }
                if (self.power)(self.device, &mut number) == 0 {
                    readings.push((Sensor::GpuPower, number as f32 / 1000.0));
                }
                if (self.utilization)(self.device, &mut utilization) == 0 {
                    readings.push((Sensor::GpuLoad, utilization.gpu as f32));
                }
            }
            if let Some((used, _)) = self.memory() {
                readings.push((Sensor::GpuMemory, used));
            }
        }

        /// Used and total memory in GB.
        pub fn memory(&self) -> Option<(f32, f32)> {
            let mut memory = Memory::default();
            // SAFETY: the device handle is valid and the pointer is a local.
            if unsafe { (self.memory)(self.device, &mut memory) } != 0 {
                return None;
            }
            let gigabytes = |bytes: u64| bytes as f32 / (1u64 << 30) as f32;
            Some((gigabytes(memory.used), gigabytes(memory.total)))
        }

        pub fn name(&self) -> Option<String> {
            let mut name = [0u8; 96];
            // SAFETY: the buffer length is passed alongside.
            if unsafe { (self.name)(self.device, name.as_mut_ptr(), name.len() as u32) } != 0 {
                return None;
            }
            let text = std::ffi::CStr::from_bytes_until_nul(&name).ok()?;
            Some(text.to_string_lossy().into_owned())
        }
    }

    /// # Safety
    /// `F` must be the function's real type, and `name` NUL-terminated.
    unsafe fn function<F>(library: HMODULE, name: &[u8]) -> Option<F> {
        // SAFETY: upheld by the caller; both are plain function pointers.
        unsafe {
            let address = GetProcAddress(library, name.as_ptr())?;
            Some(std::mem::transmute_copy(&address))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_appear_only_after_being_asked_for() {
        let sensors = Sensors::start().unwrap();
        assert!(!sensors.wants(Sensor::MemoryUsed));
        assert_eq!(sensors.read(Sensor::MemoryUsed), None);
        assert_eq!(sensors.read(Sensor::CpuLoad), None);
        thread::sleep(Duration::from_millis(1300));
        assert!(sensors.read(Sensor::MemoryUsed).unwrap() > 0.1);
        assert!((0.0..=100.0).contains(&sensors.read(Sensor::CpuLoad).unwrap()));
        assert_eq!(sensors.read(Sensor::CoolantTemperature), None);
        sensors.publish(Sensor::CoolantTemperature, 31.5);
        assert_eq!(sensors.read(Sensor::CoolantTemperature), Some(31.5));
    }
}
