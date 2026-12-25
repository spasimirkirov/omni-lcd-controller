//! Single instance handling, events and small Windows helpers.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, GetCurrentThreadId, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DispatchMessageW, GetMessageW, MB_ICONERROR, MSG,
    MessageBoxW, PostThreadMessageW, SW_SHOWNORMAL, TranslateMessage, WM_APP,
};

pub const BACKGROUND_ARG: &str = "--background";
/// Ends the running instance; used by the installer.
pub const QUIT_ARG: &str = "--quit";

/// Exists while TTPal runs. The installer looks for this name too.
const OPEN_EVENT: &str = "Local\\TTPal.Open";
const EXIT_EVENT: &str = "Local\\TTPal.Exit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Open,
    Settings,
    PauseAll,
    ResumeAll,
    RestoreAll,
    Exit,
}

/// Delivers events to the main thread, which waits for window messages.
#[derive(Clone)]
pub struct Shell {
    sender: Sender<Event>,
    main_thread: u32,
}

impl Shell {
    /// Must be called on the main thread.
    pub fn new() -> (Self, Receiver<Event>) {
        let (sender, events) = channel();
        // SAFETY: no preconditions.
        let main_thread = unsafe { GetCurrentThreadId() };
        let shell = Self {
            sender,
            main_thread,
        };
        (shell, events)
    }

    pub fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        // SAFETY: a thread message without pointers.
        unsafe { PostThreadMessageW(self.main_thread, WM_APP, 0, 0) };
    }
}

/// Opens an address in the default browser.
pub fn open_url(url: &str) {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values up to 32 are error codes.
    if result as usize <= 32 {
        log::error!("cannot open the browser: code {}", result as usize);
    }
}

pub fn error_box(text: &str) {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("TTPal"));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        )
    };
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
    /// Returns `None` after asking the running instance to open the panel.
    pub fn acquire() -> Option<Self> {
        let name = event_name(OPEN_EVENT);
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
        let name = event_name(EXIT_EVENT);
        // SAFETY: `name` is NUL-terminated; default security is fine.
        let exit = Self(unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) });
        if exit.0.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let exiting = shell.clone();
        std::thread::Builder::new()
            .name("exit request".into())
            .spawn(move || {
                let exit = exit;
                // SAFETY: the handle stays open for the life of the process.
                if unsafe { WaitForSingleObject(exit.0, INFINITE) } == WAIT_OBJECT_0 {
                    exiting.send(Event::Exit);
                }
            })?;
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

fn event_name(name: &str) -> Vec<u16> {
    name.encode_utf16().chain(Some(0)).collect()
}

/// Sets a named event; `false` when it does not exist.
fn signal(name: &str) -> bool {
    let name = event_name(name);
    // SAFETY: `name` is NUL-terminated and the handle is closed once.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if event.is_null() {
            return false;
        }
        SetEvent(event);
        CloseHandle(event);
    }
    true
}

fn running() -> bool {
    let name = event_name(OPEN_EVENT);
    // SAFETY: as in `signal`.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        !event.is_null() && CloseHandle(event) != 0
    }
}

/// Asks the running instance to exit and waits for it. Returns `false` when it
/// is still running after `timeout`.
pub fn quit_running(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    signal(EXIT_EVENT);
    while running() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}
