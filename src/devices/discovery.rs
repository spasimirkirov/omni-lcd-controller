//! Passive HID discovery. Opens handles with no access rights and sends nothing.

use std::ffi::{CStr, CString};
use std::ptr;

use hidapi::HidResult;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HidD_FreePreparsedData, HidD_GetPreparsedData, HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileA, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use super::thermaltake::{self, Profile};
use super::with_hid_api;

/// Report lengths as Windows reports them: they include the report ID byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportLengths {
    pub input: u16,
    pub output: u16,
    pub feature: u16,
}

#[derive(Debug, Clone)]
pub struct HidInterface {
    pub number: i32,
    pub path: CString,
    pub usage_page: u16,
    pub usage: u16,
    pub reports: Option<ReportLengths>,
    /// Whether a shared read/write handle can be opened right now.
    pub accessible: bool,
}

#[derive(Debug, Clone)]
pub struct DiscoveredDevice {
    /// Unique per physical device, even for identical VID/PID pairs.
    pub id: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub interfaces: Vec<HidInterface>,
    pub profile: Option<&'static Profile>,
}

pub fn discover() -> HidResult<Vec<DiscoveredDevice>> {
    let infos: Vec<_> = with_hid_api(|api| {
        api.reset_devices()?;
        api.add_devices(thermaltake::VENDOR_ID, 0)?;
        Ok(api.device_list().cloned().collect())
    })?;

    let mut devices: Vec<DiscoveredDevice> = Vec::new();
    for info in &infos {
        let path = info.path();
        let interface = HidInterface {
            number: info.interface_number(),
            path: path.to_owned(),
            usage_page: info.usage_page(),
            usage: info.usage(),
            reports: report_lengths(path),
            accessible: Handle::open(path, GENERIC_READ | GENERIC_WRITE).is_some(),
        };
        let path_text = path.to_string_lossy();
        // Falling back to the path keeps interfaces separate rather than
        // merging two physical devices.
        let instance = usb_instance_id(&path_text).unwrap_or_else(|| path_text.into_owned());
        let id = device_id(info.product_id(), &instance);

        if let Some(device) = devices.iter_mut().find(|d| d.id == id) {
            device.interfaces.push(interface);
            continue;
        }
        let text = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_owned);
        devices.push(DiscoveredDevice {
            id,
            vendor_id: info.vendor_id(),
            product_id: info.product_id(),
            manufacturer: text(info.manufacturer_string()),
            product: text(info.product_string()),
            serial: text(info.serial_number()),
            interfaces: vec![interface],
            profile: thermaltake::profile(info.product_id()),
        });
    }
    for device in &mut devices {
        device.interfaces.sort_by_key(|i| i.number);
    }
    devices.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(devices)
}

/// One HID interface of any manufacturer, for requests to support a new display.
/// Leaves out serial numbers and paths, because people publish this.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurveyEntry {
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub manufacturer: String,
    pub product: String,
    /// Input, output and feature report lengths.
    pub reports: Option<(u16, u16, u16)>,
}

/// Lists interfaces with a manufacturer's own protocol. Keyboards, mice and game
/// controllers use standard ones and are left out. Sends nothing.
pub fn survey() -> HidResult<Vec<SurveyEntry>> {
    const VENDOR_DEFINED: u16 = 0xFF00;
    let mut entries: Vec<_> = with_hid_api(|api| {
        api.reset_devices()?;
        api.add_devices(0, 0)?;
        let own = api
            .device_list()
            .filter(|d| d.usage_page() >= VENDOR_DEFINED);
        Ok(own
            .map(|d| SurveyEntry {
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                interface: d.interface_number(),
                usage_page: d.usage_page(),
                usage: d.usage(),
                manufacturer: d.manufacturer_string().unwrap_or_default().trim().into(),
                product: d.product_string().unwrap_or_default().trim().into(),
                reports: report_lengths(d.path()).map(|r| (r.input, r.output, r.feature)),
            })
            .collect())
    })?;
    entries.sort();
    entries.dedup();
    Ok(entries)
}

/// `USB\VID_264A&PID_233C\SERIAL` -> `233c-serial`. Windows guarantees that the
/// last part is unique; it is derived from the port when there is no serial.
fn device_id(product_id: u16, usb_instance: &str) -> String {
    let unique: String = usb_instance
        .rsplit('\\')
        .next()
        .unwrap_or(usb_instance)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{product_id:04x}-{}", unique.to_ascii_lowercase())
}

/// `\\?\HID#VID..#instance#{guid}` -> `HID\VID..\instance`
fn instance_from_path(path: &str) -> Option<String> {
    let (instance, _guid) = path.strip_prefix(r"\\?\")?.rsplit_once('#')?;
    Some(instance.replace('#', "\\"))
}

/// Walks HID interface -> USB interface -> composite USB device.
fn usb_instance_id(path: &str) -> Option<String> {
    let instance: Vec<u16> = instance_from_path(path)?
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut node = 0u32;
    // SAFETY: `instance` is NUL-terminated and outlives the call.
    if unsafe { CM_Locate_DevNodeW(&mut node, instance.as_ptr(), 0) } != CR_SUCCESS {
        return None;
    }
    for _ in 0..2 {
        let mut parent = 0u32;
        // SAFETY: plain out-parameter.
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            return None;
        }
        node = parent;
    }
    let mut buf = [0u16; 256];
    // SAFETY: the buffer length is passed in characters.
    if unsafe { CM_Get_Device_IDW(node, buf.as_mut_ptr(), buf.len() as u32, 0) } != CR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0)?;
    let id = String::from_utf16_lossy(&buf[..len]);
    // A non-composite device would lead to a hub shared by unrelated devices.
    id.to_ascii_uppercase()
        .starts_with(r"USB\VID_264A&PID_")
        .then_some(id)
}

struct Handle(HANDLE);

impl Handle {
    fn open(path: &CStr, access: u32) -> Option<Self> {
        // SAFETY: `path` is NUL-terminated; null pointers are allowed here.
        let handle = unsafe {
            CreateFileA(
                path.as_ptr().cast(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        (handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and valid.
        unsafe { CloseHandle(self.0) };
    }
}

fn report_lengths(path: &CStr) -> Option<ReportLengths> {
    let handle = Handle::open(path, 0)?;
    let mut data = 0;
    // SAFETY: valid handle; the preparsed data is freed below.
    if unsafe { HidD_GetPreparsedData(handle.0, &mut data) } == 0 {
        return None;
    }
    // SAFETY: HIDP_CAPS is plain data, `data` is valid until freed.
    let (status, caps) = unsafe {
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let status = HidP_GetCaps(data, &mut caps);
        HidD_FreePreparsedData(data);
        (status, caps)
    };
    // HIDP_STATUS_* success codes have the severity bits clear.
    (status as u32 >> 30 == 0).then_some(ReportLengths {
        input: caps.InputReportByteLength,
        output: caps.OutputReportByteLength,
        feature: caps.FeatureReportByteLength,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_interface_path_to_instance_id() {
        assert_eq!(
            instance_from_path(r"\\?\HID#VID_264A&PID_233C&MI_00#a&1&0&0000#{4d1e55b2}").as_deref(),
            Some(r"HID\VID_264A&PID_233C&MI_00\a&1&0&0000")
        );
        assert_eq!(instance_from_path("garbage"), None);
    }

    #[test]
    fn device_ids_distinguish_identical_models() {
        let a = device_id(0x233C, r"USB\VID_264A&PID_233C\ABC1");
        let b = device_id(0x233C, r"USB\VID_264A&PID_233C\5&2f&0&3");
        assert_eq!(a, "233c-abc1");
        assert_eq!(b, "233c-5-2f-0-3");
    }
}
