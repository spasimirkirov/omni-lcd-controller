//! One worker thread per display. Workers share nothing, so a slow or
//! disconnected display cannot affect another one.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::devices::{DisplayDriver, EncodedFrame};
use crate::media::transform::Rotation;
use crate::media::{self, MediaError, MediaReader, RenderOptions};
use crate::overlay::{Layer, Overlay};
use crate::sensors::{Sensor, Sensors};

/// The panels are reported to fall back to their own screen without new frames.
const REFRESH: Duration = Duration::from_secs(1);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(10);
/// When playback is this late, continue from the current frame instead of
/// chasing the clock (slow decoding, or the computer was asleep).
const MAX_LAG: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    /// `None` shows only the background colour and the overlays.
    pub path: Option<PathBuf>,
    pub render: RenderOptions,
    /// Repeat for ever; otherwise the last frame stays on screen.
    pub looping: bool,
}

/// Content that covers the user's media for a while.
#[derive(Debug)]
pub enum Guest {
    Frame(EncodedFrame),
    Media(Media),
}

#[derive(Debug)]
enum Command {
    Guest(Option<Guest>),
    Play(Media),
    Stop,
    Pause(bool),
    Speed(f64),
    MaxFps(u32),
    Brightness(Option<u8>),
    AutoReconnect(bool),
    /// The sensor values and the quality of the final frames.
    Overlay(Overlay, u8),
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub connected: bool,
    pub playing: bool,
    pub paused: bool,
    /// Frames handed to the display, including repeats of an unchanged picture.
    pub sent: u64,
    /// Media frames never sent: too late, over the FPS limit, or identical.
    pub skipped: u64,
    /// Frames the display did not reply to in time.
    pub unanswered: u64,
    pub cached_bytes: usize,
    pub fully_cached: bool,
    /// The frame currently on the display.
    pub frame: Option<EncodedFrame>,
    pub device_error: Option<String>,
    pub media_error: Option<String>,
}

/// Controls one display. Dropping it stops the worker.
pub struct Player {
    commands: Option<Sender<Command>>,
    status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Connects in the background and keeps retrying while the display is away.
    pub fn spawn(
        driver: Box<dyn DisplayDriver>,
        max_fps: u32,
        sensors: Arc<Sensors>,
    ) -> std::io::Result<Self> {
        let (sender, commands) = channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        let crashed = status.clone();
        let work = move || {
            // Built here because decoders cannot move between threads.
            let worker = Worker {
                driver,
                commands,
                shared,
                status: Status::default(),
                playback: None,
                guest: None,
                speed: 1.0,
                interval: interval(max_fps),
                retry_at: Some(Instant::now()),
                auto_reconnect: true,
                brightness: None,
                retry_delay: FIRST_RETRY,
                slot: Instant::now(),
                last_sent: None,
                sensors,
                layer: Layer::default(),
                quality: 85,
                coolant_read: None,
            };
            worker.run();
        };
        let thread = thread::Builder::new()
            .name("display".into())
            .spawn(move || {
                // The panic itself is in the log.
                if catch_unwind(AssertUnwindSafe(work)).is_err() {
                    *lock(&crashed) = Status {
                        device_error: Some(
                            "Omni LCD had an internal error. Restart it to continue.".into(),
                        ),
                        ..Status::default()
                    };
                }
            })?;
        Ok(Self {
            commands: Some(sender),
            status,
            thread: Some(thread),
        })
    }

    /// If the file cannot be opened, the current media keeps playing.
    pub fn play(&self, media: Media) {
        self.send(Command::Play(media));
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn set_paused(&self, paused: bool) {
        self.send(Command::Pause(paused));
    }

    /// 1.0 is the original speed.
    pub fn set_speed(&self, speed: f64) {
        self.send(Command::Speed(speed));
    }

    /// Upper limit; slower media is not sent more often.
    pub fn set_max_fps(&self, fps: u32) {
        self.send(Command::MaxFps(fps));
    }

    /// `None` leaves the display's own brightness alone.
    pub fn set_brightness(&self, percent: Option<u8>) {
        self.send(Command::Brightness(percent));
    }

    /// Drawn over whatever is playing. `quality` is used for the result.
    pub fn set_overlay(&self, overlay: Overlay, quality: u8) {
        self.send(Command::Overlay(overlay, quality));
    }

    /// Covers the media of the user, without overlays, until `None` follows.
    pub fn set_guest(&self, guest: Option<Guest>) {
        self.send(Command::Guest(guest));
    }

    pub fn set_auto_reconnect(&self, enabled: bool) {
        self.send(Command::AutoReconnect(enabled));
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            // Fails only if the worker is gone, which the status already shows.
            let _ = commands.send(command);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn lock(status: &Mutex<Status>) -> std::sync::MutexGuard<'_, Status> {
    status.lock().unwrap_or_else(PoisonError::into_inner)
}

fn interval(fps: u32) -> Duration {
    Duration::from_secs(1) / fps.clamp(1, 60)
}

/// Maps wall time to media time.
struct Clock {
    wall: Instant,
    media: Duration,
    speed: f64,
    paused: bool,
}

impl Clock {
    fn position(&self, now: Instant) -> Duration {
        if self.paused {
            return self.media;
        }
        self.media + now.saturating_duration_since(self.wall).mul_f64(self.speed)
    }

    fn when(&self, media: Duration) -> Option<Instant> {
        let ahead = media.saturating_sub(self.media).div_f64(self.speed);
        (!self.paused).then(|| self.wall + ahead)
    }

    fn set(&mut self, now: Instant, media: Duration) {
        self.wall = now;
        self.media = media;
    }

    fn change(&mut self, now: Instant, speed: f64, paused: bool) {
        self.set(now, self.position(now));
        self.speed = speed;
        self.paused = paused;
    }
}

struct Playback {
    orientation: Rotation,
    looping: bool,
    /// `None` for a single frame from outside.
    reader: Option<MediaReader>,
    /// Whether the overlays of the user belong on it.
    overlays: bool,
    clock: Clock,
    current: EncodedFrame,
    /// Media time at which the current frame ends, `None` if it stays for good.
    ends: Option<Duration>,
    current_sent: bool,
}

impl Playback {
    fn open(media: Media, driver: &dyn DisplayDriver, speed: f64) -> Result<Self, MediaError> {
        let mut reader =
            MediaReader::open(media.path.as_deref(), media.render, driver.capabilities())?;
        let first = reader.next_frame(|_| true)?.ok_or(MediaError::Empty)?;
        Ok(Self {
            orientation: media.render.orientation,
            looping: media.looping,
            reader: Some(reader),
            overlays: true,
            clock: Clock {
                wall: Instant::now(),
                media: Duration::ZERO,
                speed,
                paused: false,
            },
            current: first.image.ok_or(MediaError::Empty)?,
            ends: Some(first.delay),
            current_sent: false,
        })
    }

    fn single(frame: EncodedFrame) -> Self {
        Self {
            orientation: Rotation::default(),
            looping: false,
            reader: None,
            overlays: false,
            clock: Clock {
                wall: Instant::now(),
                media: Duration::ZERO,
                speed: 1.0,
                paused: false,
            },
            current: frame,
            ends: None,
            current_sent: false,
        }
    }

    /// Moves to the frame that belongs on screen now and returns how many
    /// frames were passed over without being sent.
    fn advance(&mut self) -> Result<u64, MediaError> {
        let mut skipped = 0;
        let started = Instant::now();
        let Some(reader) = &mut self.reader else {
            return Ok(0);
        };
        while let Some(ends) = self.ends {
            let now = Instant::now();
            let position = self.clock.position(now);
            if position < ends {
                break;
            }
            if position - ends > MAX_LAG.mul_f64(self.clock.speed) || started.elapsed() > MAX_LAG {
                self.clock.set(now, ends);
            }
            let position = self.clock.position(now);
            match reader.next_frame(|delay| ends + delay > position)? {
                Some(frame) => {
                    skipped += u64::from(!self.current_sent);
                    self.current_sent = false;
                    self.ends = Some(ends + frame.delay);
                    if let Some(image) = frame.image {
                        self.current = image;
                    }
                }
                None if self.looping && reader.position() > 1 => {
                    reader.rewind()?;
                }
                None => self.ends = None,
            }
        }
        Ok(skipped)
    }
}

fn compose(
    background: &EncodedFrame,
    layer: &Layer,
    quality: u8,
    max_bytes: usize,
) -> Result<EncodedFrame, MediaError> {
    let mut picture = image::load_from_memory(&background.jpeg)?.into_rgb8();
    layer.blend_onto(&mut picture);
    media::encode_within(&picture, quality, max_bytes)
}

struct Worker {
    driver: Box<dyn DisplayDriver>,
    commands: Receiver<Command>,
    shared: Arc<Mutex<Status>>,
    status: Status,
    playback: Option<Playback>,
    /// Shown instead of `playback`.
    guest: Option<Playback>,
    speed: f64,
    interval: Duration,
    /// `None` when automatic reconnection is off and the display failed.
    retry_at: Option<Instant>,
    auto_reconnect: bool,
    brightness: Option<u8>,
    retry_delay: Duration,
    /// Earliest time for the next frame under the FPS limit.
    slot: Instant,
    last_sent: Option<Sent>,
    sensors: Arc<Sensors>,
    layer: Layer,
    quality: u8,
    coolant_read: Option<Instant>,
}

struct Sent {
    at: Instant,
    background: EncodedFrame,
    layer: u64,
    /// What the display got: the background with the overlays.
    frame: EncodedFrame,
}

impl Worker {
    fn run(mut self) {
        loop {
            loop {
                match self.commands.try_recv() {
                    Ok(command) => self.handle(command),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if !self.status.connected && self.retry_at.is_some_and(|at| Instant::now() >= at) {
                match self.driver.connect() {
                    Ok(()) => {
                        self.status.connected = true;
                        self.last_sent = None;
                        self.apply_brightness();
                    }
                    Err(e) => self.device_failed(e.to_string()),
                }
            }
            let wake = if self.status.connected {
                let wake = self.play();
                self.read_coolant(wake)
            } else {
                self.retry_at
            };
            lock(&self.shared).clone_from(&self.status);
            match self.wait(wake) {
                Ok(Some(command)) => self.handle(command),
                Ok(None) => {}
                Err(()) => return,
            }
        }
    }

    fn handle(&mut self, command: Command) {
        let now = Instant::now();
        match command {
            Command::Play(media) => match Playback::open(media, self.driver.as_ref(), self.speed) {
                Ok(playback) => {
                    self.status.playing = true;
                    self.status.paused = false;
                    self.status.media_error = None;
                    self.playback = Some(playback);
                }
                Err(e) => self.status.media_error = Some(e.to_string()),
            },
            Command::Guest(None) => {
                if self.guest.take().is_some() && self.playback.is_none() {
                    self.last_sent = None;
                    self.status.frame = None;
                }
            }
            Command::Guest(Some(Guest::Frame(frame))) => {
                self.guest = Some(Playback::single(frame));
            }
            Command::Guest(Some(Guest::Media(media))) => {
                match Playback::open(media, self.driver.as_ref(), 1.0) {
                    Ok(playback) => {
                        self.guest = Some(Playback {
                            overlays: false,
                            ..playback
                        });
                    }
                    Err(e) => log::warn!("cannot show the media of an application: {e}"),
                }
            }
            Command::Stop => {
                self.playback = None;
                self.last_sent = None;
                self.status.playing = false;
                self.status.frame = None;
                self.status.paused = false;
            }
            Command::Pause(paused) => {
                if let Some(p) = &mut self.playback {
                    p.clock.change(now, self.speed, paused);
                    self.status.paused = paused;
                }
            }
            Command::Speed(speed) if speed.is_finite() => {
                self.speed = speed.clamp(0.1, 10.0);
                if let Some(p) = &mut self.playback {
                    p.clock.change(now, self.speed, p.clock.paused);
                }
            }
            Command::Speed(_) => {}
            Command::MaxFps(fps) => {
                self.interval = interval(fps);
                self.slot = now;
            }
            Command::Brightness(percent) => {
                if self.brightness != percent {
                    self.brightness = percent;
                    if self.status.connected {
                        self.apply_brightness();
                    }
                }
            }
            Command::Overlay(overlay, quality) => {
                self.layer.set(overlay);
                self.quality = quality;
            }
            Command::AutoReconnect(enabled) => {
                self.auto_reconnect = enabled;
                if enabled && !self.status.connected {
                    self.retry_at.get_or_insert(now);
                }
            }
        }
    }

    /// Sends a frame if one is due and returns when to look again.
    fn play(&mut self) -> Option<Instant> {
        let playback = match &mut self.guest {
            Some(guest) => guest,
            None => self.playback.as_mut()?,
        };
        match playback.advance() {
            Ok(skipped) => self.status.skipped += skipped,
            Err(e) => {
                self.status.media_error = Some(e.to_string());
                playback.ends = None;
            }
        }
        if let Some(reader) = &playback.reader {
            self.status.cached_bytes = reader.cached_bytes();
            self.status.fully_cached = reader.fully_cached();
        }

        let caps = self.driver.capabilities();
        let orientation = playback.orientation;
        let overlays = playback.overlays && !self.layer.is_empty();
        if overlays {
            self.layer.update(
                &self.sensors,
                caps.visible_size(orientation),
                caps.shape,
                orientation,
            );
        }
        let layer = if overlays { self.layer.version() } else { 0 };

        let now = Instant::now();
        let unchanged = self
            .last_sent
            .as_ref()
            .filter(|sent| sent.layer == layer && sent.background.jpeg == playback.current.jpeg);
        let mut refresh_at = unchanged.map_or(now, |sent| sent.at + REFRESH);
        if now >= refresh_at && now >= self.slot {
            // Counting from the previous slot keeps small delays from adding up.
            self.slot = (self.slot + self.interval).max(now);
            let background = playback.current.clone();
            let frame = match unchanged {
                Some(sent) => sent.frame.clone(),
                None if !overlays => background.clone(),
                None => match compose(&background, &self.layer, self.quality, caps.max_frame_bytes)
                {
                    Ok(frame) => frame,
                    Err(e) => {
                        self.status.media_error = Some(e.to_string());
                        background.clone()
                    }
                },
            };
            match self.driver.send_frame(&frame) {
                Ok(receipt) => {
                    playback.current_sent = true;
                    self.status.frame = Some(frame.clone());
                    self.last_sent = Some(Sent {
                        at: now,
                        background,
                        layer,
                        frame,
                    });
                    self.status.sent += 1;
                    self.status.unanswered += u64::from(receipt.acknowledged.is_none());
                    self.status.device_error = None;
                    self.retry_delay = FIRST_RETRY;
                }
                Err(e) => {
                    self.device_failed(e.to_string());
                    return self.retry_at;
                }
            }
            refresh_at = now + REFRESH;
        }
        let next = playback.ends.and_then(|ends| playback.clock.when(ends));
        Some(
            next.map_or(refresh_at, |next| next.min(refresh_at))
                .max(self.slot),
        )
    }

    /// Asks the display for the coolant temperature once a second while an
    /// overlay on any display shows it. Returns when to wake up.
    fn read_coolant(&mut self, wake: Option<Instant>) -> Option<Instant> {
        if !self.driver.capabilities().coolant || !self.status.connected {
            return wake;
        }
        let now = Instant::now();
        let due = self.coolant_read.is_none_or(|at| now >= at + REFRESH);
        if due && self.sensors.wants(Sensor::CoolantTemperature) {
            self.coolant_read = Some(now);
            if let Some(celsius) = self.driver.coolant_temperature() {
                self.sensors.publish(Sensor::CoolantTemperature, celsius);
            }
        }
        // An idle display still has to notice when the value is needed.
        let check = now + REFRESH;
        Some(wake.map_or(check, |wake| wake.min(check)))
    }

    fn apply_brightness(&mut self) {
        if let Some(percent) = self.brightness
            && let Err(e) = self.driver.set_brightness(percent)
        {
            self.device_failed(e.to_string());
        }
    }

    fn device_failed(&mut self, error: String) {
        // An unplugged display fails again on every retry; once is enough.
        if self.status.device_error.as_ref() != Some(&error) {
            log::warn!("display failed: {error}");
        }
        self.driver.disconnect();
        self.status.connected = false;
        self.status.device_error = Some(error);
        self.retry_at = self
            .auto_reconnect
            .then(|| Instant::now() + self.retry_delay);
        self.retry_delay = (self.retry_delay * 2).min(LAST_RETRY);
    }

    /// Waits for a command or for `until`; `Err` means the player was dropped.
    fn wait(&self, until: Option<Instant>) -> Result<Option<Command>, ()> {
        let Some(until) = until else {
            return self.commands.recv().map(Some).map_err(|_| ());
        };
        // Channel timeouts are only as precise as the 15.6 ms system timer, while
        // `sleep` uses a high-resolution one. Finish the wait with the latter.
        const COARSE: Duration = Duration::from_millis(20);
        let left = until.saturating_duration_since(Instant::now());
        if left > COARSE {
            match self.commands.recv_timeout(left - COARSE) {
                Ok(command) => return Ok(Some(command)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(()),
            }
        }
        thread::sleep(until.saturating_duration_since(Instant::now()));
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{DisplayCapabilities, DriverError, FrameReceipt};
    use crate::media::tests::{CAPS, TempFile, gif};
    use crate::overlay::{Layout, Section};

    #[derive(Default)]
    struct Log {
        frames: Vec<(Instant, EncodedFrame)>,
        connects: u32,
        /// The next send fails.
        unplug: bool,
    }

    struct Fake {
        log: Arc<Mutex<Log>>,
        delay: Duration,
    }

    impl DisplayDriver for Fake {
        fn capabilities(&self) -> DisplayCapabilities {
            CAPS
        }
        fn connect(&mut self) -> Result<(), DriverError> {
            self.log.lock().unwrap().connects += 1;
            Ok(())
        }
        fn disconnect(&mut self) {}
        fn send_frame(&mut self, frame: &EncodedFrame) -> Result<FrameReceipt, DriverError> {
            thread::sleep(self.delay);
            let mut log = self.log.lock().unwrap();
            if std::mem::take(&mut log.unplug) {
                return Err(DriverError::NotConnected);
            }
            log.frames.push((Instant::now(), frame.clone()));
            Ok(FrameReceipt {
                transfer: self.delay,
                acknowledged: Some(Duration::ZERO),
            })
        }
    }

    fn start(delay_ms: u64, max_fps: u32) -> (Player, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        let fake = Fake {
            log: log.clone(),
            delay: Duration::from_millis(delay_ms),
        };
        let sensors = Arc::new(Sensors::start().unwrap());
        (
            Player::spawn(Box::new(fake), max_fps, sensors).unwrap(),
            log,
        )
    }

    fn media(file: &TempFile, looping: bool) -> Media {
        Media {
            path: Some(file.0.clone()),
            render: RenderOptions::default(),
            looping,
        }
    }

    fn sleep(ms: u64) {
        thread::sleep(Duration::from_millis(ms));
    }

    fn count(log: &Mutex<Log>) -> usize {
        log.lock().unwrap().frames.len()
    }

    #[test]
    fn slow_media_is_not_sent_faster_and_loops() {
        let file = TempFile::new("loop.gif", &gif(&[(0, 10), (1, 20)]));
        let (player, log) = start(0, 60);
        player.play(media(&file, true));
        sleep(1000);
        // 300 ms per pass with two frames: 6-7 frames in a second.
        let sent = count(&log);
        assert!((5..=8).contains(&sent), "{sent}");
        assert!(player.status().fully_cached);
    }

    #[test]
    fn without_looping_the_last_frame_is_refreshed() {
        let file = TempFile::new("once.gif", &gif(&[(0, 5), (1, 5)]));
        let (player, log) = start(0, 60);
        player.play(media(&file, false));
        sleep(1400);
        let log = log.lock().unwrap();
        assert_eq!(log.frames.len(), 3, "two frames and one refresh");
        assert_eq!(log.frames[1].1.jpeg, log.frames[2].1.jpeg);
        drop(log);
        drop(player);
    }

    #[test]
    fn fps_limit_and_slow_display_skip_frames() {
        // 50 FPS source, first limited to 10 FPS, then by a 100 ms transfer.
        let frames: Vec<_> = (0..50).map(|i| (i % 3, 2)).collect();
        let file = TempFile::new("fast.gif", &gif(&frames));
        for (delay, fps) in [(0, 10), (100, 60)] {
            let (player, log) = start(delay, fps);
            player.play(media(&file, true));
            sleep(1000);
            let (sent, skipped) = (count(&log), player.status().skipped);
            assert!((6..=11).contains(&sent), "{sent}");
            assert!(skipped >= 25, "{skipped}");
        }
    }

    #[test]
    fn pause_and_speed() {
        let frames: Vec<_> = (0..30).map(|i| (i % 3, 10)).collect();
        let file = TempFile::new("pause.gif", &gif(&frames));
        let (player, log) = start(0, 60);
        player.play(media(&file, true));
        sleep(150);
        player.set_paused(true);
        sleep(50);
        let before = count(&log);
        sleep(500);
        assert_eq!(count(&log), before);
        assert!(player.status().paused);
        player.set_paused(false);
        player.set_speed(4.0);
        sleep(500);
        // 40 FPS instead of 10.
        let sent = count(&log) - before;
        assert!((12..=22).contains(&sent), "{sent}");
    }

    #[test]
    fn reconnects_after_a_failure_without_affecting_others() {
        let file = TempFile::new("unplug.gif", &gif(&[(0, 5), (1, 5)]));
        let (first, first_log) = start(0, 60);
        let (second, second_log) = start(0, 60);
        first.play(media(&file, true));
        second.play(media(&file, true));
        sleep(200);
        first_log.lock().unwrap().unplug = true;
        sleep(200);
        assert!(!first.status().connected);
        assert!(first.status().device_error.is_some());
        let (stopped, running) = (count(&first_log), count(&second_log));
        sleep(1200);
        assert!(first.status().connected);
        assert!(first.status().device_error.is_none());
        assert_eq!(first_log.lock().unwrap().connects, 2);
        assert!(count(&first_log) > stopped);
        assert!(count(&second_log) >= running + 15);
    }

    #[test]
    fn sensor_values_update_a_still_picture_without_media() {
        let log = Arc::new(Mutex::new(Log::default()));
        let fake = Fake {
            log: log.clone(),
            delay: Duration::ZERO,
        };
        let sensors = Arc::new(Sensors::start().unwrap());
        let player = Player::spawn(Box::new(fake), 60, sensors.clone()).unwrap();
        let overlay = Overlay {
            layout: Layout::Whole,
            sections: vec![Section {
                sensor: Some(Sensor::CoolantTemperature),
                ..Default::default()
            }],
            ..Default::default()
        };
        player.set_overlay(overlay, 85);
        player.play(Media {
            path: None,
            render: RenderOptions::default(),
            looping: true,
        });
        sleep(300);
        assert_eq!(count(&log), 1);
        sensors.publish(Sensor::CoolantTemperature, 31.0);
        sleep(1100);
        let log = log.lock().unwrap();
        assert_eq!(log.frames.len(), 2);
        assert_ne!(log.frames[0].1.jpeg, log.frames[1].1.jpeg);
    }

    #[test]
    fn a_bad_file_keeps_the_current_media() {
        let file = TempFile::new("good.gif", &gif(&[(0, 5), (1, 5)]));
        let (player, log) = start(0, 60);
        player.play(media(&file, true));
        player.play(Media {
            path: Some("missing.gif".into()),
            ..media(&file, true)
        });
        sleep(300);
        let status = player.status();
        assert!(status.playing);
        assert!(status.media_error.is_some());
        assert!(count(&log) > 2);
        player.stop();
        sleep(50);
        let stopped = count(&log);
        sleep(200);
        assert_eq!(count(&log), stopped);
        assert!(!player.status().playing);
    }

    #[test]
    fn a_crash_is_reported() {
        struct Broken;
        impl DisplayDriver for Broken {
            fn capabilities(&self) -> DisplayCapabilities {
                CAPS
            }
            fn connect(&mut self) -> Result<(), DriverError> {
                panic!("test")
            }
            fn disconnect(&mut self) {}
            fn send_frame(&mut self, _: &EncodedFrame) -> Result<FrameReceipt, DriverError> {
                unreachable!()
            }
        }
        let sensors = Arc::new(Sensors::start().unwrap());
        let player = Player::spawn(Box::new(Broken), 30, sensors).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while player.status().device_error.is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let status = player.status();
        assert!(!status.connected);
        assert!(status.device_error.unwrap().contains("internal error"));
    }
}
