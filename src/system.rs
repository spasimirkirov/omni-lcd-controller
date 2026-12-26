//! Process-level measurements and vendor software detection.

use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, SetProcessWorkingSetSize,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows_sys::core::BOOL;

/// Total CPU time (user + kernel) used by this process.
pub fn cpu_time() -> Duration {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the pseudo handle is always valid; all pointers are locals.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

/// Current working set of this process in bytes.
pub fn working_set() -> usize {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: plain data, with its size passed alongside.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size);
        counters.WorkingSetSize
    }
}

/// Gives memory back to Windows that is not in use. What is needed again returns by
/// itself; starting up and the window leave a lot that is not.
pub fn release_unused_memory() {
    // SAFETY: the pseudo handle is always valid; these sizes ask for exactly this.
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Whether TT RGB PLUS is among these programs. Both programs writing to one LCD
/// would interleave frame packets.
pub fn is_vendor_software(programs: &[String]) -> bool {
    programs.iter().any(|p| p.starts_with("ttrgbplus"))
}

pub fn vendor_software_running() -> bool {
    running_programs().is_some_and(|programs| is_vendor_software(&programs))
}

/// The file names of all running programs in lowercase. Only Windows is asked; the
/// programs themselves are not opened, which anti-cheat software would notice.
pub fn running_programs() -> Option<Vec<String>> {
    let programs = processes()?;
    Some(
        programs
            .into_iter()
            .map(|(_, p)| p.to_lowercase())
            .collect(),
    )
}

/// The programs with a visible window, for the user to choose from.
pub fn programs_with_windows() -> Vec<String> {
    unsafe extern "system" fn visit(window: HWND, list: LPARAM) -> BOOL {
        let mut id = 0;
        // SAFETY: Windows passes a valid window, and `list` is the vector below.
        unsafe {
            if IsWindowVisible(window) != 0 && GetWindowTextLengthW(window) > 0 {
                GetWindowThreadProcessId(window, &mut id);
                (*(list as *mut Vec<u32>)).push(id);
            }
        }
        1
    }
    let mut ids: Vec<u32> = Vec::new();
    // SAFETY: the vector outlives the call, which runs `visit` on this thread.
    unsafe { EnumWindows(Some(visit), &raw mut ids as LPARAM) };
    // Parts of Windows with windows of their own.
    const SYSTEM: [&str; 4] = [
        "applicationframehost.exe",
        "explorer.exe",
        "systemsettings.exe",
        "textinputhost.exe",
    ];
    let own = std::process::id();
    let mut names: Vec<_> = processes()
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| *id != own && ids.contains(id))
        .map(|(_, name)| name)
        .filter(|name| !SYSTEM.contains(&name.to_lowercase().as_str()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// IDs and file names. `None` if Windows does not answer.
fn processes() -> Option<Vec<(u32, String)>> {
    // SAFETY: the snapshot is checked and closed; the entry size is set.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut list = Vec::new();
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            list.push((entry.th32ProcessID, name));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_programs_are_found() {
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_string_lossy().to_lowercase();
        let programs = running_programs().unwrap();
        assert!(programs.contains(&own));
        assert!(
            !programs_with_windows()
                .iter()
                .any(|p| p.to_lowercase() == own)
        );
        assert!(is_vendor_software(&[
            "a.exe".into(),
            "ttrgbplus.exe".into()
        ]));
        assert!(!is_vendor_software(&["a.exe".into()]));
    }

    #[test]
    #[ignore = "measurement"]
    fn timing() {
        let mut worst = (Duration::ZERO, Duration::ZERO);
        let cpu = cpu_time();
        for _ in 0..200 {
            let start = std::time::Instant::now();
            running_programs().unwrap();
            worst.0 = worst.0.max(start.elapsed());
            let start = std::time::Instant::now();
            programs_with_windows();
            worst.1 = worst.1.max(start.elapsed());
        }
        println!(
            "worst {worst:?}, CPU for 200 of both {:?}",
            cpu_time() - cpu
        );
    }
}
