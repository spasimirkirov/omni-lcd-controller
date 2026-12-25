//! TTPal desktop application.
#![windows_subsystem = "windows"]

mod app;

use std::sync::mpsc::Receiver;

use app::shell::{self, Event, Instance, Shell};
use app::{logging, tray, ui};
use ttpal::config;
use ttpal::controller::Controller;

fn main() {
    // A second start only brings the first instance to the front.
    let Some(instance) = Instance::acquire() else {
        return;
    };
    let directory = config::data_dir();
    logging::start(&directory.join("logs"));
    log::info!("TTPal {} started", env!("CARGO_PKG_VERSION"));
    if let Err(e) = run(instance, &directory) {
        log::error!("{e:#}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("TTPal")
            .set_description(format!("{e:#}"))
            .show();
    }
    log::info!("TTPal stopped");
}

fn run(instance: Instance, directory: &std::path::Path) -> anyhow::Result<()> {
    let (shell, events) = Shell::new();
    instance.notify(shell.clone())?;
    let controller = Controller::start(directory.join("config.json"))?;
    let settings = controller.settings();
    log::set_max_level(settings.log_level);
    let _tray = tray::create(&shell)?;

    let mut state = ui::UiState::default();
    let minimized = std::env::args().any(|a| a == shell::MINIMIZED_ARG);
    let mut visible = !(minimized || settings.start_minimized);
    loop {
        if visible {
            // Closing the window also frees its GPU resources; playback goes on.
            ui::show(&controller, &shell, &events, &mut state)?;
            if state.exit {
                return Ok(());
            }
        }
        match wait_in_tray(&controller, &events, &mut state) {
            Event::Exit => return Ok(()),
            _ => visible = true,
        }
    }
}

/// Runs without a window until one is needed.
fn wait_in_tray(
    controller: &Controller,
    events: &Receiver<Event>,
    state: &mut ui::UiState,
) -> Event {
    loop {
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Exit | Event::Open => return event,
                Event::Settings => {
                    state.open_settings();
                    return event;
                }
                other => shell::handle(other, controller),
            }
        }
        if !shell::pump_message() {
            return Event::Exit;
        }
    }
}
