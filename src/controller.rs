//! Owns the displays and their profiles. Works without any window.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::config::{Config, DeviceConfig, Profile, Settings};
use crate::devices::discovery::{DiscoveredDevice, discover};
use crate::devices::thermaltake::{Kind, ThermaltakeLcd};
use crate::devices::{DisplayCapabilities, hotplug};
use crate::player::{Player, Status};
use crate::sensors::Sensors;
use crate::system;

const VENDOR_CHECK: Duration = Duration::from_secs(5);
/// Lets all interfaces of a newly plugged display appear first.
const SETTLE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct DeviceView {
    pub id: String,
    pub name: &'static str,
    pub kind: Kind,
    pub capabilities: DisplayCapabilities,
    pub status: Status,
    /// The saved configuration.
    pub config: DeviceConfig,
}

struct Device {
    info: DiscoveredDevice,
    name: &'static str,
    kind: Kind,
    capabilities: DisplayCapabilities,
    /// `None` while TT RGB PLUS is running.
    player: Option<Player>,
}

struct State {
    sensors: Arc<Sensors>,
    config: Config,
    path: PathBuf,
    devices: Vec<Device>,
    vendor_running: bool,
    /// Latest problem worth showing; the user can dismiss it.
    notice: Option<String>,
}

pub struct Controller {
    sensors: Arc<Sensors>,
    state: Arc<Mutex<State>>,
    rescan: Option<Sender<()>>,
    watcher: Option<hotplug::Watcher>,
    thread: Option<JoinHandle<()>>,
}

impl Controller {
    pub fn start(path: PathBuf) -> std::io::Result<Self> {
        let (config, notice) = Config::load(&path);
        if let Some(notice) = &notice {
            log::warn!("{notice}");
        }
        let sensors = Arc::new(Sensors::start()?);
        let state = Arc::new(Mutex::new(State {
            sensors: sensors.clone(),
            config,
            path,
            devices: Vec::new(),
            vendor_running: false,
            notice,
        }));
        let (rescan, requests) = channel();
        let watcher = hotplug::Watcher::new(rescan.clone());
        if watcher.is_none() {
            log::warn!("no USB notifications; use Rescan after plugging in a display");
        }
        let shared = state.clone();
        let thread = thread::Builder::new()
            .name("devices".into())
            .spawn(move || watch(&shared, &requests))?;
        Ok(Self {
            sensors,
            state,
            rescan: Some(rescan),
            watcher,
            thread: Some(thread),
        })
    }

    pub fn devices(&self) -> Vec<DeviceView> {
        let state = lock(&self.state);
        state.devices.iter().map(|d| state.view(d)).collect()
    }

    pub fn device(&self, id: &str) -> Option<DeviceView> {
        let state = lock(&self.state);
        let device = state.devices.iter().find(|d| d.info.id == id)?;
        Some(state.view(device))
    }

    pub fn sensors(&self) -> Arc<Sensors> {
        self.sensors.clone()
    }

    pub fn vendor_running(&self) -> bool {
        lock(&self.state).vendor_running
    }

    pub fn notice(&self) -> Option<String> {
        lock(&self.state).notice.clone()
    }

    pub fn set_notice(&self, notice: Option<String>) {
        lock(&self.state).notice = notice;
    }

    pub fn settings(&self) -> Settings {
        lock(&self.state).config.settings.clone()
    }

    pub fn set_settings(&self, settings: Settings) {
        let mut state = lock(&self.state);
        for player in state.devices.iter().filter_map(|d| d.player.as_ref()) {
            player.set_auto_reconnect(settings.auto_reconnect);
        }
        state.config.settings = settings;
        state.save();
    }

    /// Saves the configuration and shows it.
    pub fn apply(&self, id: &str, config: DeviceConfig) {
        let mut state = lock(&self.state);
        state.config.devices.insert(id.to_owned(), config);
        state.save();
        state.show(id);
    }

    /// Shows the saved profile again.
    pub fn restore(&self, id: &str) {
        lock(&self.state).show(id);
    }

    pub fn restore_all(&self) {
        let state = lock(&self.state);
        for device in &state.devices {
            state.show(&device.info.id);
        }
    }

    pub fn stop(&self, id: &str) {
        lock(&self.state).with_player(id, Player::stop);
    }

    pub fn set_paused(&self, id: &str, paused: bool) {
        lock(&self.state).with_player(id, |p| p.set_paused(paused));
    }

    pub fn set_all_paused(&self, paused: bool) {
        let state = lock(&self.state);
        for player in state.devices.iter().filter_map(|d| d.player.as_ref()) {
            player.set_paused(paused);
        }
    }

    pub fn rescan(&self) {
        if let Some(rescan) = &self.rescan {
            let _ = rescan.send(());
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // The watcher holds the other sender; the thread ends without senders.
        self.watcher = None;
        self.rescan = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    fn view(&self, device: &Device) -> DeviceView {
        let player = device.player.as_ref();
        DeviceView {
            id: device.info.id.clone(),
            name: device.name,
            kind: device.kind,
            capabilities: device.capabilities,
            status: player.map(Player::status).unwrap_or_default(),
            config: self.device_config(&device.info.id),
        }
    }

    fn device_config(&self, id: &str) -> DeviceConfig {
        let saved = self.config.devices.get(id).cloned();
        saved.unwrap_or_else(|| DeviceConfig {
            profile: Profile {
                max_fps: self.config.settings.default_fps,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    fn save(&mut self) {
        if let Err(e) = self.config.save(&self.path) {
            log::error!("cannot save settings: {e}");
            self.notice = Some(format!("Cannot save settings: {e}"));
        }
    }

    fn with_player(&self, id: &str, action: impl FnOnce(&Player)) {
        let device = self.devices.iter().find(|d| d.info.id == id);
        if let Some(player) = device.and_then(|d| d.player.as_ref()) {
            action(player);
        }
    }

    fn show(&self, id: &str) {
        self.with_player(id, |player| self.configure(player, &self.device_config(id)));
    }

    fn configure(&self, player: &Player, config: &DeviceConfig) {
        let profile = &config.profile;
        player.set_auto_reconnect(self.config.settings.auto_reconnect);
        player.set_max_fps(profile.max_fps);
        player.set_speed(profile.speed);
        player.set_brightness(profile.brightness);
        player.set_overlays(profile.overlays.clone(), profile.quality);
        match profile.media(config.orientation, self.config.settings.cache_mb) {
            Some(media) => player.play(media),
            None => player.stop(),
        }
    }

    /// Two programs writing to one LCD would mix their packets, so TTPal lets go
    /// of the displays while TT RGB PLUS runs.
    fn set_vendor_running(&mut self, running: bool) {
        if running != self.vendor_running {
            log::info!("TT RGB PLUS running: {running}");
        }
        self.vendor_running = running;
        for i in 0..self.devices.len() {
            if running {
                self.devices[i].player = None;
            } else if self.devices[i].player.is_none() {
                self.start_player(i);
            }
        }
    }

    fn start_player(&mut self, index: usize) {
        let info = &self.devices[index].info;
        let config = self.device_config(&info.id);
        let player = ThermaltakeLcd::new(info)
            .map_err(|e| e.to_string())
            .and_then(|lcd| {
                Player::spawn(Box::new(lcd), config.profile.max_fps, self.sensors.clone())
                    .map_err(|e| e.to_string())
            });
        match player {
            Ok(player) => {
                self.configure(&player, &config);
                self.devices[index].player = Some(player);
            }
            Err(e) => {
                log::error!("{}: {e}", info.id);
                self.notice = Some(format!("{}: {e}", self.devices[index].name));
            }
        }
    }

    /// Adds new displays and refreshes those that came back on another port.
    /// Missing ones stay listed as disconnected.
    fn merge(&mut self, found: Vec<DiscoveredDevice>) {
        for info in found {
            let Some(profile) = info.profile else {
                continue;
            };
            let known = self.devices.iter().position(|d| d.info.id == info.id);
            let index = known.unwrap_or(self.devices.len());
            if let Some(device) = self.devices.get_mut(index) {
                let connected = |p: &Player| p.status().connected;
                if device.player.as_ref().is_some_and(connected) {
                    continue;
                }
                device.info = info;
                device.player = None;
            } else {
                log::info!("found {} ({})", profile.name, info.id);
                self.devices.push(Device {
                    info,
                    name: profile.name,
                    kind: profile.kind,
                    capabilities: profile.capabilities,
                    player: None,
                });
            }
            if !self.vendor_running {
                self.start_player(index);
            }
        }
    }
}

fn watch(state: &Mutex<State>, requests: &Receiver<()>) {
    let mut scan = true;
    loop {
        // Checked first, so nothing is sent to a display that is in use.
        let running = system::vendor_software_running();
        lock(state).set_vendor_running(running);
        if scan {
            match discover() {
                Ok(found) => lock(state).merge(found),
                Err(e) => {
                    log::error!("device discovery failed: {e}");
                    lock(state).notice = Some(format!("Device discovery failed: {e}"));
                }
            }
        }
        scan = match requests.recv_timeout(VENDOR_CHECK) {
            Ok(()) => {
                thread::sleep(SETTLE);
                while requests.try_recv().is_ok() {}
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}
