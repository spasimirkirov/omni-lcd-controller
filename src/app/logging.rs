//! Log file with one older generation, so logs stay under about 2 MB.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use log::{LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 1024 * 1024;

struct Logger {
    path: PathBuf,
    file: Mutex<Option<(File, u64)>>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn start(directory: &Path) {
    let _ = fs::create_dir_all(directory);
    let logger = LOGGER.get_or_init(|| Logger {
        path: directory.join("omni-lcd.log"),
        file: Mutex::new(None),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    // There is no console to print panics to.
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}

/// The end of the current log.
pub fn recent(lines: usize) -> String {
    let text = LOGGER
        .get()
        .and_then(|l| fs::read(&l.path).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let all: Vec<_> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

impl Logger {
    fn open(&self) -> Option<(File, u64)> {
        let size = fs::metadata(&self.path).map_or(0, |m| m.len());
        if size >= MAX_BYTES {
            let _ = fs::rename(&self.path, self.path.with_extension("old.log"));
        }
        let file = File::options()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok()?;
        let size = file.metadata().map_or(0, |m| m.len());
        Some((file, size))
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Libraries only report real problems.
        metadata.target().starts_with("omni_lcd") || metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let time = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |elapsed| elapsed.as_secs());
        let line = format!(
            "{} {:<5} {}: {}\n",
            utc(time),
            record.level(),
            record.target(),
            record.args()
        );
        let mut slot = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_none_or(|(_, size)| *size >= MAX_BYTES) {
            *slot = None;
            *slot = self.open();
        }
        if let Some((file, size)) = slot.as_mut()
            && file.write_all(line.as_bytes()).is_ok()
        {
            *size += line.len() as u64;
        }
    }

    fn flush(&self) {}
}

/// `2026-12-25 16:58:03Z` from Unix seconds.
fn utc(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Civil date from a day count, with years starting in March.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year}-{month:02}-{day:02} {h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::utc(0), "1970-01-01 00:00:00Z");
        assert_eq!(super::utc(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(super::utc(1_798_217_883), "2026-12-25 16:58:03Z");
    }
}
