//! What the page in the window can ask for. The page is part of the program and
//! talks to it directly; there is no server and no open port.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use omni_lcd::config::{App, DeviceConfig, Profile, Settings};
use omni_lcd::controller::Controller;
use omni_lcd::devices::{DisplayCapabilities, DisplayShape, EncodedFrame};
use omni_lcd::media::transform::Rotation;
use omni_lcd::media::{MediaReader, RenderOptions};
use omni_lcd::scenes::Scene;
use omni_lcd::sensors::Sensor;
use omni_lcd::system;
use serde::Deserialize;
use serde_json::json;
use tauri::State;
use tauri::ipc::{InvokeBody, Request, Response};

use super::api::{self, Server};
use super::library::{self, Library};
use super::preview::Preview;
use super::update::Updater;
use super::{autostart, report, request, shell};

const MAX_UPLOAD: usize = 128 * 1024 * 1024;

pub struct Panel {
    controller: Arc<Controller>,
    library: Library,
    session: Mutex<Session>,
    server: Mutex<Option<Server>>,
    updater: Updater,
}

/// What the open window shows.
#[derive(Default)]
struct Session {
    watched: Vec<String>,
    sensors: bool,
    /// Stands in for a display that is not connected.
    preview: Option<(String, Preview)>,
    /// The last picture sent to the page, by device ID.
    shown: HashMap<String, EncodedFrame>,
}

impl Panel {
    pub fn new(controller: Arc<Controller>, library: Library) -> Self {
        Self {
            controller,
            library,
            session: Mutex::default(),
            server: Mutex::default(),
            updater: Updater::default(),
        }
    }

    pub fn updater(&self) -> &Updater {
        &self.updater
    }

    /// Starts or stops the API for other programs, as the settings say.
    pub fn update_server(&self) -> Result<(), String> {
        let mut server = self.server.lock().unwrap_or_else(PoisonError::into_inner);
        // Dropped first, so the port is free again.
        *server = None;
        let api = self.controller.api();
        if api.enabled {
            let directory = omni_lcd::config::data_dir().join("guest");
            *server = Some(Server::start(
                self.controller.clone(),
                api.port,
                &directory,
            )?);
        }
        Ok(())
    }

    /// Must be called before the program ends.
    pub fn stop_server(&self) {
        *self.server.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Ends the preview and the sensor readings when the window is closed.
    pub fn closed(&self) {
        self.controller.save_changes();
        *self.session() = Session::default();
    }

    fn session(&self) -> MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// `async` runs these outside the main thread, which handles the window.

#[tauri::command(async)]
pub fn command(panel: State<'_, Panel>, command: Command) -> Result<(), String> {
    panel.handle(&mut panel.session(), command)
}

#[tauri::command(async)]
pub fn state(panel: State<'_, Panel>) -> Response {
    Response::new(panel.state_json(&panel.session()))
}

#[tauri::command(async)]
pub fn pictures(panel: State<'_, Panel>) -> Response {
    Response::new(panel.pictures(&mut panel.session()))
}

#[tauri::command(async)]
pub fn diagnostics(panel: State<'_, Panel>) -> String {
    report::text(&panel.controller)
}

/// Running programs that can be added to a scene.
#[tauri::command(async)]
pub fn programs() -> Vec<String> {
    system::programs_with_windows()
}

/// Connected devices that could be a display without support.
#[tauri::command(async)]
pub fn unlisted() -> Result<Response, String> {
    request::candidates().map(|v| Response::new(v.to_string()))
}

/// Opens the form for a display request in the browser. The answer is `false` when
/// the report was too long and must be pasted there.
#[tauri::command(async)]
pub fn request_display(answers: request::Answers) -> Result<bool, String> {
    let (address, complete) = request::address(&answers);
    match shell::open_url(&address) {
        true => Ok(complete),
        false => Err("Cannot open the browser.".into()),
    }
}

#[tauri::command(async)]
pub fn media(panel: State<'_, Panel>, name: String) -> Result<Response, String> {
    let path = panel
        .library
        .resolve(&name)
        .ok_or("There is no such file.")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(Response::new(bytes))
}

/// Stores the request body and answers with the final name of the file. The
/// wanted name is in the `name` header, encoded like a part of an address.
#[tauri::command(async)]
pub fn add_media(panel: State<'_, Panel>, request: Request<'_>) -> Result<String, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("The file is missing.".into());
    };
    let name = request.headers().get("name").and_then(|v| v.to_str().ok());
    let name = name.and_then(percent_decode).unwrap_or_default();
    if !library::valid(&name) {
        return Err("Use a PNG, JPEG, BMP, GIF or WebP file with a simple name.".into());
    }
    if bytes.len() > MAX_UPLOAD {
        return Err(format!("The file is over {} MB.", MAX_UPLOAD >> 20));
    }
    let failed = |e: std::io::Error| format!("Cannot save the file: {e}");
    let temporary = panel.library.temporary();
    let stored = std::fs::write(&temporary, bytes)
        .map_err(failed)
        .and_then(|()| check_media(&temporary))
        .and_then(|()| panel.library.add(&temporary, &name).map_err(failed));
    if stored.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    stored
}

#[derive(Debug, Deserialize)]
pub struct NewApp {
    name: String,
    origin: Option<String>,
    devices: Vec<String>,
    max_priority: u8,
}

/// Gives a program access and returns its token, which is not stored.
#[tauri::command(async)]
pub fn add_app(panel: State<'_, Panel>, app: NewApp) -> Result<String, String> {
    const MAX_APPS: usize = 32;
    let name: String = app.name.trim().chars().take(60).collect();
    if name.is_empty() {
        return Err("Enter a name for the program.".into());
    }
    if app.devices.is_empty() {
        return Err("Choose at least one display.".into());
    }
    let origin = app.origin.as_deref().map(str::trim).unwrap_or_default();
    let origin = match origin {
        "" => None,
        address => Some(page_origin(address).ok_or(
            "Enter the address of the web page like http://localhost:5173, or leave it empty.",
        )?),
    };
    let token = api::random(32)?;
    let entry = App {
        id: api::random(8)?,
        name,
        token_hash: api::hash(&token),
        origin,
        devices: app.devices,
        max_priority: app.max_priority.min(100),
    };
    let mut added = false;
    panel.controller.update_api(|api| {
        added = api.apps.len() < MAX_APPS;
        if added {
            api.apps.push(entry);
        }
    });
    match added {
        true => Ok(token),
        false => Err("There are too many programs. Remove one first.".into()),
    }
}

/// `http://LOCALHOST:5173/page` -> `http://localhost:5173`, as browsers send it.
fn page_origin(address: &str) -> Option<String> {
    let url = tauri::Url::parse(address).ok()?;
    let web = matches!(url.scheme(), "http" | "https") && url.host_str().is_some();
    web.then(|| url.origin().ascii_serialization())
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let digit = |b: u8| char::from(b).to_digit(16);
                (digit(bytes.next()?)? * 16 + digit(bytes.next()?)?) as u8
            }
            _ => byte,
        });
    }
    String::from_utf8(out).ok()
}

pub fn check_media(path: &Path) -> Result<(), String> {
    let small = DisplayCapabilities {
        width: 16,
        height: 16,
        shape: DisplayShape::Rectangle,
        brightness: false,
        coolant: false,
        max_frame_bytes: usize::MAX,
    };
    MediaReader::open(Some(path), RenderOptions::default(), small)
        .and_then(|mut reader| reader.next_frame(|_| true))
        .map(|_| ())
        .map_err(|e| format!("This file cannot be shown: {e}"))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// The displays whose pictures the page wants to see, and whether it shows
    /// sensor values.
    Watch {
        devices: Vec<String>,
        sensors: bool,
    },
    /// Shows a changed profile at once.
    Apply {
        device: String,
        /// The active scene when the change was made. A program may have started
        /// since then, and the change does not belong to its scene.
        scene: Option<u32>,
        config: DeviceConfig,
    },
    SelectScene {
        id: u32,
    },
    AddScene {
        name: String,
    },
    ChangeScene {
        id: u32,
        name: String,
        programs: Vec<String>,
    },
    DeleteScene {
        id: u32,
    },
    /// Writes the changes to the disk, after the last of them.
    Save,
    Play {
        device: String,
    },
    Pause {
        device: String,
    },
    Stop {
        device: String,
    },
    Settings {
        settings: Settings,
    },
    Autostart {
        enabled: bool,
    },
    DeleteMedia {
        name: String,
    },
    DismissNotice,
    CheckUpdate,
    InstallUpdate,
    Rescan,
    OpenLink {
        link: Link,
    },
    Api {
        enabled: bool,
        port: u16,
    },
    RemoveApp {
        id: String,
    },
}

/// The page can only open these addresses.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Donate,
    Source,
    Guide,
    Releases,
}

impl Link {
    fn address(self) -> &'static str {
        match self {
            Self::Donate => "https://ko-fi.com/skirov",
            Self::Source => "https://github.com/spasimirkirov/omni-lcd-controller",
            Self::Releases => "https://github.com/spasimirkirov/omni-lcd-controller/releases",
            Self::Guide => {
                "https://github.com/spasimirkirov/omni-lcd-controller/blob/main/docs/ADD_A_DISPLAY.md"
            }
        }
    }
}

impl Panel {
    fn handle(&self, session: &mut Session, command: Command) -> Result<(), String> {
        let controller = &self.controller;
        match command {
            Command::Watch { devices, sensors } => {
                session.watched = devices;
                session.sensors = sensors;
                session.preview = None;
                session.shown.clear();
            }
            Command::Apply { scene, .. }
                if scene.is_some_and(|id| id != controller.active_scene()) => {}
            Command::Apply { device, config, .. } => {
                if !controller.devices().iter().any(|d| d.id == device) {
                    return Err("This display is no longer known.".into());
                }
                controller.apply(&device, self.with_path(config)?);
            }
            Command::SelectScene { id } => controller.select_scene(id),
            Command::AddScene { name } => controller.add_scene(&name)?,
            Command::ChangeScene { id, name, programs } => {
                controller.change_scene(id, &name, &programs)?;
            }
            Command::DeleteScene { id } => controller.delete_scene(id)?,
            Command::Save => controller.save_changes(),
            Command::Play { device } => {
                let paused = |s: &omni_lcd::player::Status| s.playing && s.paused;
                let devices = controller.devices();
                match devices.iter().find(|d| d.id == device) {
                    Some(d) if paused(&d.status) => controller.set_paused(&device, false),
                    _ => controller.restore(&device),
                }
            }
            Command::Pause { device } => controller.set_paused(&device, true),
            Command::Stop { device } => controller.stop(&device),
            Command::Settings { mut settings } => {
                settings.default_fps = settings.default_fps.clamp(1, 60);
                settings.cache_mb = settings.cache_mb.min(256);
                log::set_max_level(settings.log_level);
                controller.set_settings(settings);
            }
            Command::Autostart { enabled } => autostart::set(enabled)
                .map_err(|e| format!("Cannot change automatic start: {e}"))?,
            Command::DeleteMedia { name } => {
                let used = controller
                    .devices()
                    .iter()
                    .any(|d| file_name(&d.config.profile).as_deref() == Some(&name));
                if used {
                    return Err("A display uses this file. Choose another one first.".into());
                }
                let (scenes, active, _) = controller.scenes();
                let uses = |s: &&Scene| {
                    let mut names = s.devices.values().filter_map(file_name);
                    s.id != active && names.any(|n| n == name)
                };
                if let Some(scene) = scenes.iter().find(uses) {
                    return Err(format!("The profile {} uses this file.", scene.name));
                }
                self.library
                    .remove(&name)
                    .map_err(|e| format!("Cannot delete the file: {e}"))?;
            }
            Command::DismissNotice => controller.set_notice(None),
            Command::CheckUpdate => self.updater.check_now(),
            Command::InstallUpdate => {
                // The installer closes the program.
                controller.save_changes();
                self.updater.install()?;
            }
            Command::Rescan => controller.rescan(),
            Command::Api { enabled, port } => {
                if port < 1024 {
                    return Err("Use a port from 1024 to 65535.".into());
                }
                controller.update_api(|api| (api.enabled, api.port) = (enabled, port));
                self.update_server()?;
            }
            Command::RemoveApp { id } => {
                controller.update_api(|api| api.apps.retain(|a| a.id != id));
            }
            Command::OpenLink { link } => {
                if !shell::open_url(link.address()) {
                    return Err(format!("Cannot open {}", link.address()));
                }
            }
        }
        Ok(())
    }

    /// The page only knows file names; everything else works with paths.
    fn with_path(&self, mut config: DeviceConfig) -> Result<DeviceConfig, String> {
        if let Some(name) = &config.profile.media {
            let name = name.to_string_lossy();
            let path = self.library.resolve(&name);
            config.profile.media =
                Some(path.ok_or_else(|| format!("{name} is not in the media library."))?);
        }
        Ok(config)
    }

    fn state_json(&self, session: &Session) -> String {
        let controller = &self.controller;
        let devices: Vec<_> = controller
            .devices()
            .into_iter()
            .map(|d| {
                let s = &d.status;
                let errors: Vec<_> = [&s.media_error, &s.device_error]
                    .into_iter()
                    .flatten()
                    .collect();
                let mut config = d.config.clone();
                config.profile.media = file_name(&d.config.profile).map(PathBuf::from);
                json!({
                    "id": d.id,
                    "name": d.name,
                    "kind": d.kind,
                    "width": d.capabilities.width,
                    "height": d.capabilities.height,
                    "round": d.capabilities.shape == DisplayShape::Circle,
                    "brightness": d.capabilities.brightness,
                    "connected": s.connected,
                    "playing": s.playing,
                    "paused": s.paused,
                    "sent": s.sent,
                    "skipped": s.skipped,
                    "errors": errors,
                    "config": config,
                    "guest": d.guest,
                })
            })
            .collect();
        let preview_error = session
            .preview
            .as_ref()
            .and_then(|(_, p)| p.status().media_error);
        // Reading a value keeps its sensor active, so only visible ones are read.
        let sensors = session.sensors.then(|| {
            let sensors = controller.sensors();
            json!({
                "values": Sensor::ALL.map(|s| (s, sensors.read(s)))
                    .into_iter()
                    .map(|(s, value)| json!([s, value]))
                    .collect::<Vec<_>>(),
                "hardware": sensors.hardware(),
            })
        });
        let (scenes, active, return_to) = controller.scenes();
        let scenes = scenes.iter().map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "programs": s.programs,
                "media": s.devices.values().filter_map(file_name).collect::<Vec<_>>(),
            })
        });
        let api = controller.api();
        let apps = api.apps.iter().map(|a| {
            json!({"id": a.id, "name": a.name, "origin": a.origin, "devices": a.devices, "max_priority": a.max_priority})
        });
        json!({
            "sensors": sensors,
            "scenes": scenes.collect::<Vec<_>>(),
            "active_scene": active,
            "return_to": return_to,
            "cpu_temperature": omni_lcd::cpu_service::cpu_temperature().is_some(),
            "api": {
                "enabled": api.enabled,
                "port": api.port,
                "running": self.server.lock().unwrap_or_else(PoisonError::into_inner).is_some(),
                "apps": apps.collect::<Vec<_>>(),
            },
            "version": env!("CARGO_PKG_VERSION"),
            "update": self.updater.status(),
            "vendor_running": controller.vendor_running(),
            "notice": controller.notice(),
            "preview_error": preview_error,
            "settings": controller.settings(),
            "autostart": autostart::enabled(),
            "devices": devices,
            "media": self.library.list(),
            "memory": system::working_set(),
            "cpu_ms": system::cpu_time().as_millis() as u64,
        })
        .to_string()
    }

    /// Starts, updates or ends the preview for the display on the page.
    fn update_preview(&self, session: &mut Session) {
        let device = match &session.watched[..] {
            [id] => self.controller.device(id).filter(|d| !d.status.connected),
            _ => None,
        };
        let Some(device) = device else {
            session.preview = None;
            return;
        };
        let cache = self.controller.settings().cache_mb;
        if let Some((_, preview)) = session.preview.as_mut().filter(|(id, _)| *id == device.id) {
            preview.update(&device.config, cache);
            return;
        }
        let sensors = self.controller.sensors();
        match Preview::start(device.capabilities, &device.config, cache, sensors) {
            Ok(preview) => session.preview = Some((device.id, preview)),
            Err(e) => log::error!("no preview: {e}"),
        }
    }

    /// The pictures that changed since the last call. Each one is: the quarter
    /// turns it was given for the hardware (1 byte), the length of the device ID
    /// (1 byte), the length of the JPEG (4 bytes, little endian), the ID, the JPEG.
    fn pictures(&self, session: &mut Session) -> Vec<u8> {
        self.update_preview(session);
        let mut out = Vec::new();
        for id in &session.watched {
            let (frame, orientation) = match &session.preview {
                Some((device, preview)) if device == id => {
                    (preview.status().frame, preview.orientation())
                }
                _ => match self.controller.device(id) {
                    Some(device) => (device.status.frame, device.config.orientation),
                    None => continue,
                },
            };
            let Some(frame) = frame else {
                continue;
            };
            let same = |shown: &EncodedFrame| Arc::ptr_eq(&shown.jpeg, &frame.jpeg);
            if session.shown.get(id).is_some_and(same) {
                continue;
            }
            let turns = match orientation {
                Rotation::R0 => 0,
                Rotation::R90 => 1,
                Rotation::R180 => 2,
                Rotation::R270 => 3,
            };
            let (Ok(id_length), Ok(length)) =
                (u8::try_from(id.len()), u32::try_from(frame.jpeg.len()))
            else {
                continue;
            };
            out.extend([turns, id_length]);
            out.extend(length.to_le_bytes());
            out.extend(id.as_bytes());
            out.extend_from_slice(&frame.jpeg);
            session.shown.insert(id.clone(), frame);
        }
        out
    }
}

fn file_name(profile: &Profile) -> Option<String> {
    let name = profile.media.as_ref()?.file_name()?;
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_decoded() {
        assert_eq!(percent_decode("a%20b.gif").unwrap(), "a b.gif");
        assert_eq!(percent_decode("%D0%94%d0%b0.gif").unwrap(), "Да.gif");
        for bad in ["%", "%2", "%zz", "%ff"] {
            assert!(percent_decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn page_addresses_become_origins() {
        let origin = |a| page_origin(a);
        assert_eq!(
            origin("http://LocalHost:5173/a?b").unwrap(),
            "http://localhost:5173"
        );
        assert_eq!(
            origin("https://example.com:443").unwrap(),
            "https://example.com"
        );
        for bad in [
            "localhost:5173",
            "file:///c:/a.html",
            "null",
            "*",
            "http://",
        ] {
            assert!(origin(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn commands_match_the_page() {
        for text in [
            r#"{"cmd":"watch","devices":["a"],"sensors":true}"#,
            r#"{"cmd":"save"}"#,
            r#"{"cmd":"apply","device":"a","scene":2,"config":{}}"#,
            r#"{"cmd":"select_scene","id":2}"#,
            r#"{"cmd":"add_scene","name":"Game"}"#,
            r#"{"cmd":"change_scene","id":2,"name":"Game","programs":["game.exe"]}"#,
            r#"{"cmd":"delete_scene","id":2}"#,
            r#"{"cmd":"apply","device":"a","config":{"orientation":"R180","profile":{"media":"a.gif","transform":{"scaling":{"manual":{"scale":1.5,"x":0,"y":3}},"rotation":"R90"},"overlay":{"layout":"diagonal_up","style":"ring","size":70,"material":"acrylic","opacity":80,"backing":"color","backing_color":[0,0,0],"backing_opacity":30,"sections":[{"sensor":"gpu_load","color":[1,2,3]},{"sensor":null}]}}}}"#,
            r#"{"cmd":"apply","device":"a","config":{"profile":{"transform":{"scaling":"center_crop"}}}}"#,
            r#"{"cmd":"settings","settings":{"log_level":"DEBUG"}}"#,
            r#"{"cmd":"delete_media","name":"a.gif"}"#,
            r#"{"cmd":"rescan"}"#,
            r#"{"cmd":"check_update"}"#,
            r#"{"cmd":"install_update"}"#,
            r#"{"cmd":"open_link","link":"releases"}"#,
            r#"{"cmd":"api","enabled":true,"port":47632}"#,
            r#"{"cmd":"remove_app","id":"a"}"#,
            r#"{"cmd":"open_link","link":"donate"}"#,
            r#"{"cmd":"open_link","link":"source"}"#,
            r#"{"cmd":"open_link","link":"guide"}"#,
        ] {
            serde_json::from_str::<Command>(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        }
    }
}
