//! Plays unsaved changes on screen instead of on the display, through the same
//! worker, so the preview shows exactly what would be sent.

use std::time::Duration;

use ttpal::config::DeviceConfig;
use ttpal::devices::{DisplayCapabilities, DisplayDriver, DriverError, EncodedFrame, FrameReceipt};
use ttpal::player::{Player, Status};

struct Screen(DisplayCapabilities);

impl DisplayDriver for Screen {
    fn capabilities(&self) -> DisplayCapabilities {
        self.0
    }
    fn connect(&mut self) -> Result<(), DriverError> {
        Ok(())
    }
    fn disconnect(&mut self) {}
    fn send_frame(&mut self, _: &EncodedFrame) -> Result<FrameReceipt, DriverError> {
        Ok(FrameReceipt {
            transfer: Duration::ZERO,
            acknowledged: Some(Duration::ZERO),
        })
    }
}

pub struct Preview {
    device: String,
    config: DeviceConfig,
    player: Player,
}

impl Preview {
    pub fn start(
        device: &str,
        capabilities: DisplayCapabilities,
        config: &DeviceConfig,
        cache_mb: u32,
    ) -> std::io::Result<Self> {
        let preview = Self {
            device: device.to_owned(),
            config: config.clone(),
            player: Player::spawn(Box::new(Screen(capabilities)), config.profile.max_fps)?,
        };
        preview.show(cache_mb);
        Ok(preview)
    }

    pub fn is_for(&self, device: &str) -> bool {
        self.device == device
    }

    pub fn update(&mut self, config: &DeviceConfig, cache_mb: u32) {
        if self.config != *config {
            let media = |c: &DeviceConfig| c.profile.media(c.orientation, cache_mb);
            let same_media = media(&self.config) == media(config);
            self.config = config.clone();
            if same_media {
                self.player.set_max_fps(config.profile.max_fps);
                self.player.set_speed(config.profile.speed);
            } else {
                self.show(cache_mb);
            }
        }
    }

    pub fn status(&self) -> Status {
        self.player.status()
    }

    fn show(&self, cache_mb: u32) {
        let DeviceConfig {
            orientation,
            profile,
        } = &self.config;
        self.player.set_max_fps(profile.max_fps);
        self.player.set_speed(profile.speed);
        match profile.media(*orientation, cache_mb) {
            Some(media) => self.player.play(media),
            None => self.player.stop(),
        }
    }
}
