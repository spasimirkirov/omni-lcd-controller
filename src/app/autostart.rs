//! The per-user "Run" entry. The registry is the only place this is stored.

use windows_registry::CURRENT_USER;

use super::shell::BACKGROUND_ARG;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "TTPal";

pub fn enabled() -> bool {
    CURRENT_USER
        .open(KEY)
        .and_then(|key| key.get_string(VALUE))
        .is_ok()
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
