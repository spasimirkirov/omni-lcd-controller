//! Driver for the Thermaltake LCDs that share the `264A:233C` / `264A:233D` protocol.

pub mod protocol;

use std::ffi::CString;
use std::time::{Duration, Instant};

use hidapi::HidDevice;

use super::discovery::DiscoveredDevice;
use super::{
    DisplayCapabilities, DisplayDriver, DisplayShape, DriverError, EncodedFrame, FrameReceipt,
    with_hid_api,
};
use protocol::{Command, FrameAck};

pub const VENDOR_ID: u16 = 0x264A;

/// Where a display sits. The window groups devices by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    CpuCooler,
    ExternalDisplay,
}

/// Static facts about a supported model.
#[derive(Debug, PartialEq, Eq)]
pub struct Profile {
    pub product_id: u16,
    pub name: &'static str,
    pub kind: Kind,
    pub capabilities: DisplayCapabilities,
}

pub(super) const PROFILES: &[Profile] = &[
    Profile {
        product_id: 0x233C,
        name: "Thermaltake 2.1\" round LCD",
        kind: Kind::CpuCooler,
        capabilities: DisplayCapabilities {
            width: 480,
            height: 480,
            shape: DisplayShape::Circle,
            brightness: true,
            coolant: true,
            max_frame_bytes: protocol::MAX_JPEG_LEN,
        },
    },
    Profile {
        product_id: 0x233D,
        name: "Thermaltake 3.9\" LCD panel",
        kind: Kind::ExternalDisplay,
        capabilities: DisplayCapabilities {
            width: 480,
            height: 128,
            shape: DisplayShape::Rectangle,
            brightness: true,
            coolant: false,
            max_frame_bytes: protocol::MAX_JPEG_LEN,
        },
    },
];

pub fn profile(product_id: u16) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.product_id == product_id)
}

const ACK_TIMEOUT: Duration = Duration::from_millis(100);
const QUERY_TIMEOUT: Duration = Duration::from_millis(250);

struct Handles {
    control: HidDevice,
    frame: HidDevice,
}

pub struct ThermaltakeLcd {
    profile: &'static Profile,
    control_path: CString,
    frame_path: CString,
    handles: Option<Handles>,
}

impl ThermaltakeLcd {
    /// Selects interfaces by their report lengths, never by interface number.
    pub fn new(device: &DiscoveredDevice) -> Result<Self, DriverError> {
        let profile = device
            .profile
            .ok_or(DriverError::InterfaceUnavailable("unsupported LCD device"))?;
        let find = |report_len: usize, missing: &'static str| {
            device
                .interfaces
                .iter()
                .find(|i| {
                    i.reports
                        .is_some_and(|r| usize::from(r.output) == report_len + 1)
                })
                .map(|i| i.path.clone())
                .ok_or(DriverError::InterfaceUnavailable(missing))
        };
        Ok(Self {
            profile,
            control_path: find(protocol::CONTROL_LEN, "control interface not found")?,
            frame_path: find(protocol::FRAME_LEN, "frame interface not found")?,
            handles: None,
        })
    }

    fn handles(&self) -> Result<&Handles, DriverError> {
        self.handles.as_ref().ok_or(DriverError::NotConnected)
    }

    /// Sends a command without waiting for the reply.
    pub fn command(&self, command: Command) -> Result<(), DriverError> {
        write_report(&self.handles()?.control, &protocol::control_report(command))
    }

    /// Sends a read-only query and returns the reply that echoes its opcode.
    pub fn query(&self, command: Command) -> Result<Vec<u8>, DriverError> {
        let control = &self.handles()?.control;
        drain(control)?;
        self.command(command)?;
        let deadline = Instant::now() + QUERY_TIMEOUT;
        let mut buf = [0u8; protocol::CONTROL_LEN];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(DriverError::NoReply(command.opcode()));
            }
            let n = read(control, &mut buf, left)?;
            if n > 0 && buf[0] == command.opcode() {
                return Ok(buf[..n].to_vec());
            }
        }
    }
}

impl DisplayDriver for ThermaltakeLcd {
    fn capabilities(&self) -> DisplayCapabilities {
        self.profile.capabilities
    }

    fn connect(&mut self) -> Result<(), DriverError> {
        let handles = with_hid_api(|api| {
            Ok(Handles {
                control: api.open_path(&self.control_path)?,
                frame: api.open_path(&self.frame_path)?,
            })
        });
        self.handles = Some(handles.map_err(DriverError::Open)?);
        Ok(())
    }

    fn disconnect(&mut self) {
        self.handles = None;
    }

    fn coolant_temperature(&mut self) -> Option<f32> {
        if !self.profile.capabilities.coolant {
            return None;
        }
        protocol::coolant_temperature(&self.query(Command::QueryStatus).ok()?)
    }

    fn set_brightness(&mut self, percent: u8) -> Result<(), DriverError> {
        self.command(Command::Brightness(percent.min(100)))
    }

    fn send_frame(&mut self, frame: &EncodedFrame) -> Result<FrameReceipt, DriverError> {
        let size = frame.jpeg.len();
        if size == 0 || size > protocol::MAX_JPEG_LEN {
            return Err(DriverError::FrameSize {
                size,
                max: protocol::MAX_JPEG_LEN,
            });
        }
        let device = &self.handles()?.frame;
        // Late replies to earlier frames must not be counted for this one.
        drain(device)?;

        let started = Instant::now();
        let mut report = [0u8; protocol::FRAME_LEN + 1];
        for index in 0..protocol::packet_count(size) {
            protocol::frame_report(&frame.jpeg, index, &mut report);
            write_report(device, &report)?;
        }
        let transfer = started.elapsed();

        // Other implementations report a device lock-up when replies are never read.
        let sent = Instant::now();
        let mut buf = [0u8; 64];
        let mut acknowledged = None;
        while let Some(left) = ACK_TIMEOUT
            .checked_sub(sent.elapsed())
            .filter(|d| !d.is_zero())
        {
            let n = read(device, &mut buf, left)?;
            if FrameAck::parse(&buf[..n]).is_some() {
                acknowledged = Some(sent.elapsed());
                break;
            }
        }
        Ok(FrameReceipt {
            transfer,
            acknowledged,
        })
    }
}

fn write_report(device: &HidDevice, report: &[u8]) -> Result<(), DriverError> {
    let written = device.write(report).map_err(DriverError::Transfer)?;
    if written < report.len() {
        return Err(DriverError::ShortWrite {
            written,
            expected: report.len(),
        });
    }
    Ok(())
}

fn read(device: &HidDevice, buf: &mut [u8], timeout: Duration) -> Result<usize, DriverError> {
    // Round up so a sub-millisecond remainder does not become a busy loop.
    let ms = timeout.as_micros().div_ceil(1000) as i32;
    device.read_timeout(buf, ms).map_err(DriverError::Transfer)
}

fn drain(device: &HidDevice) -> Result<(), DriverError> {
    let mut buf = [0u8; protocol::CONTROL_LEN];
    // Bounded: Windows queues at most a few dozen input reports.
    for _ in 0..128 {
        if device
            .read_timeout(&mut buf, 0)
            .map_err(DriverError::Transfer)?
            == 0
        {
            break;
        }
    }
    Ok(())
}
