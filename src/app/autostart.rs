//! The per-user "Run" entry. The registry is the only place this is stored.

use windows_registry::CURRENT_USER;

use super::shell::BACKGROUND_ARG;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Omni LCD Controller";
/// Used up to 0.1.0-alpha.4.
const OLD_VALUE: &str = "TTPal";

pub fn enabled() -> bool {
    CURRENT_USER
        .open(KEY)
        .and_then(|key| key.get_string(VALUE))
        .is_ok()
}

/// Replaces the entry of the old program with one for this program.
pub fn adopt_old() -> anyhow::Result<()> {
    let key = CURRENT_USER.create(KEY)?;
    if key.get_string(OLD_VALUE).is_ok() {
        set(true)?;
        key.remove_value(OLD_VALUE)?;
    }
    Ok(())
}

pub fn set(enabled: bool) -> anyhow::Result<()> {
    let key = CURRENT_USER.create(KEY)?;
    if enabled {
        let program = std::env::current_exe()?;
        key.set_string(VALUE, format!("\"{}\" {BACKGROUND_ARG}", program.display()))?;
    } else {
        key.remove_value(VALUE)?;
    }
    Ok(())
}
