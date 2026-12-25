//! USB arrival notifications, so that nothing has to poll for new displays.

use std::ffi::c_void;
use std::sync::mpsc::Sender;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_EVENT_DATA,
    CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
    CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::HidD_GetHidGuid;

/// Sends `()` whenever a HID interface appears, until it is dropped.
pub struct Watcher {
    handle: HCMNOTIFICATION,
    sender: *mut Sender<()>,
}

// SAFETY: both pointers are only used by `drop`, which has exclusive access.
unsafe impl Send for Watcher {}
// SAFETY: there are no methods taking `&self`.
unsafe impl Sync for Watcher {}

impl Watcher {
    pub fn new(sender: Sender<()>) -> Option<Self> {
        let sender = Box::into_raw(Box::new(sender));
        let mut handle = HCMNOTIFICATION::default();
        // SAFETY: the filter is plain data with its size set, and `sender` stays
        // valid until the notification has been unregistered.
        let result = unsafe {
            let mut filter: CM_NOTIFY_FILTER = std::mem::zeroed();
            filter.cbSize = size_of::<CM_NOTIFY_FILTER>() as u32;
            filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
            HidD_GetHidGuid(&mut filter.u.DeviceInterface.ClassGuid);
            CM_Register_Notification(&filter, sender.cast(), Some(notified), &mut handle)
        };
        if result != CR_SUCCESS {
            // SAFETY: registration failed, so nothing else refers to it.
            drop(unsafe { Box::from_raw(sender) });
            return None;
        }
        Some(Self { handle, sender })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: unregistering waits for running callbacks, after which the
        // sender has no other user.
        unsafe {
            CM_Unregister_Notification(self.handle);
            drop(Box::from_raw(self.sender));
        }
    }
}

unsafe extern "system" fn notified(
    _: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL {
        // SAFETY: `context` is the sender owned by the live `Watcher`.
        let _ = unsafe { &*context.cast::<Sender<()>>() }.send(());
    }
    0
}
