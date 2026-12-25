//! Downloads over HTTPS with the functions of Windows, which also check the
//! certificate and know the proxy settings.

use std::ffi::c_void;
use std::io::Error;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
};

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        if handle.is_null() {
            return Err(problem());
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: created by WinHTTP and closed once.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn problem() -> String {
    let code = Error::last_os_error().raw_os_error().unwrap_or(0);
    format!("no connection (code {code})")
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Reads `https://{host}{path}`, at most `limit` bytes. `progress` gets the received
/// and the expected number of bytes.
pub fn get(
    host: &str,
    path: &str,
    limit: usize,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<u8>, String> {
    let (agent, host, path) = (wide("Omni-LCD-Controller"), wide(host), wide(path));
    // SAFETY: all texts are NUL-terminated and outlive the calls. The handles are
    // dropped in the opposite order. Buffers are passed with their real sizes.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        let port = INTERNET_DEFAULT_HTTPS_PORT;
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        // Follows redirects, but never from HTTPS to HTTP.
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(problem());
        }
        let number = |what: u32| {
            let (mut value, mut size) = (0u32, 4u32);
            let ok = WinHttpQueryHeaders(
                request.0,
                what | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut value).cast(),
                &mut size,
                null_mut(),
            );
            (ok != 0).then_some(value)
        };
        match number(WINHTTP_QUERY_STATUS_CODE) {
            Some(200) => {}
            status => return Err(format!("the server answered {}", status.unwrap_or(0))),
        }
        let expected = number(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
        let mut data = Vec::new();
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut count = 0;
            let size = part.len() as u32;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), size, &mut count) == 0 {
                return Err(problem());
            }
            if count == 0 {
                break;
            }
            data.extend_from_slice(&part[..count as usize]);
            if data.len() > limit {
                return Err("the file is too large".into());
            }
            progress(data.len(), expected);
        }
        if expected > 0 && data.len() != expected {
            return Err("the download is not complete".into());
        }
        Ok(data)
    }
}
