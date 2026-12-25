//! Plays the profile of a display that is not connected, in the window only. It uses
//! the same worker, so the preview shows exactly what would be sent.

use std::sync::Arc;
use std::time::Duration;

use omni_lcd::config::DeviceConfig;
use omni_lcd::devices::{
    DisplayCapabilities, DisplayDriver, DriverError, EncodedFrame, FrameReceipt,
};
use omni_lcd::media::transform::Rotation;
use omni_lcd::player::{Player, Status};
use omni_lcd::sensors::Sensors;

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
    config: DeviceConfig,
    player: Player,
}

impl Preview {
    pub fn start(
        capabilities: DisplayCapabilities,
        config: &DeviceConfig,
        cache_mb: u32,
        sensors: Arc<Sensors>,
    ) -> std::io::Result<Self> {
        let preview = Self {
            config: config.clone(),
            player: Player::spawn(
                Box::new(Screen(capabilities)),
                config.profile.max_fps,
                sensors,
            )?,
        };
        preview.show(cache_mb);
        Ok(preview)
    }

    pub fn orientation(&self) -> Rotation {
        self.config.orientation
    }

    pub fn update(&mut self, config: &DeviceConfig, cache_mb: u32) {
        if self.config != *config {
            let media = |c: &DeviceConfig| c.profile.media(c.orientation, cache_mb);
            let same_media = media(&self.config) == media(config);
            self.config = config.clone();
            if same_media {
                self.player.set_max_fps(config.profile.max_fps);
                self.player.set_speed(config.profile.speed);
                self.player
                    .set_overlay(config.profile.overlay.clone(), config.profile.quality);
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
        self.player
            .set_overlay(profile.overlay.clone(), profile.quality);
        match profile.media(*orientation, cache_mb) {
            Some(media) => self.player.play(media),
            None => self.player.stop(),
        }
    }
}
