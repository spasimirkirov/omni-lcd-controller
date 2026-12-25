//! Single instance handling, events and small Windows helpers.

use std::sync::mpsc::{Receiver, Sender, channel};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, INFINITE, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DispatchMessageW, GetMessageW, MB_ICONERROR, MSG,
    MessageBoxW, PostThreadMessageW, SW_SHOWNORMAL, TranslateMessage, WM_APP,
};

pub const BACKGROUND_ARG: &str = "--background";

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
