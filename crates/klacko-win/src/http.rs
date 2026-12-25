//! WinHTTP for the few GET requests Klacko makes: sounds, GitHub release pages and the signed MSI.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

use crate::win::{APP, wide};

/// Largest single read, so a body is never held in one unbounded allocation step.
const CHUNK: usize = 64 * 1024;

/// A WinHTTP handle, closed when dropped.
pub struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHttpOpen/Connect/OpenRequest and is closed only here.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// A session with the timeouts (resolve, connect, send, receive) in milliseconds.
pub fn session(timeouts: [i32; 4]) -> Option<Handle> {
    let agent = wide(APP);
    // SAFETY: the agent string is NUL-terminated and alive for the call; null proxy strings are allowed.
    let raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if raw.is_null() {
        return None;
    }
    let session = Handle(raw);
    // SAFETY: the session handle is valid for the duration of the call.
    unsafe {
        WinHttpSetTimeouts(
            session.0,
            timeouts[0],
            timeouts[1],
            timeouts[2],
            timeouts[3],
        )
    }
    .ok()?;
    Some(session)
}

/// A connection to `host` over HTTPS.
pub fn connect(session: &Handle, host: &str) -> Option<Handle> {
    let host = wide(host);
    // SAFETY: the session handle is live; the host string is NUL-terminated and alive for the call.
    let raw = unsafe {
        WinHttpConnect(
            session.0,
            PCWSTR(host.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    };
    (!raw.is_null()).then_some(Handle(raw))
}

/// One GET request. Its steps run in a fixed order: open, optional redirect switch, send and
/// receive, then status or Location.
pub struct Request(Handle);

impl Request {
    pub fn get(conn: &Handle, path: &str) -> Option<Request> {
        let verb = wide("GET");
        let path = wide(path);
        // SAFETY: the connection is live; verb and path are NUL-terminated and alive for the call. The
        // null referer and accept-types arguments are what WINHTTP_NO_REFERER and WINHTTP_DEFAULT_ACCEPT_TYPES are.
        // SAFETY: the connection is live and the NUL-terminated strings are alive for the call
        let raw = unsafe {
            WinHttpOpenRequest(
                conn.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                null_mut(),
                WINHTTP_FLAG_SECURE,
            )
        };
        (!raw.is_null()).then_some(Request(Handle(raw)))
    }

    /// Stops WinHTTP from following redirects, so the Location header can be read.
    pub fn without_redirects(&self) -> bool {
        let off = WINHTTP_DISABLE_REDIRECTS.to_le_bytes();
        // SAFETY: the request handle is live; the option buffer is alive for the call.
        unsafe {
            WinHttpSetOption(
                Some(self.0.0 as *const c_void),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&off),
            )
        }
        .is_ok()
    }

    /// Sends the request and receives the response headers.
    pub fn send(&self) -> bool {
        // SAFETY: the request handle is live; no request body is sent.
        unsafe {
            WinHttpSendRequest(self.0.0, None, None, 0, 0, 0).is_ok()
                && WinHttpReceiveResponse(self.0.0, null_mut()).is_ok()
        }
    }

    /// The HTTP status code of the received response.
    pub fn status(&self) -> Option<u32> {
        let mut status = 0u32;
        let mut size = 4u32;
        // SAFETY: the status and size are live locals of the sizes passed; no index is requested.
        unsafe {
            WinHttpQueryHeaders(
                self.0.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status as *mut u32).cast()),
                &mut size,
                null_mut(),
            )
        }
        .ok()?;
        Some(status)
    }

    /// The Location header, when the response has one that fits 255 characters.
    pub fn location(&self) -> Option<String> {
        let mut buf = [0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: the buffer and its byte size are live locals; no index is requested.
        unsafe {
            WinHttpQueryHeaders(
                self.0.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                null_mut(),
            )
        }
        .ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    /// The whole body, or None when reading fails or the body reaches `cap` bytes.
    pub fn body(&self, cap: usize) -> Option<Vec<u8>> {
        let mut body = Vec::new();
        loop {
            if body.len() >= cap {
                return None;
            }
            let want = (cap - body.len()).min(CHUNK);
            let start = body.len();
            body.resize(start + want, 0);
            let mut got = 0u32;
            // SAFETY: the destination is a live slice of `want` bytes; `got` is a live local.
            unsafe {
                WinHttpReadData(
                    self.0.0,
                    body[start..].as_mut_ptr().cast(),
                    want as u32,
                    &mut got,
                )
            }
            .ok()?;
            body.truncate(start + got as usize);
            if got == 0 {
                return Some(body);
            }
        }
    }
}

/// GET `path`, reading the body for a 200 response. Returns the status (0 for any failure) and the
/// body, which is empty unless the status is 200.
pub fn fetch(conn: &Handle, path: &str, cap: usize) -> (u32, Vec<u8>) {
    let Some(request) = Request::get(conn, path) else {
        return (0, Vec::new());
    };
    if !request.send() {
        return (0, Vec::new());
    }
    let Some(status) = request.status() else {
        return (0, Vec::new());
    };
    if status != 200 {
        return (status, Vec::new());
    }
    match request.body(cap) {
        Some(body) => (200, body),
        None => (0, Vec::new()),
    }
}
