//! Diagnostics text. It is only shown to the user, never sent anywhere.

use std::fmt::Write;

use ttpal::controller::Controller;
use ttpal::system;

use super::logging;

/// Leaves out media names and serial numbers, and shortens the user's folder.
pub fn text(controller: &Controller) -> String {
    let devices = controller.devices();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "TTPal {}\nWindows {}\nWorking set {:.1} MB, CPU time {:.1} s\nTT RGB PLUS running: {}",
        env!("CARGO_PKG_VERSION"),
        windows_version(),
        system::working_set() as f64 / 1e6,
        system::cpu_time().as_secs_f64(),
        controller.vendor_running(),
    );
    for (index, device) in devices.iter().enumerate() {
        let (caps, s) = (device.capabilities, &device.status);
        let model = device.id.split('-').next().unwrap_or_default();
        let _ = writeln!(
            out,
            "\nDisplay {}: {} (264a:{model}), {}x{}, {:?}\n  connected {}, playing {}, paused {}\n  \
             sent {}, skipped {}, unanswered {}\n  cache {:.1} MB, complete {}\n  \
             device error: {}\n  media error: {}",
            index + 1,
            device.name,
            caps.width,
            caps.height,
            caps.shape,
            s.connected,
            s.playing.is_some(),
            s.paused,
            s.sent,
            s.skipped,
            s.unanswered,
            s.cached_bytes as f64 / 1e6,
            s.fully_cached,
            s.device_error.as_deref().unwrap_or("none"),
            s.media_error.as_deref().unwrap_or("none"),
        );
    }
    let _ = write!(out, "\nRecent log:\n{}", logging::recent(40));
    for device in &devices {
        if let Some((_, serial)) = device.id.split_once('-') {
            out = out.replace(serial, "(serial)");
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        out = out.replace(&*home.to_string_lossy(), "%USERPROFILE%");
    }
    out
}

fn windows_version() -> String {
    windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_string("CurrentBuildNumber"))
        .map_or("unknown".into(), |build| format!("build {build}"))
}
