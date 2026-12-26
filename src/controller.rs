//! Owns the displays and their profiles. Works without any window.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::{Api, Config, DeviceConfig, Profile, Settings};
use crate::devices::discovery::{DiscoveredDevice, discover};
use crate::devices::thermaltake::{Kind, ThermaltakeLcd};
use crate::devices::{DisplayCapabilities, hotplug};
use crate::leases::{Lease, Leases};
use crate::player::{Guest, Player, Status};
use crate::scenes::{Scene, Switcher};
use crate::sensors::Sensors;
use crate::system;

/// How often the running programs are checked.
const PROGRAM_CHECK: Duration = Duration::from_secs(5);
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
    /// Name of the application that controls the display at the moment.
    pub guest: Option<String>,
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
    leases: Leases,
    vendor_running: bool,
    /// Whether `config` differs from the file.
    unsaved: bool,
    switcher: Switcher,
    /// Told when the list of scenes or the active one changes.
    scenes_changed: Option<Sender<()>>,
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
        let (mut config, notice) = Config::load(&path);
        config.repair_scenes();
        if let Some(notice) = &notice {
            log::warn!("{notice}");
        }
        let sensors = Arc::new(Sensors::start()?);
        let state = Arc::new(Mutex::new(State {
            sensors: sensors.clone(),
            config,
            path,
            devices: Vec::new(),
            leases: Leases::default(),
            vendor_running: false,
            unsaved: false,
            switcher: Switcher::default(),
            scenes_changed: None,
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

    /// Shows a configuration. `save_changes` must follow, but not after every step
    /// of a slider.
    pub fn apply(&self, id: &str, config: DeviceConfig) {
        let mut state = lock(&self.state);
        state.end_guest(id);
        let old = state.device_config(id);
        state.config.devices.insert(id.to_owned(), config);
        state.unsaved = true;
        state.show_change(id, &old);
    }

    /// All scenes, the active one, and the one that returns when a program ends.
    pub fn scenes(&self) -> (Vec<Scene>, u32, Option<u32>) {
        let state = lock(&self.state);
        let config = &state.config;
        (config.scenes.clone(), config.active_scene, config.return_to)
    }

    pub fn active_scene(&self) -> u32 {
        lock(&self.state).config.active_scene
    }

    /// The user's choice, which also holds while a program of another scene runs.
    pub fn select_scene(&self, id: u32) {
        let mut state = lock(&self.state);
        state.config.return_to = None;
        state.end_guests(|_| true);
        state.switch_scene(id);
    }

    /// Adds a copy of what the displays show and makes it the active scene.
    pub fn add_scene(&self, name: &str) -> Result<(), String> {
        self.change_scenes(|config| {
            config.add_scene(name)?;
            config.return_to = None;
            Ok(())
        })
    }

    pub fn change_scene(&self, id: u32, name: &str, programs: &[String]) -> Result<(), String> {
        self.change_scenes(|config| config.change_scene(id, name, programs))
    }

    pub fn delete_scene(&self, id: u32) -> Result<(), String> {
        self.change_scenes(|config| config.delete_scene(id))
    }

    fn change_scenes(
        &self,
        change: impl FnOnce(&mut Config) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = lock(&self.state);
        change(&mut state.config)?;
        state.save();
        state.tell_scenes_changed();
        Ok(())
    }

    /// Sends a message whenever the list of scenes or the active one changes.
    pub fn on_scenes_changed(&self, listener: Sender<()>) {
        lock(&self.state).scenes_changed = Some(listener);
    }

    pub fn save_changes(&self) {
        let mut state = lock(&self.state);
        if state.unsaved {
            state.save();
        }
    }

    /// Shows the saved profile again.
    pub fn restore(&self, id: &str) {
        let mut state = lock(&self.state);
        state.end_guest(id);
        state.show(id);
    }

    pub fn restore_all(&self) {
        let mut state = lock(&self.state);
        state.end_guests(|_| true);
        for device in &state.devices {
            state.show(&device.info.id);
        }
    }

    pub fn stop(&self, id: &str) {
        let mut state = lock(&self.state);
        state.end_guest(id);
        state.with_player(id, Player::stop);
    }

    pub fn set_paused(&self, id: &str, paused: bool) {
        let mut state = lock(&self.state);
        state.end_guest(id);
        state.with_player(id, |p| p.set_paused(paused));
    }

    pub fn set_all_paused(&self, paused: bool) {
        let mut state = lock(&self.state);
        state.end_guests(|_| true);
        for player in state.devices.iter().filter_map(|d| d.player.as_ref()) {
            player.set_paused(paused);
        }
    }

    pub fn api(&self) -> Api {
        lock(&self.state).config.api.clone()
    }

    /// Changes and saves the access of other programs. Leases of programs that
    /// lost their access end.
    pub fn update_api(&self, change: impl FnOnce(&mut Api)) {
        let mut state = lock(&self.state);
        change(&mut state.config.api);
        state.save();
        let api = state.config.api.clone();
        state.end_guests(|l| !api.enabled || !api.apps.iter().any(|a| a.id == l.app));
    }

    /// Hands a display to an application. On refusal, returns the time until the
    /// current lease runs out.
    pub fn acquire(&self, device: &str, lease: Lease) -> Result<Duration, Duration> {
        let mut state = lock(&self.state);
        let duration = state.leases.acquire(device, lease, Instant::now())?;
        // Nothing of an earlier lease stays; the user's profile shows until the
        // new owner sends something.
        state.with_player(device, |p| p.set_guest(None));
        Ok(duration)
    }

    /// Shows content of the lease owner and renews the lease; `false` if it is over.
    pub fn show_guest(&self, device: &str, lease: &str, app: &str, guest: Guest) -> bool {
        let mut state = lock(&self.state);
        let now = Instant::now();
        let valid = state.leases.renew(device, lease, app, now).is_some();
        if valid {
            state.with_player(device, |p| p.set_guest(Some(guest)));
        }
        valid
    }

    pub fn renew_lease(&self, device: &str, lease: &str, app: &str) -> Option<Duration> {
        let now = Instant::now();
        lock(&self.state).leases.renew(device, lease, app, now)
    }

    pub fn lease_is_valid(&self, device: &str, lease: &str, app: &str) -> bool {
        let now = Instant::now();
        lock(&self.state).leases.is_valid(device, lease, app, now)
    }

    pub fn stream_lost(&self, device: &str, lease: &str, app: &str) {
        let now = Instant::now();
        lock(&self.state)
            .leases
            .stream_lost(device, lease, app, now);
    }

    /// Returns `false` if the lease was already over.
    pub fn release_lease(&self, device: &str, lease: &str, app: &str) -> bool {
        let mut state = lock(&self.state);
        let valid = state.leases.is_valid(device, lease, app, Instant::now());
        if valid {
            state.end_guest(device);
        }
        valid
    }

    /// Must be called regularly while applications have access.
    pub fn end_expired_leases(&self) {
        lock(&self.state).end_guests(|_| false);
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
            guest: self
                .leases
                .holder(&device.info.id)
                .map(|l| l.source.clone()),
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
        self.unsaved = false;
        self.config.store_scene();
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

    /// The user's own actions always end the control of an application.
    fn end_guest(&mut self, id: &str) {
        if self.leases.end(id) {
            self.with_player(id, |p| p.set_guest(None));
        }
    }

    /// Ends matching leases and those that ran out.
    fn end_guests(&mut self, matches: impl Fn(&Lease) -> bool) {
        for id in self.leases.end_where(Instant::now(), matches) {
            self.with_player(&id, |p| p.set_guest(None));
        }
    }

    fn show(&self, id: &str) {
        self.with_player(id, |player| self.configure(player, &self.device_config(id)));
    }

    /// Shows the new configuration of a display.
    fn show_change(&self, id: &str, old: &DeviceConfig) {
        let config = self.device_config(id);
        let cache = self.config.settings.cache_mb;
        let media = |c: &DeviceConfig| c.profile.media(c.orientation, cache);
        let same = media(old) == media(&config);
        self.with_player(id, |player| {
            if same && player.status().playing {
                // The animation goes on where it is.
                self.adjust(player, &config);
            } else {
                self.configure(player, &config);
            }
        });
    }

    fn switch_scene(&mut self, id: u32) {
        let ids: Vec<_> = self.devices.iter().map(|d| d.info.id.clone()).collect();
        let old: Vec<_> = ids.iter().map(|id| self.device_config(id)).collect();
        if self.config.load_scene(id) {
            for (id, old) in ids.iter().zip(&old) {
                self.show_change(id, old);
            }
            self.save();
        }
        // Also after a refusal, so the menu shows the right one again.
        self.tell_scenes_changed();
    }

    fn tell_scenes_changed(&self) {
        if let Some(listener) = &self.scenes_changed {
            let _ = listener.send(());
        }
    }

    /// Shows the scene of a program that was started, and the old one after it.
    fn follow_programs(&mut self, programs: &[String]) {
        if let Some(id) = self.switcher.step(&mut self.config, programs) {
            log::info!("a program started or ended; now showing profile {id}");
            self.switch_scene(id);
        }
    }

    fn configure(&self, player: &Player, config: &DeviceConfig) {
        self.adjust(player, config);
        match config
            .profile
            .media(config.orientation, self.config.settings.cache_mb)
        {
            Some(media) => player.play(media),
            None => player.stop(),
        }
    }

    /// Changes everything but the media.
    fn adjust(&self, player: &Player, config: &DeviceConfig) {
        let profile = &config.profile;
        player.set_auto_reconnect(self.config.settings.auto_reconnect);
        player.set_max_fps(profile.max_fps);
        player.set_speed(profile.speed);
        player.set_brightness(profile.brightness);
        player.set_overlay(profile.overlay.clone(), profile.quality);
    }

    /// Two programs writing to one LCD would mix their packets, so Omni LCD lets go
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
        if let Some(programs) = system::running_programs() {
            let mut state = lock(state);
            state.set_vendor_running(system::is_vendor_software(&programs));
            state.follow_programs(&programs);
        }
        if scan {
            match discover() {
                Ok(found) => lock(state).merge(found),
                Err(e) => {
                    log::error!("device discovery failed: {e}");
                    lock(state).notice = Some(format!("Device discovery failed: {e}"));
                }
            }
        }
        scan = match requests.recv_timeout(PROGRAM_CHECK) {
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
