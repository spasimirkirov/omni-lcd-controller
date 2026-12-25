//! The local API for other programs, described in `docs/API.md`. Off by default,
//! reachable from this computer only, and every program needs its own token.
//!
//! Programs can show pictures on the displays the user chose for them, for a
//! limited time. They cannot read files, change settings or send USB commands.

use std::collections::HashMap;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use omni_lcd::config::App;
use omni_lcd::controller::{Controller, DeviceView};
use omni_lcd::devices::{DisplayShape, EncodedFrame};
use omni_lcd::leases::Lease;
use omni_lcd::media::{self, RenderOptions};
use omni_lcd::player::{Guest, Media};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, oneshot};
use tokio::time::{interval, timeout};

use super::panel::check_media;

const VERSION: u32 = 1;
const MAX_JSON: usize = 16 * 1024;
const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_MEDIA: usize = 32 * 1024 * 1024;
const MAX_REQUESTS: usize = 16;
const MAX_STREAMS: usize = 4;
const REQUEST_TIME: Duration = Duration::from_secs(30);
/// Requests per second for one program, and how many may come at once.
const RATE: f64 = 20.0;
const BURST: f64 = 40.0;
const LEASE_HEADER: &str = "x-omni-lcd-lease";

pub fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 256 random bits for a token, or fewer for an ID that is not secret.
pub fn random(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(hex(&buffer))
}

struct Shared {
    controller: Arc<Controller>,
    port: u16,
    /// Media files of programs, one per display, until the next start.
    directory: PathBuf,
    requests: Semaphore,
    streams: Semaphore,
    /// By program ID; the empty name counts failed logins.
    rates: Mutex<HashMap<String, Bucket>>,
}

/// Stops when dropped.
pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(controller: Arc<Controller>, port: u16, directory: &Path) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("The local API cannot use port {port}: {e}");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        // Left over from an earlier run.
        let _ = std::fs::remove_dir_all(directory);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(3)
            .build()
            .map_err(failed)?;
        let shared = Arc::new(Shared {
            controller,
            port,
            directory: directory.to_owned(),
            requests: Semaphore::new(MAX_REQUESTS),
            streams: Semaphore::new(MAX_STREAMS),
            rates: Mutex::default(),
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("api".into())
            .spawn(move || {
                runtime.block_on(async {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(e) => return log::error!("local API: {e}"),
                    };
                    let controller = shared.controller.clone();
                    tokio::select! {
                        result = async { axum::serve(listener, router(shared)).await } => {
                            log::error!("local API stopped: {result:?}");
                        }
                        () = expire(&controller) => {}
                        _ = stopped => {}
                    }
                });
                // Open streams must not delay the exit.
                runtime.shutdown_timeout(Duration::from_secs(1));
            })
            .map_err(failed)?;
        log::info!("local API on port {port}");
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn expire(controller: &Controller) {
    let mut ticks = interval(Duration::from_millis(250));
    loop {
        ticks.tick().await;
        controller.end_expired_leases();
    }
}

fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/devices/{id}", get(device))
        .route(
            "/api/v1/devices/{id}/override",
            post(acquire).delete(release),
        )
        .route("/api/v1/devices/{id}/heartbeat", post(heartbeat))
        .route("/api/v1/devices/{id}/image", post(image))
        .route("/api/v1/devices/{id}/media", post(show_media))
        .route("/api/v1/devices/{id}/stream", get(stream))
        .layer(DefaultBodyLimit::max(MAX_MEDIA))
        .layer(middleware::from_fn_with_state(shared.clone(), guard))
        .with_state(shared)
}

// ---- Errors ----

#[derive(Debug)]
struct Failure(StatusCode, &'static str, String);

impl Failure {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self(status, code, message.into())
    }
    fn lease() -> Self {
        let message = "This lease is over or belongs to another program.";
        Self::new(StatusCode::CONFLICT, "lease_ended", message)
    }
    fn busy() -> Self {
        let message = "Too many requests. Slow down.";
        Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", message)
    }
    fn picture(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "bad_picture", message)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, reply(json!({"error": self.1, "message": self.2}))).into_response()
    }
}

fn reply(value: Value) -> Response {
    let kind = [(header::CONTENT_TYPE, "application/json")];
    (kind, value.to_string()).into_response()
}

// ---- Access ----

struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn take(&mut self, now: Instant) -> bool {
        let gained = now.saturating_duration_since(self.at).as_secs_f64() * RATE;
        self.tokens = (self.tokens + gained).min(BURST);
        self.at = now;
        let allowed = self.tokens >= 1.0;
        if allowed {
            self.tokens -= 1.0;
        }
        allowed
    }
}

impl Shared {
    fn within_rate(&self, name: &str) -> bool {
        let now = Instant::now();
        let mut rates = self.rates.lock().unwrap_or_else(PoisonError::into_inner);
        let full = Bucket {
            tokens: BURST,
            at: now,
        };
        rates.entry(name.to_owned()).or_insert(full).take(now)
    }

    /// Finds the program with this token. A web page must also be the one the
    /// user named for it.
    fn login(&self, token: &str, origin: Option<&str>) -> Result<App, Failure> {
        let hash = hash(token);
        let api = self.controller.api();
        // Comparing hashes: the time only tells something about the hash.
        let app = api.apps.into_iter().find(|a| a.token_hash == hash);
        let app = app.filter(|a| origin.is_none() || a.origin.as_deref() == origin);
        let Some(app) = app else {
            if !self.within_rate("") {
                return Err(Failure::busy());
            }
            let message = "The token is missing, wrong or not meant for this page.";
            return Err(Failure::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                message,
            ));
        };
        if !self.within_rate(&app.id) {
            return Err(Failure::busy());
        }
        Ok(app)
    }

    fn app(&self, headers: &HeaderMap) -> Result<App, Failure> {
        let token = text(headers, header::AUTHORIZATION.as_str())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default();
        self.login(token, text(headers, header::ORIGIN.as_str()))
    }

    /// A display this program may use. Others look as if they did not exist.
    fn device(&self, app: &App, id: &str) -> Result<DeviceView, Failure> {
        let allowed = app.devices.iter().any(|d| d == id);
        let device = allowed.then(|| self.controller.device(id)).flatten();
        let message = "There is no such display, or this program may not use it.";
        device.ok_or_else(|| Failure::new(StatusCode::NOT_FOUND, "unknown_device", message))
    }
}

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// Checks every request before anything else. The host name stops web sites that
/// point their own name at this computer; the origin stops all pages that the
/// user did not name.
async fn guard(State(shared): State<Arc<Shared>>, request: Request, next: Next) -> Response {
    let Ok(_permit) = shared.requests.try_acquire() else {
        return Failure::busy().into_response();
    };
    let headers = request.headers();
    let port = shared.port;
    let host = text(headers, header::HOST.as_str()).unwrap_or_default();
    let own = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !own.iter().any(|h| h == host) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let origin = headers.get(header::ORIGIN).cloned();
    if let Some(origin) = &origin {
        let api = shared.controller.api();
        let known = |a: &App| {
            a.origin
                .as_ref()
                .is_some_and(|o| o.as_bytes() == origin.as_bytes())
        };
        if !api.apps.iter().any(known) {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        timeout(REQUEST_TIME, next.run(request))
            .await
            .unwrap_or_else(|_| StatusCode::REQUEST_TIMEOUT.into_response())
    };
    let headers = response.headers_mut();
    let mut set = |name, value| headers.insert(name, HeaderValue::from_static(value));
    set(header::CACHE_CONTROL, "no-store");
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if let Some(origin) = origin {
        set(header::VARY, "origin");
        set(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, DELETE");
        set(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            "authorization, content-type, x-omni-lcd-lease",
        );
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    response
}

// ---- Requests ----

type Api = State<Arc<Shared>>;
type Answer = Result<Response, Failure>;

async fn health() -> Response {
    reply(json!({"status": "ok", "api": VERSION, "version": env!("CARGO_PKG_VERSION")}))
}

/// Sizes are as the viewer sees them, so programs need not know how a display
/// is mounted.
fn describe(d: &DeviceView) -> Value {
    let (width, height) = d.capabilities.visible_size(d.config.orientation);
    json!({
        "id": d.id,
        "name": d.name,
        "kind": d.kind,
        "width": width,
        "height": height,
        "shape": if d.capabilities.shape == DisplayShape::Circle { "circle" } else { "rectangle" },
        "connected": d.status.connected,
        "playing": d.status.playing,
        "max_fps": d.config.profile.max_fps,
        "controlled_by": d.guest,
    })
}

async fn devices(State(shared): Api, headers: HeaderMap) -> Answer {
    let app = shared.app(&headers)?;
    let devices = shared.controller.devices();
    let own = devices.iter().filter(|d| app.devices.contains(&d.id));
    Ok(reply(
        json!({"devices": own.map(describe).collect::<Vec<_>>()}),
    ))
}

async fn device(State(shared): Api, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Answer {
    let app = shared.app(&headers)?;
    Ok(reply(describe(&shared.device(&app, &id)?)))
}

#[derive(Deserialize)]
#[serde(default)]
struct Wish {
    source: String,
    duration_ms: u64,
    priority: u8,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            source: String::new(),
            duration_ms: 30_000,
            priority: 50,
        }
    }
}

async fn acquire(
    State(shared): Api,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Answer {
    let app = shared.app(&headers)?;
    let device = shared.device(&app, &id)?;
    let bad = |m: String| Failure::new(StatusCode::BAD_REQUEST, "bad_request", m);
    if body.len() > MAX_JSON {
        return Err(bad("The request is too long.".into()));
    }
    let wish: Wish = match body.is_empty() {
        true => Wish::default(),
        false => serde_json::from_slice(&body).map_err(|e| bad(e.to_string()))?,
    };
    // The name the user gave comes first, so a program cannot pose as another.
    let detail: String = wish
        .source
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let source = match detail.is_empty() || detail == app.name {
        true => app.name.clone(),
        false => format!("{} ({detail})", app.name),
    };
    let lease = Lease {
        id: random(16).map_err(bad)?,
        priority: wish.priority.min(app.max_priority),
        app: app.id,
        source,
        duration: Duration::from_millis(wish.duration_ms),
    };
    let (lease_id, priority) = (lease.id.clone(), lease.priority);
    let duration = shared.controller.acquire(&id, lease).map_err(|left| {
        let seconds = left.as_secs() + 1;
        let message = format!("Another program controls this display for up to {seconds} s.");
        Failure::new(StatusCode::CONFLICT, "in_use", message)
    })?;
    let (width, height) = device.capabilities.visible_size(device.config.orientation);
    Ok(reply(json!({
        "lease": lease_id,
        "expires_in_ms": duration.as_millis() as u64,
        "priority": priority,
        "width": width,
        "height": height,
    })))
}

fn lease(headers: &HeaderMap) -> &str {
    text(headers, LEASE_HEADER).unwrap_or_default()
}

async fn heartbeat(State(shared): Api, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Answer {
    let app = shared.app(&headers)?;
    let left = shared.controller.renew_lease(&id, lease(&headers), &app.id);
    let left = left.ok_or_else(Failure::lease)?;
    Ok(reply(json!({"expires_in_ms": left.as_millis() as u64})))
}

async fn release(State(shared): Api, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Answer {
    let app = shared.app(&headers)?;
    match shared
        .controller
        .release_lease(&id, lease(&headers), &app.id)
    {
        true => Ok(StatusCode::NO_CONTENT.into_response()),
        false => Err(Failure::lease()),
    }
}

async fn image(
    State(shared): Api,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Answer {
    let app = shared.app(&headers)?;
    let device = shared.device(&app, &id)?;
    if !shared
        .controller
        .lease_is_valid(&id, lease(&headers), &app.id)
    {
        return Err(Failure::lease());
    }
    let frame = tokio::task::spawn_blocking(move || encode(&body, &device))
        .await
        .map_err(|_| Failure::picture("The picture cannot be decoded."))?
        .map_err(Failure::picture)?;
    show(&shared, &id, &headers, &app, Guest::Frame(frame))
}

/// Animations go through a file, because long ones are decoded while they play.
async fn show_media(
    State(shared): Api,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Answer {
    let app = shared.app(&headers)?;
    let device = shared.device(&app, &id)?;
    if !shared
        .controller
        .lease_is_valid(&id, lease(&headers), &app.id)
    {
        return Err(Failure::lease());
    }
    let name = random(16).map_err(Failure::picture)?;
    let (folder, path) = (
        shared.directory.join(&hash(&id)[..16]),
        shared.directory.join(&hash(&id)[..16]).join(name),
    );
    let stored = path.clone();
    tokio::task::spawn_blocking(move || {
        // Only the latest file of a display is kept; one that still plays can be
        // removed on Windows too, because it is open for shared deletion.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&stored, &body))
            .map_err(|e| format!("Cannot store the file: {e}"))?;
        check_media(&stored).inspect_err(|_| {
            let _ = std::fs::remove_file(&stored);
        })
    })
    .await
    .map_err(|_| Failure::picture("The file cannot be decoded."))?
    .map_err(Failure::picture)?;
    let media = Media {
        path: Some(path),
        render: RenderOptions {
            orientation: device.config.orientation,
            transform: omni_lcd::media::transform::Transform {
                scaling: omni_lcd::media::transform::Scaling::Fill,
                ..Default::default()
            },
            ..Default::default()
        },
        looping: true,
    };
    show(&shared, &id, &headers, &app, Guest::Media(media))
}

fn show(shared: &Shared, id: &str, headers: &HeaderMap, app: &App, guest: Guest) -> Answer {
    let shown = shared
        .controller
        .show_guest(id, lease(headers), &app.id, guest);
    match shown {
        true => Ok(StatusCode::NO_CONTENT.into_response()),
        false => Err(Failure::lease()),
    }
}

fn encode(bytes: &[u8], device: &DeviceView) -> Result<EncodedFrame, String> {
    media::encode_picture(bytes, device.config.orientation, device.capabilities)
        .map_err(|e| e.to_string())
}

// ---- Live pictures ----

async fn stream(
    State(shared): Api,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let origin = text(&headers, header::ORIGIN.as_str()).map(str::to_owned);
    upgrade
        .max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(async move |mut socket| {
            let end = match session(&mut socket, &shared, &id, origin.as_deref()).await {
                Ok(()) => return,
                Err(Failure(_, code, message)) => {
                    json!({"type": "ended", "error": code, "message": message})
                }
            };
            let _ = socket.send(Message::text(end.to_string())).await;
            let _ = socket.send(Message::Close(None)).await;
        })
}

/// The first message. Browsers cannot send a token in a header here.
#[derive(Deserialize)]
struct Hello {
    api: u32,
    token: String,
    lease: String,
}

async fn session(
    socket: &mut WebSocket,
    shared: &Shared,
    id: &str,
    origin: Option<&str>,
) -> Result<(), Failure> {
    let _permit = shared.streams.try_acquire().map_err(|_| Failure::busy())?;
    let first = timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(first)))) = first else {
        return Ok(());
    };
    let bad = |m: String| Failure::new(StatusCode::BAD_REQUEST, "bad_request", m);
    let hello: Hello = serde_json::from_str(&first).map_err(|e| bad(e.to_string()))?;
    if hello.api != VERSION {
        return Err(bad(format!(
            "This Omni LCD supports version {VERSION} only."
        )));
    }
    let app = shared.login(&hello.token, origin)?;
    let device = shared.device(&app, id)?;
    let controller = &shared.controller;
    let renewed = controller.renew_lease(id, &hello.lease, &app.id);
    renewed.ok_or_else(Failure::lease)?;
    let mut ready = describe(&device);
    ready["type"] = json!("ready");
    ready["max_frame_bytes"] = json!(MAX_FRAME);
    if socket.send(Message::text(ready.to_string())).await.is_err() {
        return Ok(());
    }
    let result = frames(socket, shared, id, &hello.lease, &app.id).await;
    controller.stream_lost(id, &hello.lease, &app.id);
    result
}

/// Works on one picture at a time. Those that arrive meanwhile replace each
/// other, so a fast sender loses pictures instead of building up a delay.
async fn frames(
    socket: &mut WebSocket,
    shared: &Shared,
    id: &str,
    lease: &str,
    app: &str,
) -> Result<(), Failure> {
    const MAX_BAD: u32 = 10;
    let controller = &shared.controller;
    let mut waiting: Option<Bytes> = None;
    let mut job: Option<tokio::task::JoinHandle<Result<EncodedFrame, String>>> = None;
    let mut bad = 0;
    let mut ticks = interval(Duration::from_millis(500));
    loop {
        if job.is_none()
            && let Some(bytes) = waiting.take()
        {
            let device = controller.device(id).ok_or_else(Failure::lease)?;
            job = Some(tokio::task::spawn_blocking(move || encode(&bytes, &device)));
        }
        tokio::select! {
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(bytes))) => waiting = Some(bytes),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Ok(()),
                Some(Ok(_)) => {}
            },
            done = async { job.as_mut().expect("checked").await }, if job.is_some() => {
                job = None;
                match done.unwrap_or_else(|_| Err("The picture cannot be decoded.".into())) {
                    Ok(frame) => {
                        bad = 0;
                        if !controller.show_guest(id, lease, app, Guest::Frame(frame)) {
                            return Err(Failure::lease());
                        }
                    }
                    Err(message) => {
                        bad += 1;
                        if bad >= MAX_BAD {
                            return Err(Failure::picture(message));
                        }
                        let text = json!({"type": "error", "error": "bad_picture", "message": message});
                        if socket.send(Message::text(text.to_string())).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
            _ = ticks.tick() => if !controller.lease_is_valid(id, lease, app) {
                return Err(Failure::lease());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_hashed_and_random() {
        assert_eq!(
            hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let token = random(32).unwrap();
        assert_eq!(token.len(), 64);
        assert_ne!(token, random(32).unwrap());
    }

    #[test]
    fn rates_allow_a_burst_and_then_a_steady_flow() {
        let start = Instant::now();
        let mut bucket = Bucket {
            tokens: BURST,
            at: start,
        };
        let burst = (0..100).filter(|_| bucket.take(start)).count();
        assert_eq!(burst, 40);
        let later = start + Duration::from_secs(1);
        assert_eq!((0..100).filter(|_| bucket.take(later)).count(), 20);
    }
}
