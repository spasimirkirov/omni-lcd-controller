//! The control panel: a page for the local browser and its private WebSocket.
//!
//! Only this computer can connect, and every request needs the secret token that
//! the tray icon puts into the address. The page keeps it in storage that other
//! sites and ports cannot read, and sends it explicitly, so a foreign page cannot
//! act in the user's name.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::{interval, timeout};
use ttpal::config::{DeviceConfig, Settings};
use ttpal::controller::Controller;
use ttpal::devices::{DisplayCapabilities, DisplayShape, EncodedFrame};
use ttpal::media::transform::Rotation;
use ttpal::media::{MediaReader, RenderOptions};
use ttpal::sensors::Sensor;
use ttpal::system;

use super::library::{self, Library};
use super::preview::Preview;
use super::{autostart, report};

pub const PORT: u16 = 47632;
const MAX_UPLOAD: u64 = 128 * 1024 * 1024;
const MAX_COMMAND: usize = 64 * 1024;
const PREVIEW_INTERVAL: Duration = Duration::from_millis(50);
/// The state is sent on every this many preview intervals.
const STATE_EVERY: u32 = 10;
const CONTENT_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'";

struct Shared {
    controller: Arc<Controller>,
    library: Library,
    token: String,
}

type AppState = Arc<Shared>;

/// Stops the server when dropped.
pub struct Panel {
    token: String,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Panel {
    pub fn start(
        controller: Arc<Controller>,
        library: Library,
        token_file: &Path,
    ) -> anyhow::Result<Self> {
        let token = load_token(token_file)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).map_err(|e| {
            anyhow::anyhow!("The control panel cannot use port {PORT} on this computer: {e}")
        })?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(2)
            .build()?;
        let app = router(Arc::new(Shared {
            controller,
            library,
            token: token.clone(),
        }));
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("panel".into())
            .spawn(move || {
                runtime.block_on(async {
                    let result = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => tokio::select! {
                            result = async { axum::serve(listener, app).await } => result,
                            _ = stopped => Ok(()),
                        },
                        Err(e) => Err(e),
                    };
                    if let Err(e) = result {
                        log::error!("control panel stopped: {e}");
                    }
                });
                // Open pages must not delay the exit.
                runtime.shutdown_timeout(Duration::from_secs(1));
            })?;
        Ok(Self {
            token,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// The token is in the fragment, which browsers never send to a server.
    pub fn url(&self, page: &str) -> String {
        format!("http://127.0.0.1:{PORT}/#token={}&page={page}", self.token)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Kept between runs, so an open page keeps working after a restart.
fn load_token(path: &Path) -> anyhow::Result<String> {
    if let Ok(token) = std::fs::read_to_string(path)
        && token.len() == 64
        && token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(token);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(path, &token)?;
    Ok(token)
}

fn router(state: AppState) -> Router {
    let page = |kind: &'static str, content: &'static str| {
        get(move || async move { ([(header::CONTENT_TYPE, kind)], content) })
    };
    let html = page(
        "text/html; charset=utf-8",
        include_str!("../../web/index.html"),
    );
    let css = page("text/css; charset=utf-8", include_str!("../../web/app.css"));
    let js = page(
        "text/javascript; charset=utf-8",
        include_str!("../../web/app.js"),
    );
    let svg = page("image/svg+xml", include_str!("../../web/icon.svg"));
    Router::new()
        .route("/", html)
        .route("/app.css", css)
        .route("/app.js", js)
        .route("/icon.svg", svg)
        .route("/panel/socket", get(socket))
        .route("/panel/report", get(diagnostics))
        .route("/panel/media/{name}", get(download).post(upload))
        .layer(middleware::from_fn(guard))
        .with_state(state)
}

/// Checks every request for a foreign host name (DNS rebinding) or origin.
async fn guard(request: Request, next: Next) -> Response {
    if !local(request.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CONTENT_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn local(headers: &HeaderMap) -> bool {
    let is = |value: &HeaderValue, prefix: &str| {
        value.as_bytes() == format!("{prefix}127.0.0.1:{PORT}").as_bytes()
    };
    headers.get(header::HOST).is_some_and(|v| is(v, ""))
        && headers.get(header::ORIGIN).is_none_or(|v| is(v, "http://"))
}

fn token_matches(expected: &str, given: &str) -> bool {
    // Compares all bytes, so the time does not reveal how many were right.
    expected.len() == given.len()
        && expected
            .bytes()
            .zip(given.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn authorized(state: &Shared, headers: &HeaderMap) -> bool {
    let token = headers.get("x-ttpal-token").and_then(|v| v.to_str().ok());
    token.is_some_and(|t| token_matches(&state.token, t))
}

async fn diagnostics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    report::text(&state.controller).into_response()
}

async fn download(
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&state, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(path) = state.library.resolve(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => bytes.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Stores a file and answers with its final name.
async fn upload(
    State(state): State<AppState>,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !authorized(&state, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !library::valid(&name) {
        let message = "Use a PNG, JPEG, BMP, GIF or WebP file with a simple name.";
        return (StatusCode::BAD_REQUEST, message).into_response();
    }
    let temporary = state.library.temporary();
    let result = receive(body, temporary.clone()).await;
    let state = state.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let stored = result
            .and_then(|()| check_media(&temporary))
            .and_then(|()| {
                let name = state.library.add(&temporary, &name);
                name.map_err(|e| format!("Cannot save the file: {e}"))
            });
        if stored.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        stored
    });
    match stored.await {
        Ok(Ok(name)) => name.into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Writes the body piece by piece, so large files do not fill the memory.
async fn receive(mut body: Body, path: PathBuf) -> Result<(), String> {
    let failed = |e: io::Error| format!("Cannot save the file: {e}");
    let mut file = std::fs::File::create(path).map_err(failed)?;
    let mut size = 0;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| "The upload was interrupted.".to_owned())?;
        if let Ok(data) = frame.into_data() {
            size += data.len() as u64;
            if size > MAX_UPLOAD {
                return Err(format!("The file is over {} MB.", MAX_UPLOAD >> 20));
            }
            io::Write::write_all(&mut file, &data).map_err(failed)?;
        }
    }
    Ok(())
}

fn check_media(path: &Path) -> Result<(), String> {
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

async fn socket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(MAX_COMMAND)
        .on_upgrade(move |socket| session(socket, state))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Command {
    /// The displays whose pictures the page wants to see, and whether it shows
    /// sensor values.
    Watch {
        devices: Vec<String>,
        sensors: bool,
    },
    /// Preview unsaved changes; without a configuration the preview ends.
    Draft {
        device: String,
        config: Option<DeviceConfig>,
    },
    Apply {
        device: String,
        config: DeviceConfig,
    },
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
    Rescan,
}

struct Session {
    state: AppState,
    watched: Vec<String>,
    sensors: bool,
    /// Unsaved changes of one display.
    preview: Option<(String, Preview)>,
    /// The last picture sent to the page, by device ID.
    shown: HashMap<String, EncodedFrame>,
}

async fn session(mut socket: WebSocket, state: AppState) {
    let hello = timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(token)))) = hello else {
        return;
    };
    if !token_matches(&state.token, &token) {
        let _ = socket.send(Message::text(r#"{"type":"denied"}"#)).await;
        return;
    }
    let mut session = Session {
        state,
        watched: Vec::new(),
        sensors: false,
        preview: None,
        shown: HashMap::new(),
    };
    let mut ticks = interval(PREVIEW_INTERVAL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut count = 0;
    loop {
        let mut messages = Vec::new();
        tokio::select! {
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    let result = serde_json::from_str(&text)
                        .map_err(|e| format!("Invalid command: {e}"))
                        .and_then(|command| session.handle(command));
                    if let Err(message) = result {
                        messages.push(Message::text(
                            json!({"type": "error", "message": message}).to_string(),
                        ));
                    }
                    // Shows the effect at once.
                    count = 0;
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            _ = ticks.tick() => {
                if count == 0 {
                    messages.push(Message::text(session.state_json()));
                }
                count = (count + 1) % STATE_EVERY;
                messages.extend(session.pictures());
            }
        }
        for message in messages {
            if socket.send(message).await.is_err() {
                return;
            }
        }
    }
}

impl Session {
    fn handle(&mut self, command: Command) -> Result<(), String> {
        let controller = &self.state.controller;
        match command {
            Command::Watch { devices, sensors } => {
                self.watched = devices;
                self.sensors = sensors;
                self.preview = None;
                self.shown.clear();
            }
            Command::Draft { config: None, .. } => {
                self.preview = None;
                self.shown.clear();
            }
            Command::Draft {
                device: id,
                config: Some(config),
            } => {
                let config = self.with_path(config)?;
                let cache = controller.settings().cache_mb;
                if let Some((_, preview)) = self.preview.as_mut().filter(|(d, _)| *d == id) {
                    preview.update(&config, cache);
                } else if let Some(device) = controller.device(&id) {
                    let preview =
                        Preview::start(device.capabilities, &config, cache, controller.sensors());
                    let preview = preview.map_err(|e| format!("No preview: {e}"))?;
                    self.preview = Some((id, preview));
                    self.shown.clear();
                }
            }
            Command::Apply { device, config } => {
                if !controller.devices().iter().any(|d| d.id == device) {
                    return Err("This display is no longer known.".into());
                }
                controller.apply(&device, self.with_path(config)?);
                self.preview = None;
                self.shown.clear();
            }
            Command::Play { device } => {
                let paused = |s: &ttpal::player::Status| s.playing && s.paused;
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
                    .any(|d| file_name(&d.config).as_deref() == Some(&name));
                if used {
                    return Err("A display uses this file. Choose another one first.".into());
                }
                self.state
                    .library
                    .remove(&name)
                    .map_err(|e| format!("Cannot delete the file: {e}"))?;
            }
            Command::DismissNotice => controller.set_notice(None),
            Command::Rescan => controller.rescan(),
        }
        Ok(())
    }

    /// The page only knows file names; everything else works with paths.
    fn with_path(&self, mut config: DeviceConfig) -> Result<DeviceConfig, String> {
        if let Some(name) = &config.profile.media {
            let name = name.to_string_lossy();
            let path = self.state.library.resolve(&name);
            config.profile.media =
                Some(path.ok_or_else(|| format!("{name} is not in the media library."))?);
        }
        Ok(config)
    }

    fn state_json(&self) -> String {
        let controller = &self.state.controller;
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
                config.profile.media = file_name(&d.config).map(PathBuf::from);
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
                })
            })
            .collect();
        let preview_error = self
            .preview
            .as_ref()
            .and_then(|(_, p)| p.status().media_error);
        // Reading a value keeps its sensor active, so only visible ones are read.
        let sensors = self.sensors.then(|| {
            let sensors = controller.sensors();
            json!({
                "values": Sensor::ALL.map(|s| (s, sensors.read(s)))
                    .into_iter()
                    .map(|(s, value)| json!([s, value]))
                    .collect::<Vec<_>>(),
                "hardware": sensors.hardware(),
            })
        });
        json!({
            "type": "state",
            "sensors": sensors,
            "version": env!("CARGO_PKG_VERSION"),
            "vendor_running": controller.vendor_running(),
            "notice": controller.notice(),
            "preview_error": preview_error,
            "settings": controller.settings(),
            "autostart": autostart::enabled(),
            "devices": devices,
            "media": self.state.library.list(),
            "memory": system::working_set(),
            "cpu_ms": system::cpu_time().as_millis() as u64,
        })
        .to_string()
    }

    /// The current pictures, if they are new: one byte with the quarter turns the
    /// picture was given for the hardware, the length of the device ID, the ID,
    /// and the JPEG.
    fn pictures(&mut self) -> Vec<Message> {
        let mut messages = Vec::new();
        for id in &self.watched {
            let (frame, orientation) = match &self.preview {
                Some((device, preview)) if device == id => {
                    (preview.status().frame, preview.orientation())
                }
                _ => match self.state.controller.device(id) {
                    Some(device) => (device.status.frame, device.config.orientation),
                    None => continue,
                },
            };
            let Some(frame) = frame else {
                continue;
            };
            let same = |shown: &EncodedFrame| Arc::ptr_eq(&shown.jpeg, &frame.jpeg);
            if self.shown.get(id).is_some_and(same) {
                continue;
            }
            let turns = match orientation {
                Rotation::R0 => 0,
                Rotation::R90 => 1,
                Rotation::R180 => 2,
                Rotation::R270 => 3,
            };
            let Ok(length) = u8::try_from(id.len()) else {
                continue;
            };
            let mut message = vec![turns, length];
            message.extend_from_slice(id.as_bytes());
            message.extend_from_slice(&frame.jpeg);
            self.shown.insert(id.clone(), frame);
            messages.push(Message::binary(message));
        }
        messages
    }
}

fn file_name(config: &DeviceConfig) -> Option<String> {
    let name = config.profile.media.as_ref()?.file_name()?;
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(host: &str, origin: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        headers
    }

    #[test]
    fn foreign_hosts_and_origins_are_refused() {
        let own = "127.0.0.1:47632";
        assert!(local(&headers(own, None)));
        assert!(local(&headers(own, Some("http://127.0.0.1:47632"))));
        assert!(!local(&headers("evil.example:47632", None)));
        assert!(!local(&headers(own, Some("https://evil.example"))));
        assert!(!local(&headers(own, Some("http://127.0.0.1:8800"))));
        assert!(!local(&headers(own, Some("null"))));
        assert!(!local(&HeaderMap::new()));
    }

    #[test]
    fn tokens() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abc", "abd"));
        assert!(!token_matches("abc", ""));
        let path = std::env::temp_dir().join(format!("ttpal-token-{}", std::process::id()));
        let first = load_token(&path).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(load_token(&path).unwrap(), first);
        std::fs::write(&path, "short").unwrap();
        assert_ne!(load_token(&path).unwrap(), first);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn commands_match_the_page() {
        for text in [
            r#"{"cmd":"watch","devices":["a"],"sensors":true}"#,
            r#"{"cmd":"draft","device":"a"}"#,
            r#"{"cmd":"draft","device":"a","config":{"orientation":"R180","profile":{"media":"a.gif","transform":{"scaling":{"manual":{"scale":1.5,"x":0,"y":3}},"rotation":"R90"},"overlays":[{"sensor":"gpu_load","align":"left"}]}}}"#,
            r#"{"cmd":"apply","device":"a","config":{"profile":{"transform":{"scaling":"center_crop"}}}}"#,
            r#"{"cmd":"settings","settings":{"log_level":"DEBUG"}}"#,
            r#"{"cmd":"delete_media","name":"a.gif"}"#,
            r#"{"cmd":"rescan"}"#,
        ] {
            serde_json::from_str::<Command>(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        }
    }
}
