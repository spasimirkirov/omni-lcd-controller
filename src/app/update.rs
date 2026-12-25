//! Looks for new versions on GitHub and installs them when the user asks for it.
//!
//! Only the installer of a newer version with a valid signature is started. The private
//! key is not in the repository; `scripts/sign.mjs` uses it when a version is released.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use omni_lcd::config;
use omni_lcd::controller::Controller;
use semver::Version;
use serde::{Deserialize, Serialize};

use super::http;

const REPOSITORY: &str = "spasimirkirov/omni-lcd-controller";
const PUBLIC_KEY: &str = "RWSBxcf1ZCWIDHHVenraIXSxW1VxlAVY3/Kb9hCnD/HZ65RGDEXiEcjz";
/// Leaves the start of the computer to other things.
const FIRST_CHECK: Duration = Duration::from_secs(15);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_LIST: usize = 8 << 20;
const MAX_SETUP: usize = 128 << 20;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    /// Percent.
    Downloading(u8),
    Installing,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    phase: Phase,
    /// The newer version.
    available: Option<Version>,
    /// A check has ended without an error.
    checked: bool,
    error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Updater(Arc<Mutex<Status>>);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("checked by Cargo")
}

fn setup_name(version: &Version) -> String {
    format!("omni-lcd-v{version}-windows-x64-setup.exe")
}

/// The newest version that is newer than `current` and can be installed. Test versions
/// are only offered to people who already use one.
fn newest(list: &[u8], current: &Version) -> Result<Option<Version>, String> {
    let releases: Vec<Release> =
        serde_json::from_slice(list).map_err(|_| "the list of versions is not readable")?;
    let usable = |release: Release| {
        let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
        let has = |name: &str| release.assets.iter().any(|a| a.name == name);
        let setup = setup_name(&version);
        let complete = has(&setup) && has(&format!("{setup}.minisig"));
        let wanted = version.pre.is_empty() || !current.pre.is_empty();
        (!release.draft && complete && wanted && version > *current).then_some(version)
    };
    Ok(releases.into_iter().filter_map(usable).max())
}

fn verify(data: &[u8], signature: &[u8], name: &str) -> Result<(), String> {
    let check = || {
        let signature = Signature::decode(std::str::from_utf8(signature).ok()?).ok()?;
        let key = PublicKey::from_base64(PUBLIC_KEY).ok()?;
        key.verify(data, &signature, false).ok()?;
        (signature.trusted_comment() == name).then_some(())
    };
    check().ok_or_else(|| "the signature of the file is not valid".into())
}

/// The portable version has no installer to update.
fn installed() -> bool {
    std::env::current_exe().is_ok_and(|p| p.with_file_name("unins000.exe").is_file())
}

fn folder() -> PathBuf {
    config::data_dir().join("updates")
}

impl Updater {
    /// Looks for new versions regularly, as long as the settings allow it.
    pub fn start(&self, controller: Arc<Controller>) {
        let _ = std::fs::remove_dir_all(folder());
        let updater = self.clone();
        thread::spawn(move || {
            thread::sleep(FIRST_CHECK);
            loop {
                if controller.settings().check_updates {
                    updater.check();
                }
                thread::sleep(INTERVAL);
            }
        });
    }

    pub fn status(&self) -> Status {
        self.lock().clone()
    }

    pub fn check_now(&self) {
        let updater = self.clone();
        thread::spawn(move || updater.check());
    }

    /// Downloads and starts the installer, which closes this program and starts the new
    /// version.
    pub fn install(&self) -> Result<(), String> {
        if !installed() {
            return Err("This is the portable version. Download the new ZIP file instead.".into());
        }
        let version = {
            let mut status = self.lock();
            let Some(version) = status.available.clone() else {
                return Err("There is no newer version.".into());
            };
            if status.phase != Phase::Idle {
                return Ok(());
            }
            status.phase = Phase::Downloading(0);
            status.error = None;
            version
        };
        let updater = self.clone();
        thread::spawn(move || {
            let result = updater.run(&version);
            let mut status = updater.lock();
            status.phase = Phase::Idle;
            if let Err(e) = result {
                log::error!("no update to {version}: {e}");
                status.error = Some(format!("The update did not work: {e}."));
            }
        });
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Status> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check(&self) {
        {
            let mut status = self.lock();
            if status.phase != Phase::Idle {
                return;
            }
            status.phase = Phase::Checking;
            status.error = None;
        }
        let path = format!("/repos/{REPOSITORY}/releases?per_page=20");
        let result = http::get("api.github.com", &path, MAX_LIST, |_, _| {})
            .and_then(|list| newest(&list, &current()));
        let mut status = self.lock();
        status.phase = Phase::Idle;
        status.checked = result.is_ok();
        match result {
            Ok(version) => {
                if let Some(version) = &version {
                    log::info!("version {version} is available");
                }
                status.available = version;
            }
            Err(e) => {
                log::warn!("cannot look for a new version: {e}");
                status.error = Some(format!("Cannot look for a new version: {e}."));
            }
        }
    }

    fn run(&self, version: &Version) -> Result<(), String> {
        let name = setup_name(version);
        let path = format!("/{REPOSITORY}/releases/download/v{version}/{name}");
        let signature = http::get("github.com", &format!("{path}.minisig"), 4096, |_, _| {})?;
        let data = http::get("github.com", &path, MAX_SETUP, |received, expected| {
            let percent = (received * 100).checked_div(expected).unwrap_or(0).min(100);
            self.lock().phase = Phase::Downloading(percent as u8);
        })?;
        verify(&data, &signature, &name)?;

        self.lock().phase = Phase::Installing;
        let file = folder().join(&name);
        std::fs::create_dir_all(folder())
            .and_then(|()| std::fs::write(&file, &data))
            .map_err(|e| format!("the file cannot be saved: {e}"))?;
        log::info!("installing version {version}");
        // The installer keeps the choices made earlier and closes this program.
        const DETACHED_PROCESS: u32 = 8;
        let ended = Command::new(&file)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1"])
            .creation_flags(DETACHED_PROCESS)
            .status()
            .map_err(|e| format!("the installer does not start: {e}"))?;
        // Normally this program has ended by now.
        Err(format!("the installer ended with {ended}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(versions: &[&str]) -> Vec<u8> {
        let releases: Vec<_> = versions
            .iter()
            .map(|v| {
                let setup = format!("omni-lcd-v{v}-windows-x64-setup.exe");
                let signature = format!("{setup}.minisig");
                serde_json::json!({"tag_name": format!("v{v}"), "draft": false, "assets": [{"name": setup}, {"name": signature}]})
            })
            .collect();
        serde_json::to_vec(&releases).unwrap()
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let find = |versions: &[&str], own: &str| {
            let own = Version::parse(own).unwrap();
            newest(&list(versions), &own)
                .unwrap()
                .map(|v| v.to_string())
        };
        let some = |v: &str| Some(v.to_owned());
        let test = &["0.1.0-alpha.9", "0.1.0-alpha.10", "0.1.0-alpha.2"];
        assert_eq!(find(test, "0.1.0-alpha.6"), some("0.1.0-alpha.10"));
        assert_eq!(find(test, "0.1.0-alpha.10"), None);
        assert_eq!(find(&["0.1.0"], "0.1.0-alpha.10"), some("0.1.0"));
        // No test versions for people with a normal one.
        assert_eq!(find(&["0.2.0-alpha.1", "0.1.1"], "0.1.0"), some("0.1.1"));
        assert_eq!(find(&["0.2.0-alpha.1"], "0.1.0"), None);
    }

    #[test]
    fn incomplete_versions_are_ignored() {
        let own = Version::parse("0.1.0").unwrap();
        let text = String::from_utf8(list(&["0.2.0"])).unwrap();
        for (from, to) in [
            (".minisig", ".txt"),
            ("\"draft\":false", "\"draft\":true"),
            ("\"v0.2.0\"", "\"latest\""),
        ] {
            assert!(text.contains(from));
            assert_eq!(newest(text.replace(from, to).as_bytes(), &own), Ok(None));
        }
        assert!(newest(b"{}", &own).is_err());
    }

    #[test]
    fn signatures_are_checked() {
        const SIGNATURE: &str = "untrusted comment: Omni LCD Controller
RUSBxcf1ZCWIDIx+m0IBK2XUBGaYuJH1XByD16Q4AV02XpAim5W/JAR5R3MT/OrXMriDYGy85xQTvdzZ4EqRZpLYSK4+AOlZsAA=
trusted comment: hello-setup.exe
N1S7NWXZWh3l4kneoLHs6NOkrLdjNPS3PwuV6VgGTr5qVjfLgc4BxUA0I1y9ylqkoN7pBO+07f3FuLo9764qAA==
";
        let name = "hello-setup.exe";
        assert_eq!(verify(b"hello", SIGNATURE.as_bytes(), name), Ok(()));
        assert!(verify(b"hello!", SIGNATURE.as_bytes(), name).is_err());
        assert!(verify(b"hello", SIGNATURE.as_bytes(), "other-setup.exe").is_err());
        let renamed = SIGNATURE.replace("hello-setup", "other-setup");
        assert!(verify(b"hello", renamed.as_bytes(), "other-setup.exe").is_err());
        assert!(verify(b"hello", b"", name).is_err());
    }
}
