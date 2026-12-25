//! Device abstraction. Nothing outside `devices::thermaltake` builds USB packets.

pub mod catalog;
pub mod discovery;
pub mod hotplug;
pub mod thermaltake;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hidapi::{HidApi, HidResult};

use crate::media::transform::Rotation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayShape {
    Circle,
    Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayCapabilities {
    pub width: u32,
    pub height: u32,
    pub shape: DisplayShape,
    pub brightness: bool,
    /// Whether the display can report the coolant temperature.
    pub coolant: bool,
    /// Largest JPEG the display protocol can carry.
    pub max_frame_bytes: usize,
}

impl DisplayCapabilities {
    /// Width and height as the viewer sees them.
    pub fn visible_size(&self, orientation: Rotation) -> (u32, u32) {
        if orientation.swaps_axes() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// A baseline JPEG that already matches the target display's resolution.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub jpeg: Arc<[u8]>,
}

/// Outcome of handing one frame to a display.
#[derive(Debug, Clone, Copy)]
pub struct FrameReceipt {
    /// Time spent writing all packets.
    pub transfer: Duration,
    /// Time from the last packet to the device's reply, or `None` if no reply
    /// arrived in time. A reply does not prove the frame became visible.
    pub acknowledged: Option<Duration>,
}

#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    #[error("display is not connected")]
    NotConnected,
    #[error("LCD interface unavailable: {0}")]
    InterfaceUnavailable(&'static str),
    #[error("cannot open the LCD interface (is another application using it?): {0}")]
    Open(#[source] hidapi::HidError),
    #[error("USB transmission failed: {0}")]
    Transfer(#[source] hidapi::HidError),
    #[error("short HID write: {written} of {expected} bytes")]
    ShortWrite { written: usize, expected: usize },
    #[error("JPEG of {size} bytes is outside the supported range (1..={max})")]
    FrameSize { size: usize, max: usize },
    #[error("no reply to query 0x{0:02x}")]
    NoReply(u8),
}

/// Runs `f` with the process-wide HID context. Creating a context enumerates
/// every HID device in the system, so it happens only once.
fn with_hid_api<T>(f: impl FnOnce(&mut HidApi) -> HidResult<T>) -> HidResult<T> {
    static API: Mutex<Option<HidApi>> = Mutex::new(None);
    let mut slot = API.lock().unwrap_or_else(PoisonError::into_inner);
    let api = match &mut *slot {
        Some(api) => api,
        empty => empty.insert(HidApi::new()?),
    };
    f(api)
}

pub trait DisplayDriver: Send {
    fn capabilities(&self) -> DisplayCapabilities;
    fn connect(&mut self) -> Result<(), DriverError>;
    fn disconnect(&mut self);
    fn send_frame(&mut self, frame: &EncodedFrame) -> Result<FrameReceipt, DriverError>;
    fn coolant_temperature(&mut self) -> Option<f32> {
        None
    }
    /// Backlight in percent. Displays without this capability ignore it.
    fn set_brightness(&mut self, _percent: u8) -> Result<(), DriverError> {
        Ok(())
    }
}
