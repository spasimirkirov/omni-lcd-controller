//! Notification area icon.

use std::sync::Arc;

use omni_lcd::controller::Controller;
use tauri::AppHandle;
use tauri::image::Image;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use super::{icon, window};

pub fn create(app: &AppHandle, controller: Arc<Controller>) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text("open", "Open Omni LCD")
        .separator()
        .text("pause", "Pause all displays")
        .text("resume", "Resume all displays")
        .text("restore", "Restore profiles")
        .separator()
        .text("settings", "Settings")
        .separator()
        .text("exit", "Exit")
        .build()?;
    TrayIconBuilder::new()
        .tooltip("Omni LCD Controller")
        .icon(Image::new_owned(icon::pixels(), icon::SIZE, icon::SIZE))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => window::open(app, None),
            "pause" => controller.set_all_paused(true),
            "resume" => controller.set_all_paused(false),
            "restore" => controller.restore_all(),
            "settings" => window::open(app, Some("settings")),
            "exit" => app.exit(0),
            _ => {}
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
    Ok(())
}
