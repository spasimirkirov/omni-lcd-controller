//! Paced streaming with host-side measurements.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ab_glyph::FontVec;

use crate::devices::{DisplayDriver, DriverError, EncodedFrame};
use crate::{encoder, patterns};

/// Stop instead of hammering a device that has become unstable.
const MAX_CONSECUTIVE_FAILURES: u32 = 5;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub fps: u32,
    pub duration: Duration,
    pub quality: u8,
    pub complex: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    pub elapsed: Duration,
    pub submitted: u64,
    pub acknowledged: u64,
    pub failed: u64,
    /// Schedule slots skipped because the previous frame was not done.
    pub dropped: u64,
    pub encode: Vec<Duration>,
    pub transfer: Vec<Duration>,
    pub ack: Vec<Duration>,
    pub interval: Vec<Duration>,
    pub jpeg_bytes: Vec<usize>,
    pub aborted: Option<String>,
}

impl Report {
    pub fn fps(&self) -> f64 {
        self.submitted as f64 / self.elapsed.as_secs_f64().max(f64::EPSILON)
    }
}

/// Nearest-rank percentile, `p` in 0..=100.
pub fn percentile<T: Copy + Ord>(values: &[T], p: usize) -> Option<T> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * p).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}

pub fn run(
    driver: &mut dyn DisplayDriver,
    options: Options,
    font: Option<&FontVec>,
    stop: &AtomicBool,
) -> Report {
    let caps = driver.capabilities();
    let period = Duration::from_secs(1) / options.fps.max(1);
    let mut report = Report::default();
    let mut failures = 0;
    let mut slot: u64 = 0;
    let mut previous: Option<Instant> = None;
    let started = Instant::now();

    while started.elapsed() < options.duration && !stop.load(Ordering::Relaxed) {
        let image = patterns::animation_frame(caps.width, caps.height, slot, options.complex, font);
        let rendered = Instant::now();
        let jpeg = match encoder::encode_jpeg(&image, options.quality) {
            Ok(jpeg) => jpeg,
            Err(e) => {
                report.aborted = Some(e.to_string());
                break;
            }
        };
        report.encode.push(rendered.elapsed());
        report.jpeg_bytes.push(jpeg.len());

        let now = Instant::now();
        match driver.send_frame(&EncodedFrame { jpeg: jpeg.into() }) {
            Ok(receipt) => {
                failures = 0;
                report.submitted += 1;
                report.transfer.push(receipt.transfer);
                if let Some(ack) = receipt.acknowledged {
                    report.acknowledged += 1;
                    report.ack.push(ack);
                }
                if let Some(previous) = previous.replace(now) {
                    report.interval.push(now - previous);
                }
            }
            Err(e) => {
                report.failed += 1;
                failures += 1;
                let fatal = matches!(e, DriverError::NotConnected | DriverError::FrameSize { .. });
                if fatal || failures >= MAX_CONSECUTIVE_FAILURES {
                    report.aborted = Some(e.to_string());
                    break;
                }
            }
        }

        // Fixed schedule: when late, skip slots instead of sending a burst.
        let current = (started.elapsed().as_nanos() / period.as_nanos()) as u64;
        let next = (slot + 1).max(current);
        report.dropped += next - slot - 1;
        slot = next;
        let due = Duration::from_nanos((period.as_nanos() * u128::from(slot)) as u64);
        if let Some(wait) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    report.elapsed = started.elapsed();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{DisplayCapabilities, DisplayShape, FrameReceipt};

    struct Fake {
        delay: Duration,
        fail: bool,
    }

    impl DisplayDriver for Fake {
        fn capabilities(&self) -> DisplayCapabilities {
            DisplayCapabilities {
                width: 480,
                height: 128,
                shape: DisplayShape::Rectangle,
                brightness: false,
                coolant: false,
                max_frame_bytes: usize::MAX,
            }
        }
        fn connect(&mut self) -> Result<(), DriverError> {
            Ok(())
        }
        fn disconnect(&mut self) {}
        fn send_frame(&mut self, _: &EncodedFrame) -> Result<FrameReceipt, DriverError> {
            std::thread::sleep(self.delay);
            if self.fail {
                return Err(DriverError::NoReply(0));
            }
            Ok(FrameReceipt {
                transfer: self.delay,
                acknowledged: None,
            })
        }
    }

    fn options() -> Options {
        Options {
            fps: 10,
            duration: Duration::from_millis(900),
            quality: 85,
            complex: false,
        }
    }

    #[test]
    fn slow_device_drops_frames_instead_of_queueing() {
        let mut fake = Fake {
            delay: Duration::from_millis(250),
            fail: false,
        };
        let report = run(&mut fake, options(), None, &AtomicBool::new(false));
        assert!(report.submitted <= 5, "{report:?}");
        assert!(report.dropped >= 3, "{report:?}");
        assert!(report.aborted.is_none());
    }

    #[test]
    fn repeated_failures_abort() {
        let mut fake = Fake {
            delay: Duration::ZERO,
            fail: true,
        };
        let report = run(&mut fake, options(), None, &AtomicBool::new(false));
        assert_eq!(report.failed, 5);
        assert!(report.aborted.is_some());
    }

    #[test]
    fn percentiles() {
        let values: Vec<u32> = (1..=100).collect();
        assert_eq!(percentile(&values, 50), Some(50));
        assert_eq!(percentile(&values, 100), Some(100));
        assert_eq!(percentile::<u32>(&[], 50), None);
    }
}
