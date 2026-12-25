//! Notification area icon.

use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::icon;
use super::shell::{Event, Shell};

/// The icon disappears when the returned value is dropped.
pub fn create(shell: &Shell) -> anyhow::Result<TrayIcon> {
    let menu = Menu::new();
    let mut events = Vec::new();
    for (index, (text, event)) in [
        ("Open control panel", Event::Open),
        ("Pause all displays", Event::PauseAll),
        ("Resume all displays", Event::ResumeAll),
        ("Restore profiles", Event::RestoreAll),
        ("Settings", Event::Settings),
        ("Exit", Event::Exit),
    ]
    .into_iter()
    .enumerate()
    {
        if matches!(index, 1 | 4 | 5) {
            menu.append(&PredefinedMenuItem::separator())?;
        }
        let item = MenuItem::new(text, true, None);
        menu.append(&item)?;
        events.push((item.id().clone(), event));
    }
    let clicked = shell.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if let Some((_, event)) = events.iter().find(|(id, _)| *id == e.id) {
            clicked.send(*event);
        }
    })));
    let clicked = shell.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            clicked.send(Event::Open);
        }
    }));
    let icon = Icon::from_rgba(icon::pixels(), icon::SIZE, icon::SIZE)?;
    Ok(TrayIconBuilder::new()
        .with_tooltip("TTPal")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?)
}
