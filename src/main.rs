//! TTPal desktop application: a tray icon, the display workers and a control
//! panel served to the local browser.
#![windows_subsystem = "windows"]

mod app;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use app::library::Library;
use app::panel::Panel;
use app::shell::{self, Event, Instance, Shell};
use app::{logging, tray};
use ttpal::config;
use ttpal::controller::Controller;

fn main() -> ExitCode {
    if std::env::args().any(|a| a == shell::QUIT_ARG) {
        let ended = shell::quit_running(Duration::from_secs(10));
        return if ended {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // A second start only opens the panel of the first instance.
    let Some(instance) = Instance::acquire() else {
        return ExitCode::SUCCESS;
    };
    let directory = config::data_dir();
    logging::start(&directory.join("logs"));
    log::info!("TTPal {} started", env!("CARGO_PKG_VERSION"));
    if let Err(e) = run(instance, &directory) {
        log::error!("{e:#}");
        shell::error_box(&format!("{e:#}"));
    }
    log::info!("TTPal stopped");
    ExitCode::SUCCESS
}

fn run(instance: Instance, directory: &std::path::Path) -> anyhow::Result<()> {
    let (shell, events) = Shell::new();
    instance.notify(shell.clone())?;
    // Declared before the panel, so it outlives the panel and finishes last.
    let controller = Arc::new(Controller::start(directory.join("config.json"))?);
    let settings = controller.settings();
    log::set_max_level(settings.log_level);
    let library = Library::new(directory.join("media"))?;
    let panel = Panel::start(controller.clone(), library, &directory.join("panel-token"))?;
    let _tray = tray::create(&shell)?;

    let background = std::env::args().any(|a| a == shell::BACKGROUND_ARG);
    if settings.open_panel && !background {
        shell::open_url(&panel.url(""));
    }
    loop {
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Open => shell::open_url(&panel.url("")),
                Event::Settings => shell::open_url(&panel.url("settings")),
                Event::PauseAll => controller.set_all_paused(true),
                Event::ResumeAll => controller.set_all_paused(false),
                Event::RestoreAll => controller.restore_all(),
                Event::Exit => return Ok(()),
            }
        }
        if !shell::pump_message() {
            return Ok(());
        }
    }
}
