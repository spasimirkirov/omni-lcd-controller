//! Persistent settings, stored as JSON in `%LOCALAPPDATA%\Omni LCD Controller`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::media::RenderOptions;
use crate::media::transform::{Rotation, Transform};
use crate::overlay::Overlay;
use crate::player::Media;
use crate::scenes::Scene;

const BACKGROUND_QUALITY: u8 = 92;
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Open the window when Omni LCD starts; otherwise only the icon appears.
    pub open_panel: bool,
    pub auto_reconnect: bool,
    /// Used for displays that have no profile yet.
    pub default_fps: u32,
    /// Limit for encoded frames, per display.
    pub cache_mb: u32,
    pub log_level: log::LevelFilter,
    /// Ask GitHub once a day whether there is a newer version.
    pub check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            open_panel: true,
            auto_reconnect: true,
            default_fps: 30,
            cache_mb: 16,
            log_level: log::LevelFilter::Info,
            check_updates: true,
        }
    }
}

/// What one display shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub media: Option<PathBuf>,
    pub transform: Transform,
    pub quality: u8,
    pub looping: bool,
    pub speed: f64,
    pub max_fps: u32,
    /// `None` leaves the display's own brightness alone.
    pub brightness: Option<u8>,
    pub overlay: Overlay,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            media: None,
            transform: Transform::default(),
            quality: 85,
            looping: true,
            speed: 1.0,
            max_fps: 30,
            brightness: None,
            overlay: Overlay::default(),
        }
    }
}

impl Profile {
    pub fn media(&self, orientation: Rotation, cache_mb: u32) -> Option<Media> {
        if self.media.is_none() && self.overlay.is_empty() {
            return None;
        }
        // Frames under sensor values are encoded twice, so the first pass keeps more.
        let quality = if self.overlay.is_empty() {
            self.quality
        } else {
            self.quality.max(BACKGROUND_QUALITY)
        };
        Some(Media {
            path: self.media.clone(),
            render: RenderOptions {
                orientation,
                transform: self.transform,
                quality,
                cache_bytes: cache_mb as usize * 1024 * 1024,
            },
            looping: self.looping,
        })
    }
}

/// The orientation belongs to the display, not to the profile, so that profiles
/// can be shared between displays.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceConfig {
    pub orientation: Rotation,
    pub profile: Profile,
}

/// Access for other programs on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Api {
    pub enabled: bool,
    pub port: u16,
    pub apps: Vec<App>,
}

impl Default for Api {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 47632,
            apps: Vec::new(),
        }
    }
}

/// A program the user allowed to control displays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    /// SHA-256 of the token in hex. The token itself is shown once and not kept.
    pub token_hash: String,
    /// Address of the web page that may use the token, such as
    /// `http://localhost:5173`. Pages are refused without it.
    #[serde(default)]
    pub origin: Option<String>,
    /// IDs of the displays it may see and control.
    pub devices: Vec<String>,
    pub max_priority: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub schema_version: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub api: Api,
    /// By device ID.
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceConfig>,
    /// Never empty after loading.
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub active_scene: u32,
    /// The scene that comes back when the program that replaced it ends.
    #[serde(default)]
    pub return_to: Option<u32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            settings: Settings::default(),
            api: Api::default(),
            devices: BTreeMap::new(),
            scenes: Vec::new(),
            active_scene: 0,
            return_to: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("invalid file: {0}")]
    Format(#[from] serde_json::Error),
}

/// Overrides the data folder, for tests next to an installed copy.
pub const DATA_DIR_VARIABLE: &str = "OMNI_LCD_DATA_DIR";

/// `%LOCALAPPDATA%\Omni LCD Controller`
pub fn data_dir() -> PathBuf {
    if let Some(directory) = std::env::var_os(DATA_DIR_VARIABLE) {
        return directory.into();
    }
    let (old, new) = data_dirs();
    // The old folder is only left when it could not be moved.
    if old.is_dir() && !new.exists() {
        old
    } else {
        new
    }
}

/// The folder used up to 0.1.0-alpha.4, when the program was called TTPal, and the
/// current one.
fn data_dirs() -> (PathBuf, PathBuf) {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    (base.join("TTPal"), base.join("Omni LCD Controller"))
}

/// Moves the data of TTPal to the current folder. `false` means there was nothing to
/// do. Must be called before anything uses the folder.
pub fn adopt_old_data() -> std::io::Result<bool> {
    if std::env::var_os(DATA_DIR_VARIABLE).is_some() {
        return Ok(false);
    }
    let (old, new) = data_dirs();
    move_data(&old, &new)
}

fn move_data(old: &Path, new: &Path) -> std::io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    // The browser of a window that was just closed may hold its files for a moment.
    let mut attempts = 0;
    while let Err(e) = fs::rename(old, new) {
        attempts += 1;
        if attempts == 50 {
            return Err(e);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // The settings contain the full paths of the media files.
    let path = new.join("config.json");
    let Ok(bytes) = fs::read(&path) else {
        return Ok(true);
    };
    // An unreadable file is reported when it is loaded.
    if let Ok(mut config) = serde_json::from_slice::<Value>(&bytes) {
        let devices = config.get_mut("devices").and_then(Value::as_object_mut);
        for device in devices.into_iter().flat_map(|d| d.values_mut()) {
            let Some(media) = device.pointer_mut("/profile/media") else {
                continue;
            };
            let moved = media
                .as_str()
                .and_then(|m| Path::new(m).strip_prefix(old).ok());
            if let Some(moved) = moved.map(|m| new.join(m)) {
                *media = json!(moved);
            }
        }
        write_atomic(&path, &serde_json::to_vec_pretty(&config)?)?;
    }
    Ok(true)
}

impl Config {
    /// Loads the file, or defaults if there is none. An unreadable file is moved
    /// aside, never overwritten; the second value explains that to the user.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let bytes = match fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            result => result,
        };
        let parse = |bytes: Vec<u8>| {
            let mut json = serde_json::from_slice(&bytes)?;
            convert_texts(&mut json);
            serde_json::from_value::<Self>(json)
        };
        let problem = match bytes.map(parse) {
            Ok(Ok(config)) if config.schema_version == SCHEMA_VERSION => return (config, None),
            Ok(Ok(config)) => format!("unknown version {}", config.schema_version),
            Ok(Err(e)) => e.to_string(),
            Err(e) => e.to_string(),
        };
        let seconds = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |elapsed| elapsed.as_secs());
        let backup = path.with_extension(format!("{seconds}.bak"));
        let kept = match fs::rename(path, &backup) {
            Ok(()) => format!("The old file was kept as {}.", backup.display()),
            Err(e) => format!("It could not be moved aside: {e}."),
        };
        let message = format!("Settings could not be loaded ({problem}). {kept}");
        (Self::default(), Some(message))
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        write_atomic(path, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

/// Versions up to 0.1.0-alpha.3 kept a list of freely placed texts. Their sensors
/// and colors move to the closest arrangement; plain texts are dropped.
fn convert_texts(config: &mut Value) {
    let devices = config.get_mut("devices").and_then(Value::as_object_mut);
    for (id, device) in devices.into_iter().flatten() {
        let Some(profile) = device.get_mut("profile").and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(Value::Array(texts)) = profile.remove("overlays") else {
            continue;
        };
        let sections: Vec<_> = texts
            .iter()
            .filter(|t| t["sensor"].is_string())
            .take(4)
            .map(|t| json!({"sensor": t["sensor"], "color": t["color"]}))
            .collect();
        let wide = id.starts_with("233d");
        let layout = match (sections.len(), wide) {
            (0, _) => continue,
            (1, _) => "whole",
            (2, true) => "columns2",
            (3, true) => "columns3",
            (_, true) => "columns4",
            (2, false) => "rows2",
            (3, false) => "rows3",
            (_, false) => "grid",
        };
        profile
            .entry("overlay")
            .or_insert_with(|| json!({"layout": layout, "sections": sections}));
    }
}

/// Readers see either the old or the new content, even after a crash.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let mut file = fs::File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::transform::{Rotation, Scaling};
    use crate::overlay::Layout;
    use crate::sensors::Sensor;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let name = format!("omni-lcd-config-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn data_of_the_old_program_moves() {
        let dir = TempDir::new("move");
        let (old, new) = (dir.0.join("TTPal"), dir.0.join("Omni"));
        assert!(!move_data(&old, &new).unwrap());
        fs::create_dir_all(old.join("media")).unwrap();
        fs::write(old.join("media/a.gif"), "gif").unwrap();
        let mut config = Config::default();
        let paths = [
            Some(old.join("media/a.gif")),
            Some("D:/other.gif".into()),
            None,
        ];
        for (id, media) in ["a", "b", "c"].into_iter().zip(paths) {
            let device = config.devices.entry(id.into()).or_default();
            device.profile.media = media;
        }
        config.save(&old.join("config.json")).unwrap();

        assert!(move_data(&old, &new).unwrap());
        assert!(!old.exists() && new.join("media/a.gif").is_file());
        let (moved, problem) = Config::load(&new.join("config.json"));
        assert_eq!(problem, None);
        config.devices.get_mut("a").unwrap().profile.media = Some(new.join("media/a.gif"));
        assert_eq!(moved, config);

        // Existing data is never replaced.
        fs::create_dir_all(&old).unwrap();
        assert!(!move_data(&old, &new).unwrap());
        assert!(old.exists());
    }

    #[test]
    fn round_trip() {
        let dir = TempDir::new("round");
        let path = dir.0.join("nested").join("config.json");
        let mut config = Config::default();
        let profile = Profile {
            media: Some("C:/pictures/анимация.gif".into()),
            transform: Transform {
                scaling: Scaling::Manual {
                    scale: 1.5,
                    x: -3.0,
                    y: 4.0,
                },
                rotation: Rotation::R270,
                background: [1, 2, 3],
                ..Default::default()
            },
            brightness: Some(40),
            ..Default::default()
        };
        let device = DeviceConfig {
            orientation: Rotation::R180,
            profile,
        };
        config.devices.insert("233c-x".into(), device);
        config.save(&path).unwrap();
        // Saving over an existing file works too.
        config.settings.cache_mb = 8;
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), (config, None));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn missing_fields_get_defaults() {
        let text = r#"{"schema_version": 1, "settings": {"cache_mb": 4}, "devices": {"a": {}}}"#;
        let config: Config = serde_json::from_str(text).unwrap();
        assert_eq!(config.settings.cache_mb, 4);
        assert!(config.settings.open_panel);
        assert_eq!(config.devices["a"], DeviceConfig::default());
    }

    #[test]
    fn old_texts_become_sections() {
        let dir = TempDir::new("texts");
        let path = dir.0.join("config.json");
        let text =
            |sensor: &str| format!(r#"{{"text":"x","sensor":{sensor},"color":[1,2,3],"x":0.5}}"#);
        let list = [text("\"gpu_load\""), text("null"), text("\"cpu_load\"")].join(",");
        let profile = format!(r#"{{"profile":{{"max_fps":20,"overlays":[{list}]}}}}"#);
        let json = format!(
            r#"{{"schema_version":1,"devices":{{"233c-a":{profile},"233d-a":{profile}}}}}"#
        );
        fs::write(&path, json).unwrap();
        let (config, notice) = Config::load(&path);
        assert_eq!(notice, None);
        for (id, layout) in [("233c-a", Layout::Rows2), ("233d-a", Layout::Columns2)] {
            let profile = &config.devices[id].profile;
            assert_eq!((profile.max_fps, profile.overlay.layout), (20, layout));
            let sensors: Vec<_> = profile.overlay.sections.iter().map(|s| s.sensor).collect();
            assert_eq!(sensors, [Some(Sensor::GpuLoad), Some(Sensor::CpuLoad)]);
            assert_eq!(profile.overlay.sections[0].color, [1, 2, 3]);
        }
    }

    #[test]
    fn damaged_or_newer_files_are_kept() {
        for (name, text) in [("bad", "{oops"), ("new", r#"{"schema_version": 99}"#)] {
            let dir = TempDir::new(name);
            let path = dir.0.join("config.json");
            fs::write(&path, text).unwrap();
            let (config, warning) = Config::load(&path);
            assert_eq!(config, Config::default());
            assert!(warning.is_some());
            let backup = fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap();
            assert!(backup.path().extension().unwrap() == "bak");
            assert_eq!(fs::read_to_string(backup.path()).unwrap(), text);
        }
    }

    #[test]
    fn settings_that_cannot_be_read_are_kept() {
        let dir = std::env::temp_dir().join(format!("omni-lcd-locked-{}", std::process::id()));
        let path = dir.join("config.json");
        // Reading a folder fails like reading a damaged or protected file.
        fs::create_dir_all(&path).unwrap();
        let (config, notice) = Config::load(&path);
        config.save(&path).unwrap();
        assert!(notice.unwrap().contains(".bak"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
