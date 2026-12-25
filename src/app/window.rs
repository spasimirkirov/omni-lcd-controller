//! The main window. It only exists while it is open, so a closed window costs
//! no memory.

use std::time::Duration;

use omni_lcd::{config, system};
use tauri::webview::Color;
use tauri::{AppHandle, Manager, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use super::panel::Panel;

const LABEL: &str = "main";
const BACKGROUND: Color = Color(20, 23, 28, 255);

/// Opens the window or brings it to the front, optionally on a certain page.
pub fn open(app: &AppHandle, page: Option<&'static str>) {
    let app = app.clone();
    // Creating a window inside an event handler would block on Windows.
    std::thread::spawn(move || {
        if let Err(e) = show(&app, page) {
            log::error!("cannot open the window: {e}");
            super::shell::error_box(&format!(
                "The window cannot be opened: {e}\n\nOmni LCD needs the Microsoft Edge WebView2 \
                 Runtime, which is part of Windows 11. The displays keep working."
            ));
        }
    });
}

/// Releases memory a little later, when everything has settled, unless the window is
/// open.
pub fn tidy_up(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        if app.get_webview_window(LABEL).is_none() {
            system::release_unused_memory();
        }
    });
}

fn show(app: &AppHandle, page: Option<&str>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
        if let Some(page) = page {
            window.eval(format!("openPage({page:?})"))?;
        }
        return Ok(());
    }
    let url = format!("index.html#{}", page.unwrap_or_default());
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()))
        .title("Omni LCD Controller")
        .inner_size(1240.0, 780.0)
        .min_inner_size(720.0, 480.0)
        .center()
        .maximized(true)
        .theme(Some(Theme::Dark))
        .background_color(BACKGROUND)
        // The page handles dropped files itself.
        .disable_drag_drop_handler()
        .data_directory(config::data_dir().join("window"))
        .on_navigation(|url| url.host_str() == Some("tauri.localhost"))
        .build()?;
    let app = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            app.state::<Panel>().closed();
            tidy_up(&app);
        }
    });
    Ok(())
}
