//! Asks a server on the internet. Only updates and sending an export use it, both only
//! after a click.

use std::ffi::c_void;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone, Copy)]
pub struct Server<'a> {
    pub host: &'a str,
    /// A port on this PC without encryption, only for tests. Everything else is HTTPS.
    pub port: Option<u16>,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Loads something, or sends a text. Returns the status and the answer, or None without an
/// answer or when it is larger than `most`. Windows checks the certificate, follows the server
/// to where it keeps its files, and never goes on without encryption.
pub fn ask(server: Server, path: &str, text: Option<&str>, most: usize) -> Option<(u32, Vec<u8>)> {
    const HTTPS: u16 = 443;
    let (host, path) = (HSTRING::from(server.host), HSTRING::from(path));
    let secure = if server.port.is_some() { WINHTTP_OPEN_REQUEST_FLAGS(0) } else { WINHTTP_FLAG_SECURE };
    let verb: PCWSTR = if text.is_some() { w!("POST") } else { w!("GET") };
    unsafe {
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("WhyLag"), proxy, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000).ok()?;
        let connection = Handle::new(WinHttpConnect(session.0, &host, server.port.unwrap_or(HTTPS), 0))?;
        let request =
            Handle::new(WinHttpOpenRequest(connection.0, verb, &path, None, None, std::ptr::null(), secure))?;
        let kind: Vec<u16> = "Content-Type: text/plain; charset=utf-8".encode_utf16().collect();
        let size = text.map_or(0, str::len) as u32;
        let body = text.map(|t| t.as_ptr() as *const c_void);
        WinHttpSendRequest(request.0, text.map(|_| &kind[..]), body, size, size, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

        let (mut status, mut size, mut index) = (0u32, 4u32, 0u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let to = Some(&mut status as *mut u32 as _);
        WinHttpQueryHeaders(request.0, what, None, to, &mut size, &mut index).ok()?;
        let (mut all, mut part) = (Vec::new(), vec![0u8; 64 << 10]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut read).ok()?;
            if read == 0 {
                return Some((status, all));
            }
            all.extend_from_slice(&part[..read as usize]);
            if all.len() > most {
                return None;
            }
        }
    }
}
