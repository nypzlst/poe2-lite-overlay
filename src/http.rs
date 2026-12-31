//! Minimal HTTPS client on top of WinHTTP: system proxy, TLS and gzip for free.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

const AGENT: &str = concat!("poe2-lite-overlay/", env!("CARGO_PKG_VERSION"));
/// Default upper bound on HTTP response bodies (dictionaries, searches, rates).
pub const DEFAULT_MAX_BYTES: usize = 32 * 1024 * 1024;

pub struct Response {
    pub status: u32,
    /// Names are lower-case.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self, String> {
        if h.is_null() {
            Err(last_error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn last_error() -> String {
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => "сервер не ответил вовремя".into(),
        ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT => {
            "нет соединения с сервером".into()
        }
        ERROR_WINHTTP_CONNECTION_ERROR => "соединение прервано".into(),
        ERROR_WINHTTP_SECURE_FAILURE => "ошибка защищённого соединения".into(),
        e => format!("ошибка сети {e}"),
    }
}

pub struct Client {
    session: Handle,
}

// WinHTTP session handles are documented as thread-safe for concurrent
// `WinHttpConnect` calls from multiple worker threads.
unsafe impl Send for Client {}
unsafe impl Sync for Client {}

impl Client {
    /// Process-wide shared WinHTTP session so worker threads reuse TLS sessions
    /// and system proxy discovery instead of re-running WPAD on every thread.
    pub fn shared() -> Result<Arc<Self>, String> {
        static SHARED: Mutex<Option<Arc<Client>>> = Mutex::new(None);
        if let Ok(guard) = SHARED.lock()
            && let Some(c) = guard.as_ref()
        {
            return Ok(Arc::clone(c));
        }
        let client = Arc::new(Self::new()?);
        if let Ok(mut guard) = SHARED.lock() {
            *guard = Some(Arc::clone(&client));
        }
        Ok(client)
    }

    pub fn new() -> Result<Self, String> {
        unsafe {
            let session = Handle::new(WinHttpOpen(
                wide(AGENT).as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 8_000, 8_000, 15_000, 20_000);
            let all: u32 = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
            WinHttpSetOption(
                session.0,
                WINHTTP_OPTION_DECOMPRESSION,
                (&raw const all).cast(),
                4,
            );
            Ok(Self { session })
        }
    }

    pub fn get(&self, host: &str, path: &str) -> Result<Response, String> {
        self.send("GET", host, path, None, None, DEFAULT_MAX_BYTES)
    }

    pub fn get_limit(&self, host: &str, path: &str, max_bytes: usize) -> Result<Response, String> {
        self.send("GET", host, path, None, None, max_bytes)
    }

    pub fn get_auth(
        &self,
        host: &str,
        path: &str,
        session: Option<&str>,
    ) -> Result<Response, String> {
        self.send("GET", host, path, None, session, DEFAULT_MAX_BYTES)
    }

    pub fn post_json(&self, host: &str, path: &str, body: &str) -> Result<Response, String> {
        self.send("POST", host, path, Some(body), None, DEFAULT_MAX_BYTES)
    }

    pub fn post_json_auth(
        &self,
        host: &str,
        path: &str,
        body: &str,
        session: Option<&str>,
    ) -> Result<Response, String> {
        self.send("POST", host, path, Some(body), session, DEFAULT_MAX_BYTES)
    }

    fn send(
        &self,
        verb: &str,
        host: &str,
        path: &str,
        body: Option<&str>,
        session: Option<&str>,
        max_bytes: usize,
    ) -> Result<Response, String> {
        unsafe {
            let conn = Handle::new(WinHttpConnect(self.session.0, wide(host).as_ptr(), 443, 0))?;
            let req = Handle::new(WinHttpOpenRequest(
                conn.0,
                wide(verb).as_ptr(),
                wide(path).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            // Only send the session cookie to official pathofexile.com hosts,
            // keep WinHTTP from caching or mixing cookies on its own, and
            // disable automatic redirects on authenticated requests so the
            // session cookie can never be forwarded to another host.
            let token = session
                .filter(|t| crate::auth::is_poe_host(host) && crate::auth::is_valid_token(t));
            if crate::auth::is_poe_host(host) {
                let mut flags: u32 = WINHTTP_DISABLE_COOKIES;
                if token.is_some() {
                    flags |= WINHTTP_DISABLE_REDIRECTS;
                }
                WinHttpSetOption(
                    req.0,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&raw const flags).cast(),
                    4,
                );
            }
            let mut raw_head = if body.is_some() {
                "Accept: application/json\r\nContent-Type: application/json".to_owned()
            } else {
                "Accept: application/json".to_owned()
            };
            if let Some(t) = token {
                raw_head.push_str("\r\nCookie: POESESSID=");
                raw_head.push_str(t);
            }
            let head = wide(&raw_head);
            let data = body.unwrap_or_default().as_bytes();
            let len = data.len() as u32;
            let ptr = if data.is_empty() {
                null()
            } else {
                data.as_ptr().cast()
            };
            if WinHttpSendRequest(req.0, head.as_ptr(), u32::MAX, ptr, len, len, 0) == 0
                || WinHttpReceiveResponse(req.0, null_mut()) == 0
            {
                return Err(last_error());
            }
            let mut status = 0u32;
            let mut size = 4u32;
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut size,
                null_mut(),
            );
            let hdrs = headers(&req);
            if let Some(cl) = hdrs
                .get("content-length")
                .and_then(|v| v.parse::<u64>().ok())
                && cl > max_bytes as u64
            {
                return Err("ответ сервера слишком большой".into());
            }
            let mut out = Vec::new();
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 {
                    return Err(last_error());
                }
                if avail == 0 {
                    break;
                }
                let at = out.len();
                let next = at.checked_add(avail as usize);
                if next.is_none_or(|n| n > max_bytes) {
                    return Err("ответ сервера слишком большой".into());
                }
                out.resize(at + avail as usize, 0);
                let mut read = 0u32;
                if WinHttpReadData(req.0, out[at..].as_mut_ptr().cast(), avail, &mut read) == 0 {
                    return Err(last_error());
                }
                out.truncate(at + read as usize);
            }
            Ok(Response {
                status,
                headers: hdrs,
                body: out,
            })
        }
    }
}

unsafe fn headers(req: &Handle) -> HashMap<String, String> {
    let mut size = 0u32;
    unsafe {
        let what = WINHTTP_QUERY_RAW_HEADERS_CRLF;
        WinHttpQueryHeaders(req.0, what, null(), null_mut(), &mut size, null_mut());
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if WinHttpQueryHeaders(
            req.0,
            what,
            null(),
            buf.as_mut_ptr().cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return HashMap::new();
        }
        String::from_utf16_lossy(&buf[..size as usize / 2])
            .lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
            .collect()
    }
}

/// Percent-encodes one path segment or query value.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
