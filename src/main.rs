//! Omni LCD desktop application: a tray icon, the display workers and a window.
#![windows_subsystem = "windows"]

mod app;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use app::library::Library;
use app::panel::{self, Panel};
use app::shell::{self, Instance};
use app::{autostart, logging, tray, window};
use omni_lcd::config;
use omni_lcd::controller::Controller;
use tauri::{Manager, RunEvent};

fn main() -> ExitCode {
    if std::env::args().any(|a| a == shell::QUIT_ARG) {
        let ended = shell::quit_running(Duration::from_secs(10));
        return if ended {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // A second start only opens the window of the first instance.
    let Some(instance) = Instance::acquire() else {
        return ExitCode::SUCCESS;
    };
    if !shell::quit_old(Duration::from_secs(10)) {
        shell::error_box(
            "TTPal, the earlier version of this program, is still running. Exit it first.",
        );
        return ExitCode::FAILURE;
    }
    let adopted = config::adopt_old_data();
    let directory = config::data_dir();
    logging::start(&directory.join("logs"));
    log::info!("Omni LCD {} started", env!("CARGO_PKG_VERSION"));
    match adopted {
        Ok(true) => log::info!("took over the settings of TTPal"),
        Ok(false) => {}
        Err(e) => log::error!("cannot take over the settings of TTPal: {e}"),
    }
    if std::env::var_os(config::DATA_DIR_VARIABLE).is_none()
        && let Err(e) = autostart::adopt_old()
    {
        log::error!("cannot take over the automatic start of TTPal: {e}");
    }
    if let Err(e) = run(instance, &directory) {
        log::error!("{e:#}");
        shell::error_box(&format!("{e:#}"));
    }
    log::info!("Omni LCD stopped");
    ExitCode::SUCCESS
}

fn run(instance: Instance, directory: &Path) -> anyhow::Result<()> {
    // Declared first, so it is dropped last.
    let controller = Arc::new(Controller::start(directory.join("config.json"))?);
    let settings = controller.settings();
    log::set_max_level(settings.log_level);
    let library = Library::new(directory.join("media"))?;

    let for_tray = controller.clone();
    let app = tauri::Builder::default()
        .manage(Panel::new(controller.clone(), library))
        .invoke_handler(tauri::generate_handler![
            panel::command,
            panel::state,
            panel::pictures,
            panel::diagnostics,
            panel::unlisted,
            panel::programs,
            panel::request_display,
            panel::media,
            panel::add_media,
            panel::add_app,
        ])
        .setup(move |app| {
            let handle = app.handle();
            let (opened, exited) = (handle.clone(), handle.clone());
            instance.notify(move || window::open(&opened, None), move || exited.exit(0))?;
            if let Err(e) = handle.state::<Panel>().update_server() {
                log::error!("{e}");
                for_tray.set_notice(Some(e));
            }
            handle.state::<Panel>().updater().start(for_tray.clone());
            tray::create(handle, for_tray)?;
            if settings.open_panel {
                window::open(handle, None);
            } else {
                window::tidy_up(handle);
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run_return(|app, event| {
        if matches!(event, RunEvent::Exit) {
            app.state::<Panel>().stop_server();
        }
        // Closing the window leaves Omni LCD running next to the clock.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    Ok(())
}
