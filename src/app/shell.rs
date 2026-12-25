//! Single instance handling and events that work with and without a window.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use ttpal::controller::Controller;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, INFINITE, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DispatchMessageW, GetMessageW, MSG, PostThreadMessageW,
    TranslateMessage, WM_APP,
};

pub const MINIMIZED_ARG: &str = "--minimized";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Open,
    Settings,
    PauseAll,
    ResumeAll,
    RestoreAll,
    Exit,
}

/// Events that do not involve the window.
pub fn handle(event: Event, controller: &Controller) {
    match event {
        Event::PauseAll => controller.set_all_paused(true),
        Event::ResumeAll => controller.set_all_paused(false),
        Event::RestoreAll => controller.restore_all(),
        Event::Open | Event::Settings | Event::Exit => {}
    }
}

/// Delivers events to the main thread, whichever loop it is running.
#[derive(Clone)]
pub struct Shell {
    sender: Sender<Event>,
    main_thread: u32,
    window: Arc<Mutex<Option<egui::Context>>>,
}

impl Shell {
    /// Must be called on the main thread.
    pub fn new() -> (Self, Receiver<Event>) {
        let (sender, events) = channel();
        let shell = Self {
            sender,
            // SAFETY: no preconditions.
            main_thread: unsafe { GetCurrentThreadId() },
            window: Arc::default(),
        };
        (shell, events)
    }

    pub fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        let window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(window) = &*window {
            window.request_repaint();
        }
        // Also covers a window that is just closing.
        // SAFETY: a thread message without pointers.
        unsafe { PostThreadMessageW(self.main_thread, WM_APP, 0, 0) };
    }

    pub fn set_window(&self, window: Option<egui::Context>) {
        *self.window.lock().unwrap_or_else(PoisonError::into_inner) = window;
    }
}

/// Handles one window message; blocks until there is one. Returns `false` when
/// Windows asks the application to quit.
pub fn pump_message() -> bool {
    // SAFETY: MSG is plain data and valid for all calls.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        if GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) <= 0 {
            return false;
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    true
}

/// Proof that this is the only running TTPal. The named event exists as long as
/// the process does.
pub struct Instance(HANDLE);

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Instance {}

impl Instance {
    /// Returns `None` after asking the running instance to open its window.
    pub fn acquire() -> Option<Self> {
        let name: Vec<u16> = "Local\\TTPal.Open\0".encode_utf16().collect();
        // SAFETY: `name` is NUL-terminated; default security is fine.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
            if !event.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
                return None;
            }
            Some(Self(event))
        }
    }

    /// Forwards requests from later starts.
    pub fn notify(self, shell: Shell) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name("instance".into())
            .spawn(move || {
                let instance = self;
                // SAFETY: the handle stays open for the life of the process.
                while unsafe { WaitForSingleObject(instance.0, INFINITE) } == WAIT_OBJECT_0 {
                    shell.send(Event::Open);
                }
            })?;
        Ok(())
    }
}
