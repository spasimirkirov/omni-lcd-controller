//! Single instance handling and small Windows helpers.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL,
};

pub const BACKGROUND_ARG: &str = "--background";
/// Ends the running instance; used by the installer.
pub const QUIT_ARG: &str = "--quit";

/// Exists while TTPal runs. The installer looks for this name too.
const OPEN_EVENT: &str = "Local\\TTPal.Open";
const EXIT_EVENT: &str = "Local\\TTPal.Exit";

/// Opens an address in the default browser; `false` if that fails.
pub fn open_url(url: &str) -> bool {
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
    result as usize > 32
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

/// Proof that this is the only running TTPal. The named event exists as long as
/// the process does.
pub struct Instance(HANDLE);

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Instance {}

impl Instance {
    /// Returns `None` after asking the running instance to open its window.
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

    /// Forwards the requests of later starts.
    pub fn notify(
        self,
        open: impl Fn() + Send + 'static,
        exit: impl Fn() + Send + 'static,
    ) -> std::io::Result<()> {
        let name = event_name(EXIT_EVENT);
        // SAFETY: `name` is NUL-terminated; default security is fine.
        let exit_event = Self(unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) });
        if exit_event.0.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        self.on_signal("instance", open)?;
        exit_event.on_signal("exit request", exit)
    }

    /// Calls `action` on a new thread whenever the event is set.
    fn on_signal(self, thread: &str, action: impl Fn() + Send + 'static) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name(thread.into())
            .spawn(move || {
                let event = self;
                // SAFETY: the handle stays open for the life of the process.
                while unsafe { WaitForSingleObject(event.0, INFINITE) } == WAIT_OBJECT_0 {
                    action();
                }
            })?;
        Ok(())
    }
}

fn event_name(name: &str) -> Vec<u16> {
    // A copy with its own data folder is a separate instance.
    let own = std::env::var(ttpal::config::DATA_DIR_VARIABLE).unwrap_or_default();
    format!("{name}{}", own.replace('\\', "/"))
        .encode_utf16()
        .chain(Some(0))
        .collect()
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
