//! Notification area icon.

use std::sync::Arc;
use std::sync::mpsc::channel;

use omni_lcd::controller::Controller;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuBuilder, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

use super::{icon, window};

/// Comes before the ID of a profile in the names of the menu entries.
const PROFILE: &str = "profile-";

pub fn create(app: &AppHandle, controller: Arc<Controller>) -> tauri::Result<()> {
    let profiles = Profiles::new(app, &controller)?;
    let for_events = controller.clone();
    let tray = TrayIconBuilder::new()
        .tooltip("Omni LCD Controller")
        .icon(Image::new_owned(icon::pixels(), icon::SIZE, icon::SIZE))
        .menu(&profiles.menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => window::open(app, None),
            "profiles" => window::open(app, Some("profiles")),
            "pause" => for_events.set_all_paused(true),
            "resume" => for_events.set_all_paused(false),
            "restore" => for_events.restore_all(),
            "settings" => window::open(app, Some("settings")),
            "exit" => app.exit(0),
            id => {
                let id = id.strip_prefix(PROFILE).and_then(|id| id.parse().ok());
                if let Some(id) = id {
                    for_events.select_scene(id);
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                window::open(tray.app_handle(), None);
            }
        })
        .build(app)?;
    follow(app.clone(), tray, controller, profiles)?;
    Ok(())
}

/// The menu and its entries for the profiles.
struct Profiles {
    menu: Menu<Wry>,
    names: Vec<(u32, String)>,
    items: Vec<CheckMenuItem<Wry>>,
}

impl Profiles {
    fn new(app: &AppHandle, controller: &Controller) -> tauri::Result<Self> {
        let (names, active) = names(controller);
        let mut items = Vec::new();
        let mut submenu = SubmenuBuilder::new(app, "Profile");
        for (id, name) in &names {
            // A single & would underline the next letter.
            let text = name.replace('&', "&&");
            let key = format!("{PROFILE}{id}");
            let item = CheckMenuItem::with_id(app, key, text, true, *id == active, None::<&str>)?;
            submenu = submenu.item(&item);
            items.push(item);
        }
        let submenu = submenu
            .separator()
            .text("profiles", "Edit profiles")
            .build()?;
        let menu = MenuBuilder::new(app)
            .text("open", "Open Omni LCD")
            .separator()
            .item(&submenu)
            .text("pause", "Pause all displays")
            .text("resume", "Resume all displays")
            .text("restore", "Restore displays")
            .separator()
            .text("settings", "Settings")
            .separator()
            .text("exit", "Exit")
            .build()?;
        Ok(Self { menu, names, items })
    }
}

fn names(controller: &Controller) -> (Vec<(u32, String)>, u32) {
    let (scenes, active, _) = controller.scenes();
    (scenes.into_iter().map(|s| (s.id, s.name)).collect(), active)
}

/// Keeps the menu up to date. It is only replaced when the names change, because it
/// may be open.
fn follow(
    app: AppHandle,
    tray: TrayIcon,
    controller: Arc<Controller>,
    mut profiles: Profiles,
) -> std::io::Result<()> {
    let (sender, changes) = channel();
    controller.on_scenes_changed(sender);
    // The controller owns the sender, so a strong reference would never end.
    let controller = Arc::downgrade(&controller);
    std::thread::Builder::new()
        .name("tray menu".into())
        .spawn(move || {
            while changes.recv().is_ok() {
                let Some(controller) = controller.upgrade() else {
                    return;
                };
                let (names, active) = names(&controller);
                let result = if names == profiles.names {
                    let mut items = names.iter().zip(&profiles.items);
                    items.try_for_each(|((id, _), item)| item.set_checked(*id == active))
                } else {
                    Profiles::new(&app, &controller).and_then(|new| {
                        profiles = new;
                        tray.set_menu(Some(profiles.menu.clone()))
                    })
                };
                if let Err(e) = result {
                    log::error!("cannot update the menu: {e}");
                }
            }
        })?;
    Ok(())
}
