//! Saved setups of all displays, which the window calls profiles, and the switch
//! between them when a game or another program runs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{Config, Profile};

pub const MAX_SCENES: usize = 32;
const MAX_NAME: usize = 40;
const MAX_PROGRAMS: usize = 32;

/// What every display shows. The content of the active scene is in
/// `Config::devices`; its copy here is refreshed when the settings are saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: u32,
    pub name: String,
    /// The scene is shown while one of these runs, such as `game.exe`.
    #[serde(default)]
    pub programs: Vec<String>,
    /// By device ID. Displays without an entry keep what they show.
    #[serde(default)]
    pub devices: BTreeMap<String, Profile>,
}

impl Config {
    /// There is always one active scene, so changes never get lost by switching.
    pub(crate) fn repair_scenes(&mut self) {
        if self.scenes.is_empty() {
            self.scenes.push(Scene {
                id: 1,
                name: "Default".into(),
                programs: Vec::new(),
                devices: BTreeMap::new(),
            });
        }
        if self.scene(self.active_scene).is_none() {
            self.active_scene = self.scenes[0].id;
        }
        if self.return_to.is_some_and(|id| self.scene(id).is_none()) {
            self.return_to = None;
        }
        self.store_scene();
    }

    pub fn scene(&self, id: u32) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    /// Copies what the displays show to the active scene.
    pub(crate) fn store_scene(&mut self) {
        let active = self.active_scene;
        if let Some(scene) = self.scenes.iter_mut().find(|s| s.id == active) {
            let shown = self.devices.iter();
            scene.devices = shown
                .map(|(id, d)| (id.clone(), d.profile.clone()))
                .collect();
        }
    }

    /// Makes a scene the active one; `false` if there is no such scene.
    pub(crate) fn load_scene(&mut self, id: u32) -> bool {
        self.store_scene();
        let Some(devices) = self.scene(id).map(|s| s.devices.clone()) else {
            return false;
        };
        self.active_scene = id;
        for (id, profile) in devices {
            self.devices.entry(id).or_default().profile = profile;
        }
        true
    }

    /// Adds a copy of what the displays show and returns its ID.
    pub(crate) fn add_scene(&mut self, name: &str) -> Result<u32, String> {
        if self.scenes.len() >= MAX_SCENES {
            return Err("There are too many profiles. Delete one first.".into());
        }
        let name = self.scene_name(name, None)?;
        self.store_scene();
        let id = self.scenes.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.scenes.push(Scene {
            id,
            name,
            programs: Vec::new(),
            devices: BTreeMap::new(),
        });
        self.active_scene = id;
        self.store_scene();
        Ok(id)
    }

    pub(crate) fn change_scene(
        &mut self,
        id: u32,
        name: &str,
        programs: &[String],
    ) -> Result<(), String> {
        let name = self.scene_name(name, Some(id))?;
        let mut list: Vec<String> = Vec::new();
        for program in programs {
            let program = program_name(program)?;
            if list.iter().any(|p| same_text(p, &program)) {
                continue;
            }
            let other = self
                .scenes
                .iter()
                .find(|s| s.id != id && s.programs.iter().any(|p| same_text(p, &program)));
            if let Some(other) = other {
                return Err(format!(
                    "The profile {} already uses {program}.",
                    other.name
                ));
            }
            list.push(program);
        }
        if list.len() > MAX_PROGRAMS {
            return Err("There are too many programs in this profile.".into());
        }
        let scene = self.scenes.iter_mut().find(|s| s.id == id);
        let scene = scene.ok_or("This profile no longer exists.")?;
        (scene.name, scene.programs) = (name, list);
        Ok(())
    }

    pub(crate) fn delete_scene(&mut self, id: u32) -> Result<(), String> {
        if id == self.active_scene {
            return Err("This profile is in use. Choose another one first.".into());
        }
        if self.return_to == Some(id) {
            return Err(
                "This profile returns when the program ends, so it is still needed.".into(),
            );
        }
        self.scenes.retain(|s| s.id != id);
        Ok(())
    }

    fn scene_name(&self, name: &str, own: Option<u32>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME {
            return Err(format!("Use a name with 1 to {MAX_NAME} characters."));
        }
        let mut others = self.scenes.iter().filter(|s| Some(s.id) != own);
        match others.any(|s| same_text(&s.name, name)) {
            true => Err(format!("There is already a profile called {name}.")),
            false => Ok(name.to_owned()),
        }
    }
}

fn same_text(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `"C:\Games\game.exe"` -> `game.exe`; the ending may be left out.
fn program_name(text: &str) -> Result<String, String> {
    let name = text.trim().trim_matches('"');
    let name = name.rsplit(['\\', '/']).next().unwrap_or_default().trim();
    if name.is_empty()
        || name.chars().count() > 120
        || name.contains(['<', '>', ':', '|', '?', '*'])
    {
        return Err("Enter the file name of a program, such as game.exe.".into());
    }
    Ok(match name.to_lowercase().ends_with(".exe") {
        true => name.to_owned(),
        false => format!("{name}.exe"),
    })
}

/// Follows the running programs. What the user chooses by hand stays until the next
/// program of a scene starts.
#[derive(Debug, Default)]
pub(crate) struct Switcher {
    /// The scene whose program runs, also when the user has chosen another one.
    running: Option<u32>,
}

impl Switcher {
    /// Returns the scene to show, if it has to change. `programs` are lowercase.
    pub fn step(&mut self, config: &mut Config, programs: &[String]) -> Option<u32> {
        let runs = |s: &&Scene| {
            let mut own = s.programs.iter();
            own.any(|p| programs.contains(&p.to_lowercase()))
        };
        // The first of two programs keeps the displays.
        let current = self.running.and_then(|id| config.scene(id)).filter(runs);
        let found = current.or_else(|| config.scenes.iter().find(runs));
        let found = found.map(|s| s.id);
        let next = match found {
            // Also after a restart, when the program ended in the meantime.
            None => config.return_to.take(),
            Some(_) if found == self.running => None,
            Some(_) => {
                config.return_to.get_or_insert(config.active_scene);
                found
            }
        };
        self.running = found;
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DeviceConfig;

    fn config() -> Config {
        let mut config = Config::default();
        config.devices.insert("a".into(), DeviceConfig::default());
        config.repair_scenes();
        config
    }

    fn fps(config: &Config) -> u32 {
        config.devices["a"].profile.max_fps
    }

    fn set_fps(config: &mut Config, fps: u32) {
        config.devices.get_mut("a").unwrap().profile.max_fps = fps;
    }

    #[test]
    fn changes_stay_in_their_scene() {
        let mut config = config();
        assert_eq!((config.scenes.len(), config.active_scene), (1, 1));
        set_fps(&mut config, 10);
        let game = config.add_scene(" Game ").unwrap();
        assert_eq!((config.active_scene, fps(&config)), (game, 10));
        set_fps(&mut config, 20);
        // A display that came later is not touched by a scene without it.
        config.devices.insert("b".into(), DeviceConfig::default());
        config.devices.get_mut("b").unwrap().profile.max_fps = 5;
        assert!(config.load_scene(1));
        assert_eq!(fps(&config), 10);
        assert_eq!(config.devices["b"].profile.max_fps, 5);
        assert!(config.load_scene(game));
        assert_eq!(fps(&config), 20);
        assert!(!config.load_scene(99));
        assert_eq!(config.active_scene, game);
    }

    #[test]
    fn the_orientation_belongs_to_the_display() {
        use crate::media::transform::Rotation;
        let mut config = config();
        config.add_scene("Game").unwrap();
        config.devices.get_mut("a").unwrap().orientation = Rotation::R180;
        config.load_scene(1);
        assert_eq!(config.devices["a"].orientation, Rotation::R180);
    }

    #[test]
    fn names_and_programs_are_checked() {
        let mut config = config();
        for bad in ["", "  ", "default", &"x".repeat(41)] {
            assert!(config.add_scene(bad).is_err(), "{bad}");
        }
        let game = config.add_scene("Game").unwrap();
        let list = [r#""C:\Games\My Game.exe""#, "MY GAME", "other"].map(String::from);
        config.change_scene(game, "Игри", &list).unwrap();
        let scene = config.scene(game).unwrap();
        assert_eq!(scene.name, "Игри");
        assert_eq!(scene.programs, ["My Game.exe", "other.exe"]);
        // Two scenes for one program would be a coin toss.
        assert!(config.change_scene(1, "Default", &list).is_err());
        assert!(config.change_scene(1, "Default", &["a?b".into()]).is_err());
        assert!(config.change_scene(9, "Nine", &[]).is_err());
        assert!(config.delete_scene(game).is_err());
        config.load_scene(1);
        config.delete_scene(game).unwrap();
        assert_eq!(config.scenes.len(), 1);
    }

    /// Default (1), Game (2) for a.exe and Work (3) for b.exe; Default is active.
    fn with_programs() -> (Config, Switcher) {
        let mut config = config();
        for (name, program) in [("Game", "A.exe"), ("Work", "b.exe")] {
            let id = config.add_scene(name).unwrap();
            config.change_scene(id, name, &[program.into()]).unwrap();
        }
        config.load_scene(1);
        (config, Switcher::default())
    }

    fn step(config: &mut Config, switcher: &mut Switcher, programs: &[&str]) -> u32 {
        let programs: Vec<_> = programs.iter().map(|p| p.to_string()).collect();
        if let Some(id) = switcher.step(config, &programs) {
            config.load_scene(id);
        }
        config.active_scene
    }

    #[test]
    fn a_program_shows_its_scene_and_the_old_one_returns() {
        let (mut config, mut switcher) = with_programs();
        let mut step = |programs: &[&str]| step(&mut config, &mut switcher, programs);
        assert_eq!(step(&["x.exe"]), 1);
        assert_eq!(step(&["x.exe", "a.exe"]), 2);
        // A second program waits for the first one.
        assert_eq!(step(&["b.exe", "a.exe"]), 2);
        assert_eq!(step(&["b.exe"]), 3);
        assert_eq!(step(&[]), 1);
        assert_eq!(step(&[]), 1);
    }

    #[test]
    fn a_choice_by_hand_stays() {
        let (mut config, mut switcher) = with_programs();
        assert_eq!(step(&mut config, &mut switcher, &["a.exe"]), 2);
        config.load_scene(3);
        config.return_to = None;
        assert_eq!(step(&mut config, &mut switcher, &["a.exe"]), 3);
        assert_eq!(step(&mut config, &mut switcher, &[]), 3);
        assert_eq!(step(&mut config, &mut switcher, &["a.exe"]), 2);
        assert_eq!(step(&mut config, &mut switcher, &[]), 3);
    }

    #[test]
    fn the_old_scene_returns_after_a_restart() {
        for still_running in [true, false] {
            let (mut config, mut switcher) = with_programs();
            step(&mut config, &mut switcher, &["a.exe"]);
            let mut switcher = Switcher::default();
            if still_running {
                assert_eq!(step(&mut config, &mut switcher, &["a.exe"]), 2);
            }
            assert_eq!(step(&mut config, &mut switcher, &[]), 1);
        }
    }
}
