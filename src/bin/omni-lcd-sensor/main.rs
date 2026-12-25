//! A small Windows service that publishes the CPU temperature for Omni LCD. It is
//! optional and has its own installer. See `src/cpu_service.rs` for the other side.

mod driver;

use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use driver::Processor;
use omni_lcd::cpu_service::Publisher;
use windows_sys::Win32::Foundation::{NO_ERROR, WAIT_TIMEOUT};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerW, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW,
    SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

/// The driver may appear later, for example while it is updated.
const RETRY: Duration = Duration::from_secs(10);

static STOP: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

fn main() -> anyhow::Result<()> {
    // For tests, as an administrator.
    if std::env::args().any(|a| a == "--once") {
        println!("{:.1}", Processor::open()?.temperature()?);
        return Ok(());
    }
    let mut name: Vec<u16> = "OmniLcdSensor\0".encode_utf16().collect();
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry and outlives the call.
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        anyhow::bail!(
            "This is a Windows service of Omni LCD. It has no window and starts by itself."
        );
    }
    Ok(())
}

unsafe extern "system" fn service(_: u32, _: *mut *mut u16) {
    let name: Vec<u16> = "OmniLcdSensor\0".encode_utf16().collect();
    // SAFETY: the texts are NUL-terminated and the event stays open until the end of the
    // process, so the handler can always use it.
    unsafe {
        let stop = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        STOP.store(stop, Ordering::SeqCst);
        let status = RegisterServiceCtrlHandlerW(name.as_ptr(), Some(control));
        if status.is_null() {
            return;
        }
        report(status, SERVICE_RUNNING, NO_ERROR);
        let ended = match Publisher::new() {
            Ok(publisher) => {
                run(&publisher, |time| {
                    WaitForSingleObject(stop, time.as_millis() as u32) == WAIT_TIMEOUT
                });
                NO_ERROR
            }
            Err(e) => e.raw_os_error().unwrap_or(1) as u32,
        };
        report(status, SERVICE_STOPPED, ended);
    }
}

unsafe extern "system" fn control(code: u32) {
    if matches!(code, SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN) {
        // SAFETY: set before this handler was registered and never closed.
        unsafe { SetEvent(STOP.load(Ordering::SeqCst)) };
    }
}

unsafe fn report(service: SERVICE_STATUS_HANDLE, state: SERVICE_STATUS_CURRENT_STATE, code: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: code,
        ..SERVICE_STATUS::default()
    };
    // SAFETY: the handle is valid as long as the service runs.
    unsafe { SetServiceStatus(service, &status) };
}

/// Publishes one value per second. `wait` returns `false` when the service has to end.
fn run(publisher: &Publisher, wait: impl Fn(Duration) -> bool) {
    let mut processor = None;
    let mut attempt = Instant::now();
    loop {
        if processor.is_none() && Instant::now() >= attempt {
            processor = Processor::open().ok();
            attempt = Instant::now() + RETRY;
        }
        let mut value = None;
        if let Some(open) = &processor {
            value = open.temperature().ok();
            // The driver may be gone; open it again next time.
            if value.is_none() {
                processor = None;
            }
        }
        publisher.publish(value);
        if !wait(Duration::from_secs(1)) {
            break;
        }
    }
    publisher.publish(None);
}
