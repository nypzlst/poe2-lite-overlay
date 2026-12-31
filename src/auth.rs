//! Trade-site login via the system Microsoft Edge WebView2 Runtime and
//! encrypted local storage of the session token (`POESESSID`) via Windows DPAPI.
//!
//! No external crates and no bundled browser engine are required: the module
//! loads the system `EmbeddedBrowserWebView.dll` (or `WebView2Loader.dll`)
//! directly, opens a native login window on a dedicated STA thread, captures
//! `POESESSID` once the user finishes signing in on `pathofexile.com`, closes
//! the window, wipes the temporary browser profile, and stores only the
//! DPAPI-protected token in the local cache directory.

use std::cell::RefCell;
use std::ffi::{OsStr, c_void};
use std::fmt;
use std::fs;
use std::io;
use std::mem::{transmute, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    E_NOINTERFACE, HMODULE, HWND, LPARAM, LRESULT, LocalFree, RECT, S_OK, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, REG_SZ, RegCloseKey,
    RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, IDC_ARROW, IMAGE_ICON, KillTimer,
    LR_DEFAULTSIZE, LR_SHARED, LoadCursorW, LoadImageW, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage,
    WM_CLOSE, WM_DESTROY, WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::http::Client;
use crate::lang::Lang;
use crate::store;

/// Official Microsoft Evergreen WebView2 Runtime download page.
pub const RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

const FILE: &str = "trade-auth.bin";
const ENTROPY: &[u8] = b"poe2-lite-overlay-trade-auth-v1";
const PROFILE_PREFIX: &str = "webview2-login-";
const CLASS_NAME: &str = "Poe2LiteOverlayLogin";
const WINDOW_TITLE: &str = "Вход в аккаунт Path of Exile";
const TIMER_POLL: usize = 1;
const POLL_MS: u32 = 800;

static OPEN_WINDOW: AtomicIsize = AtomicIsize::new(0);
static PROFILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Session token wrapper that redacts debug output and wipes its bytes on drop.
pub struct Token(String);

impl Token {
    pub fn new(raw: String) -> Option<Self> {
        if is_valid_token(&raw) {
            Some(Self(raw))
        } else {
            let mut bad = raw;
            zeroize(unsafe { bad.as_bytes_mut() });
            None
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token([redacted])")
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        zeroize(unsafe { self.0.as_bytes_mut() });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginError {
    /// The user closed the login window before completing sign-in.
    Cancelled,
    /// Microsoft Edge WebView2 Runtime was not found on this PC.
    NoRuntime,
    /// Another error prevented the login window from starting.
    Failed(String),
}

// ---------------------------------------------------------------- validation

/// True when `host` is `pathofexile.com` or one of its subdomains.
pub fn is_poe_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('.').to_ascii_lowercase();
    h == "pathofexile.com" || h.ends_with(".pathofexile.com")
}

/// Checks that a captured `POESESSID` is safe for an HTTP `Cookie` header.
pub fn is_valid_token(s: &str) -> bool {
    let b = s.as_bytes();
    (16..=256).contains(&b.len())
        && b.iter()
            .all(|&c| (0x21..=0x7e).contains(&c) && c != b';' && c != b'"' && c != b'\\')
}

fn split_url(url: &str) -> Option<(&str, &str)> {
    // Only trust HTTPS pages when checking sign-in completion.
    let rest = url.strip_prefix("https://")?;
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    // Backslashes in the authority can be reinterpreted as path separators by
    // browsers (e.g. `https://evil.com\@pathofexile.com/`).
    if authority.contains('\\') {
        return None;
    }
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, h)| h)
        .split(':')
        .next()
        .unwrap_or("");
    (!host.is_empty()).then_some((host, path))
}

/// Domains allowed for top-level navigation inside the login window
/// (Path of Exile, supported OAuth providers, and anti-bot challenges).
fn host_matches(host: &str, domain: &str) -> bool {
    let h = host.trim().trim_start_matches('.').to_ascii_lowercase();
    h == domain || h.ends_with(&format!(".{domain}"))
}

pub fn is_allowed_login_url(url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    let Some((host, _)) = split_url(url) else {
        return false;
    };
    const ALLOWED: [&str; 17] = [
        "pathofexile.com",
        "poecdn.com",
        "steampowered.com",
        "steamcommunity.com",
        "steamstatic.com",
        "epicgames.com",
        "live.com",
        "microsoft.com",
        "microsoftonline.com",
        "xbox.com",
        "xboxlive.com",
        "playstation.com",
        "sonyentertainmentnetwork.com",
        "sony.com",
        "cloudflare.com",
        "hcaptcha.com",
        "recaptcha.net",
    ];
    ALLOWED.iter().any(|d| host_matches(host, d))
}

/// Safe `https://` URL check before handing off external links to the system browser.
fn is_safe_external_https(url: &str) -> bool {
    url.starts_with("https://")
        && url.len() <= 2048
        && url
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b) && !matches!(b, b'"' | b'\'' | b'<' | b'>' | b'\\'))
}

fn open_in_browser(url: &str) {
    if !is_safe_external_https(url) {
        return;
    }
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Paths where the user is still logging in, doing OAuth, or passing a check.
pub fn is_auth_or_challenge_path(url: &str) -> bool {
    let Some((host, path)) = split_url(url) else {
        return true;
    };
    if !is_poe_host(host) {
        return true;
    }
    let p = path
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .to_ascii_lowercase();
    p.starts_with("/login")
        || p.starts_with("/oauth")
        || p.starts_with("/authorize")
        || p.starts_with("/logout")
        || p.starts_with("/cdn-cgi")
        || p.starts_with("/account/create")
}

// ---------------------------------------------------------------- DPAPI storage

fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    let mut input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plain.len()).map_err(|_| io::Error::other("token too long"))?,
        pbData: plain.as_ptr().cast_mut(),
    };
    let mut entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &raw mut input,
            null(),
            &raw mut entropy,
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return Err(io::Error::last_os_error());
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let out = bytes.to_vec();
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(out)
}

fn zeroize(buf: &mut [u8]) {
    for b in buf {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

fn unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
    let mut input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(cipher.len()).ok()?,
        pbData: cipher.as_ptr().cast_mut(),
    };
    let mut entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &raw mut input,
            null_mut(),
            &raw mut entropy,
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let out = bytes.to_vec();
    zeroize(bytes);
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Some(out)
}

fn path_is_inside(child: &Path, parent: &Path) -> bool {
    let c: Vec<String> = child
        .components()
        .map(|x| x.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    let p: Vec<String> = parent
        .components()
        .map(|x| x.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    !p.is_empty() && c.len() >= p.len() && c[..p.len()] == p[..]
}

fn persist_allowed(cache: &Path, documents: Option<&Path>) -> bool {
    match documents {
        Some(docs) => !path_is_inside(cache, docs),
        None => true,
    }
}

/// True when `store::cache()` is outside the user's Documents folder
/// (avoiding OneDrive/cloud sync), or during tests in an isolated temp dir.
pub fn can_persist() -> bool {
    cfg!(test) || persist_allowed(store::cache(), crate::win::documents().as_deref())
}

fn auth_path() -> PathBuf {
    store::cache().join(FILE)
}

fn temp_profile_root() -> PathBuf {
    std::env::temp_dir().join("poe2-lite-overlay")
}

fn profile_root() -> PathBuf {
    if can_persist() {
        store::cache().clone()
    } else {
        temp_profile_root()
    }
}

/// Loads and decrypts the saved `POESESSID`, if any.
pub fn load() -> Option<Token> {
    if !can_persist() {
        return None;
    }
    let cipher = fs::read(auth_path()).ok()?;
    let mut plain = unprotect(&cipher)?;
    let raw = match String::from_utf8(std::mem::take(&mut plain)) {
        Ok(s) => s,
        Err(e) => {
            let mut bad = e.into_bytes();
            zeroize(&mut bad);
            return None;
        }
    };
    Token::new(raw)
}

/// Encrypts `token` with Windows DPAPI and writes it atomically to cache.
/// Returns `Ok(false)` when `%LOCALAPPDATA%` is unavailable (so nothing is ever
/// written into Documents/OneDrive; the session stays in memory only).
pub fn save(token: &Token) -> io::Result<bool> {
    if !can_persist() {
        return Ok(false);
    }
    let cipher = protect(token.as_str().as_bytes())?;
    let path = auth_path();
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, cipher)?;
    fs::rename(tmp, path)?;
    Ok(true)
}

/// Removes the saved session token and any leftover temporary WebView2 profiles.
pub fn clear() {
    if can_persist() {
        let _ = fs::remove_file(auth_path());
    }
    cleanup_stale_profiles();
}

/// Best-effort server-side `/logout` in the background so `POESESSID` is
/// invalidated on `pathofexile.com` as well as removed locally.
pub fn revoke_async(lang: Lang, token: Token) {
    thread::spawn(move || {
        if let Ok(http) = Client::new() {
            let _ = http.get_auth(lang.host(), "/logout", Some(token.as_str()));
        }
        drop(token);
    });
}

/// Deletes temporary WebView2 login folders left behind if a previous process
/// exited while Edge was still releasing handles.
pub fn cleanup_stale_profiles() {
    for root in [store::cache().clone(), temp_profile_root()] {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(PROFILE_PREFIX) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Closes the login window if one is currently open.
pub fn cancel_open_login() {
    let raw = OPEN_WINDOW.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
        }
    }
}

/// Brings an already-open login window back to the front.
pub fn focus_open_login() {
    let raw = OPEN_WINDOW.load(Ordering::Acquire);
    if raw != 0 {
        let hwnd = raw as HWND;
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
}

// ---------------------------------------------------------------- WebView2 COM

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {9E8F0CF8-E670-4B5E-B2BC-73E061E3184C}
const IID_CORE_WEBVIEW2_2: Guid = Guid {
    data1: 0x9E8F_0CF8,
    data2: 0xE670,
    data3: 0x4B5E,
    data4: [0xB2, 0xBC, 0x73, 0xE0, 0x61, 0xE3, 0x18, 0x4C],
};

// {4E8A3389-C9D8-4BD2-B6B5-124FEE6CC14D}
const IID_ENV_COMPLETED: Guid = Guid {
    data1: 0x4E8A_3389,
    data2: 0xC9D8,
    data3: 0x4BD2,
    data4: [0xB6, 0xB5, 0x12, 0x4F, 0xEE, 0x6C, 0xC1, 0x4D],
};

// {6C4819F3-C9B7-4260-8127-C9F5BDE7F68C}
const IID_CTRL_COMPLETED: Guid = Guid {
    data1: 0x6C48_19F3,
    data2: 0xC9B7,
    data3: 0x4260,
    data4: [0x81, 0x27, 0xC9, 0xF5, 0xBD, 0xE7, 0xF6, 0x8C],
};

// {9ADBE429-F36D-432B-9DDC-F8881FBD76E3}
const IID_NAV_STARTING: Guid = Guid {
    data1: 0x9ADB_E429,
    data2: 0xF36D,
    data3: 0x432B,
    data4: [0x9D, 0xDC, 0xF8, 0x88, 0x1F, 0xBD, 0x76, 0xE3],
};

// {D33A35BF-1C49-4F98-93AB-006E0533FE1C}
const IID_NAV_COMPLETED: Guid = Guid {
    data1: 0xD33A_35BF,
    data2: 0x1C49,
    data3: 0x4F98,
    data4: [0x93, 0xAB, 0x00, 0x6E, 0x05, 0x33, 0xFE, 0x1C],
};

// {D4C185FE-C81C-4989-97AF-2D3FA7AB5651}
const IID_NEW_WINDOW_REQUESTED: Guid = Guid {
    data1: 0xD4C1_85FE,
    data2: 0xC81C,
    data3: 0x4989,
    data4: [0x97, 0xAF, 0x2D, 0x3F, 0xA7, 0xAB, 0x56, 0x51],
};

// {5A4F5069-5C15-47C3-8646-F4DE1C116670}
const IID_GET_COOKIES_COMPLETED: Guid = Guid {
    data1: 0x5A4F_5069,
    data2: 0x5C15,
    data3: 0x47C3,
    data4: [0x86, 0x46, 0xF4, 0xDE, 0x1C, 0x11, 0x66, 0x70],
};

// {49511172-CC67-4BCA-9923-137112F4C4CC}
const IID_EXEC_SCRIPT_COMPLETED: Guid = Guid {
    data1: 0x4951_1172,
    data2: 0xCC67,
    data3: 0x4BCA,
    data4: [0x99, 0x23, 0x13, 0x71, 0x12, 0xF4, 0xC4, 0xCC],
};

// Vtable slot numbers verified directly against Microsoft.Web.WebView2 WebView2.h.
const SLOT_QI: usize = 0;
const SLOT_ADDREF: usize = 1;
const SLOT_RELEASE: usize = 2;

const ENV_CREATE_CONTROLLER: usize = 3;

const CTRL_PUT_IS_VISIBLE: usize = 4;
const CTRL_PUT_BOUNDS: usize = 6;
const CTRL_CLOSE: usize = 24;
const CTRL_GET_CORE_WEBVIEW2: usize = 25;

const WV_GET_SETTINGS: usize = 3;
const WV_GET_SOURCE: usize = 4;
const WV_NAVIGATE: usize = 5;
const WV_ADD_NAV_STARTING: usize = 7;
const WV_ADD_NAV_COMPLETED: usize = 15;
const WV_EXECUTE_SCRIPT: usize = 29;
const WV_ADD_NEW_WINDOW_REQUESTED: usize = 44;

const NAV_ARGS_GET_URI: usize = 3;
const NAV_ARGS_GET_IS_USER_INITIATED: usize = 4;
const NAV_ARGS_PUT_CANCEL: usize = 8;

const NEW_WIN_ARGS_GET_URI: usize = 3;
const NEW_WIN_ARGS_PUT_HANDLED: usize = 6;

const SETTINGS_PUT_WEB_MESSAGE: usize = 6;
const SETTINGS_PUT_DEVTOOLS: usize = 12;
const SETTINGS_PUT_HOST_OBJECTS: usize = 16;

const WV2_GET_COOKIE_MANAGER: usize = 66;

const CM_GET_COOKIES: usize = 5;
const CM_DELETE_ALL_COOKIES: usize = 10;

const CL_GET_COUNT: usize = 3;
const CL_GET_VALUE_AT_INDEX: usize = 4;

const COOKIE_GET_NAME: usize = 3;
const COOKIE_GET_VALUE: usize = 4;
const COOKIE_GET_DOMAIN: usize = 6;

type FarProc = unsafe extern "system" fn() -> isize;

#[inline]
unsafe fn vtable(obj: *mut c_void, slot: usize) -> *const c_void {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        *vt.add(slot)
    }
}

unsafe fn com_add_ref(obj: *mut c_void) {
    if !obj.is_null() {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 =
                transmute(vtable(obj, SLOT_ADDREF));
            f(obj);
        }
    }
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 =
                transmute(vtable(obj, SLOT_RELEASE));
            f(obj);
        }
    }
}

unsafe fn com_qi(obj: *mut c_void, iid: &Guid) -> Option<*mut c_void> {
    let mut out = null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
            transmute(vtable(obj, SLOT_QI));
        f(obj, iid, &raw mut out)
    };
    (hr >= 0 && !out.is_null()).then_some(out)
}

unsafe fn take_cotask_string(ptr: *mut u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr.cast());
        s
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

// ---------------------------------------------------------------- runtime loader

#[derive(Clone, Copy)]
struct WebViewLoader {
    create_env: unsafe extern "system" fn(bool, i32, *const u16, *mut c_void, *mut c_void) -> i32,
}

// Function pointers live in process-lifetime DLLs.
unsafe impl Send for WebViewLoader {}
unsafe impl Sync for WebViewLoader {}

impl WebViewLoader {
    fn load() -> Result<Self, LoginError> {
        static LOADER: Mutex<Option<WebViewLoader>> = Mutex::new(None);
        if let Ok(guard) = LOADER.lock()
            && let Some(loader) = *guard
        {
            return Ok(loader);
        }
        let loader = discover_loader()?;
        if let Ok(mut guard) = LOADER.lock() {
            *guard = Some(loader);
        }
        Ok(loader)
    }

    unsafe fn create_environment(self, user_data_folder: &[u16], handler: *mut c_void) -> i32 {
        unsafe { (self.create_env)(true, 0, user_data_folder.as_ptr(), null_mut(), handler) }
    }
}

fn discover_loader() -> Result<WebViewLoader, LoginError> {
    // Load Microsoft's WebView2 Runtime DLL strictly by absolute path (never a
    // relative `WebView2Loader.dll` from CWD/Downloads, preventing DLL hijacking).
    let dll = find_embedded_webview_dll().ok_or(LoginError::NoRuntime)?;
    let w = wide_os(dll.as_os_str());
    let hmod: HMODULE =
        unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if hmod.is_null() {
        return Err(LoginError::Failed(format!(
            "Не удалось загрузить WebView2 ({})",
            io::Error::last_os_error()
        )));
    }
    let proc = unsafe {
        GetProcAddress(
            hmod,
            c"CreateWebViewEnvironmentWithOptionsInternal"
                .as_ptr()
                .cast(),
        )
    };
    let Some(p) = proc else {
        return Err(LoginError::Failed(
            "Установленная версия WebView2 не поддерживается".into(),
        ));
    };
    let create_env = unsafe {
        transmute::<
            FarProc,
            unsafe extern "system" fn(bool, i32, *const u16, *mut c_void, *mut c_void) -> i32,
        >(p)
    };
    Ok(WebViewLoader { create_env })
}

fn embedded_dll_in(version_dir: &Path) -> PathBuf {
    version_dir
        .join("EBWebView")
        .join("x64")
        .join("EmbeddedBrowserWebView.dll")
}

fn reg_read_string(root: HKEY, subkey: &str, value: &str, wow64_32: bool) -> Option<String> {
    let mut key: HKEY = null_mut();
    let access = KEY_READ | if wow64_32 { KEY_WOW64_32KEY } else { 0 };
    let rc = unsafe { RegOpenKeyExW(root, wide(subkey).as_ptr(), 0, access, &raw mut key) };
    if rc != 0 || key.is_null() {
        return None;
    }
    let mut kind = 0u32;
    let mut bytes = 0u32;
    let wval = wide(value);
    let rc = unsafe {
        RegQueryValueExW(
            key,
            wval.as_ptr(),
            null_mut(),
            &raw mut kind,
            null_mut(),
            &raw mut bytes,
        )
    };
    if rc != 0 || kind != REG_SZ || bytes < 2 {
        unsafe { RegCloseKey(key) };
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let rc = unsafe {
        RegQueryValueExW(
            key,
            wval.as_ptr(),
            null_mut(),
            &raw mut kind,
            buf.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    unsafe { RegCloseKey(key) };
    if rc != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = std::ffi::OsString::from_wide(&buf[..len])
        .to_string_lossy()
        .into_owned();
    (!s.is_empty()).then_some(s)
}

fn find_embedded_webview_dll() -> Option<PathBuf> {
    const GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let state_key = format!("SOFTWARE\\Microsoft\\EdgeUpdate\\ClientState\\{GUID}");
    let client_key = format!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{GUID}");

    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for wow32 in [true, false] {
            if let Some(dir) = reg_read_string(root, &state_key, "EBWebView", wow32) {
                let dll = embedded_dll_in(Path::new(&dir));
                if dll.is_file() {
                    return Some(dll);
                }
            }
            if let (Some(loc), Some(pv)) = (
                reg_read_string(root, &client_key, "location", wow32),
                reg_read_string(root, &client_key, "pv", wow32),
            ) {
                let dll = embedded_dll_in(&Path::new(&loc).join(pv));
                if dll.is_file() {
                    return Some(dll);
                }
            }
        }
    }

    // Filesystem fallback if registry keys are restricted.
    let mut bases = vec![];
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(p) = std::env::var_os(var) {
            bases.push(
                PathBuf::from(p)
                    .join("Microsoft")
                    .join("EdgeWebView")
                    .join("Application"),
            );
        }
    }
    for base in bases {
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let dll = embedded_dll_in(&p);
                if !dll.is_file() {
                    return None;
                }
                let ver: Vec<u32> = e
                    .file_name()
                    .to_string_lossy()
                    .split('.')
                    .filter_map(|n| n.parse().ok())
                    .collect();
                Some((ver, dll))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, dll)) = versions.into_iter().next() {
            return Some(dll);
        }
    }
    None
}

// ---------------------------------------------------------------- generic COM handler

#[repr(C)]
struct HandlerVtbl<A, B> {
    qi: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    invoke: unsafe extern "system" fn(*mut c_void, A, B) -> i32,
}

type Callback<A, B> = RefCell<Option<Box<dyn FnMut(A, B) -> i32>>>;

#[repr(C)]
struct ComHandler<A, B> {
    vtbl: *const HandlerVtbl<A, B>,
    refs: AtomicU32,
    iid: Guid,
    callback: Callback<A, B>,
}

impl<A: 'static, B: 'static> ComHandler<A, B> {
    const VTBL: &'static HandlerVtbl<A, B> = &HandlerVtbl {
        qi: Self::qi,
        add_ref: Self::add_ref,
        release: Self::release,
        invoke: Self::invoke,
    };

    fn create(iid: Guid, f: impl FnMut(A, B) -> i32 + 'static) -> *mut c_void {
        let h = Box::new(Self {
            vtbl: Self::VTBL,
            refs: AtomicU32::new(1),
            iid,
            callback: RefCell::new(Some(Box::new(f))),
        });
        Box::into_raw(h).cast()
    }

    unsafe extern "system" fn qi(
        this: *mut c_void,
        riid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32 {
        if out.is_null() {
            return E_NOINTERFACE;
        }
        unsafe { *out = null_mut() };
        if riid.is_null() {
            return E_NOINTERFACE;
        }
        let me = unsafe { &*(this as *const Self) };
        let want = unsafe { *riid };
        if want == IID_IUNKNOWN || want == me.iid {
            me.refs.fetch_add(1, Ordering::Relaxed);
            unsafe { *out = this };
            S_OK
        } else {
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        let me = unsafe { &*(this as *const Self) };
        me.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        let me = unsafe { &*(this as *const Self) };
        let prev = me.refs.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            unsafe { drop(Box::from_raw(this as *mut Self)) };
            0
        } else {
            prev - 1
        }
    }

    unsafe extern "system" fn invoke(this: *mut c_void, a: A, b: B) -> i32 {
        let me = unsafe { &*(this as *const Self) };
        if let Ok(mut slot) = me.callback.try_borrow_mut()
            && let Some(cb) = slot.as_mut()
        {
            cb(a, b)
        } else {
            S_OK
        }
    }
}

// ---------------------------------------------------------------- login session state

struct LoginState {
    hwnd: HWND,
    start_url: String,
    env: *mut c_void,
    controller: *mut c_void,
    webview: *mut c_void,
    webview2: *mut c_void,
    cookie_manager: *mut c_void,
    checking: bool,
    closing: bool,
    result: Option<Result<Token, LoginError>>,
}

struct ComHandles {
    hwnd: HWND,
    cookie_manager: *mut c_void,
    webview2: *mut c_void,
    webview: *mut c_void,
    controller: *mut c_void,
    env: *mut c_void,
}

impl ComHandles {
    fn close_and_release(self) {
        if !self.hwnd.is_null() {
            unsafe {
                KillTimer(self.hwnd, TIMER_POLL);
            }
        }
        unsafe {
            // Purge cookies from WebView2's temporary profile before closing,
            // so POESESSID is removed even if Edge holds file locks briefly.
            if !self.cookie_manager.is_null() {
                let del_all: unsafe extern "system" fn(*mut c_void) -> i32 =
                    transmute(vtable(self.cookie_manager, CM_DELETE_ALL_COOKIES));
                del_all(self.cookie_manager);
            }
            if !self.controller.is_null() {
                let close: unsafe extern "system" fn(*mut c_void) -> i32 =
                    transmute(vtable(self.controller, CTRL_CLOSE));
                close(self.controller);
            }
            com_release(self.cookie_manager);
            com_release(self.webview2);
            com_release(self.webview);
            com_release(self.controller);
            com_release(self.env);
        }
    }
}

impl LoginState {
    fn resize(&self) {
        if self.controller.is_null() || self.hwnd.is_null() {
            return;
        }
        let mut rect: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(self.hwnd, &raw mut rect);
            let put_bounds: unsafe extern "system" fn(*mut c_void, RECT) -> i32 =
                transmute(vtable(self.controller, CTRL_PUT_BOUNDS));
            put_bounds(self.controller, rect);
        }
    }

    /// Detaches COM handles while holding the borrow so `Close()` / `Release()`
    /// can run after the `RefCell` borrow is released (re-entrancy safe).
    fn take_handles(&mut self) -> ComHandles {
        self.closing = true;
        ComHandles {
            hwnd: self.hwnd,
            cookie_manager: std::mem::replace(&mut self.cookie_manager, null_mut()),
            webview2: std::mem::replace(&mut self.webview2, null_mut()),
            webview: std::mem::replace(&mut self.webview, null_mut()),
            controller: std::mem::replace(&mut self.controller, null_mut()),
            env: std::mem::replace(&mut self.env, null_mut()),
        }
    }
}

fn current_source(webview: *mut c_void) -> Option<String> {
    if webview.is_null() {
        return None;
    }
    let mut ptr: *mut u16 = null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            transmute(vtable(webview, WV_GET_SOURCE));
        f(webview, &raw mut ptr)
    };
    if hr < 0 || ptr.is_null() {
        return None;
    }
    Some(unsafe { take_cotask_string(ptr) })
}

fn update_window_title(hwnd: HWND, url: &str) {
    if hwnd.is_null() {
        return;
    }
    let title = match split_url(url) {
        Some((host, _)) => format!("{WINDOW_TITLE} — {host}"),
        None => WINDOW_TITLE.to_owned(),
    };
    unsafe {
        SetWindowTextW(hwnd, wide(&title).as_ptr());
    }
}

fn check_login_progress(state: &Rc<RefCell<LoginState>>) {
    let (hwnd, webview) = {
        let Ok(mut s) = state.try_borrow_mut() else {
            return;
        };
        if s.closing || s.checking || s.webview.is_null() || s.cookie_manager.is_null() {
            return;
        }
        s.checking = true;
        (s.hwnd, s.webview)
    };

    let Some(url) = current_source(webview) else {
        if let Ok(mut s) = state.try_borrow_mut() {
            s.checking = false;
        }
        return;
    };
    update_window_title(hwnd, &url);

    if is_auth_or_challenge_path(&url) {
        if let Ok(mut s) = state.try_borrow_mut() {
            s.checking = false;
        }
        return;
    }

    let cookie_uri = split_url(&url)
        .map(|(host, _)| format!("https://{host}/"))
        .unwrap_or_else(|| "https://www.pathofexile.com/".into());

    // Never trust the URL alone: pathofexile.com sets a guest POESESSID on
    // initial visits and Cloudflare may serve challenges at any path. Confirm
    // the rendered DOM actually displays signed-in header controls (profile
    // link, logout control, or private messages) and no login/challenge form.
    let st = Rc::clone(state);
    let script = wide(
        "(() => { \
            if (document.readyState === 'loading') return false; \
            if (document.querySelector('#challenge-running, #challenge-form')) return false; \
            if (document.querySelector('input[type=\"password\"]')) return false; \
            return Boolean(document.querySelector(\
                '.loggedInStatus .profile-link, a[href*=\"logout\"], form[action*=\"logout\"], a[href*=\"/private-messages\"]'\
            )); \
        })()",
    );
    let handler =
        ComHandler::<i32, *const u16>::create(IID_EXEC_SCRIPT_COMPLETED, move |hr, res| {
            let logged_in = if hr >= 0 && !res.is_null() {
                let mut len = 0usize;
                unsafe {
                    while *res.add(len) != 0 {
                        len += 1;
                    }
                    let txt = String::from_utf16_lossy(std::slice::from_raw_parts(res, len));
                    txt.trim() == "true"
                }
            } else {
                false
            };
            if logged_in {
                let cm = {
                    let Ok(s) = st.try_borrow() else {
                        return S_OK;
                    };
                    if s.closing || s.cookie_manager.is_null() {
                        return S_OK;
                    }
                    s.cookie_manager
                };
                fetch_session_cookie(&st, cm, &cookie_uri);
            } else if let Ok(mut s) = st.try_borrow_mut() {
                s.checking = false;
            }
            S_OK
        });

    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void) -> i32 =
            transmute(vtable(webview, WV_EXECUTE_SCRIPT));
        let hr = f(webview, script.as_ptr(), handler);
        com_release(handler);
        hr
    };
    if hr < 0
        && let Ok(mut s) = state.try_borrow_mut()
    {
        s.checking = false;
    }
}

fn fetch_session_cookie(
    state: &Rc<RefCell<LoginState>>,
    cookie_manager: *mut c_void,
    cookie_uri: &str,
) {
    let st = Rc::clone(state);
    let handler =
        ComHandler::<i32, *mut c_void>::create(IID_GET_COOKIES_COMPLETED, move |hr, list| {
            let found = if hr >= 0 && !list.is_null() {
                extract_poesessid(list)
            } else {
                None
            };
            let Ok(mut s) = st.try_borrow_mut() else {
                return S_OK;
            };
            s.checking = false;
            if let Some(raw) = found
                && let Some(token) = Token::new(raw)
                && !s.closing
                && s.result.is_none()
            {
                s.result = Some(Ok(token));
                let hwnd = s.hwnd;
                drop(s);
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            S_OK
        });
    let uri = wide(cookie_uri);
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void) -> i32 =
            transmute(vtable(cookie_manager, CM_GET_COOKIES));
        let hr = f(cookie_manager, uri.as_ptr(), handler);
        com_release(handler);
        hr
    };
    if hr < 0
        && let Ok(mut s) = state.try_borrow_mut()
    {
        s.checking = false;
    }
}

fn extract_poesessid(list: *mut c_void) -> Option<String> {
    let mut count = 0u32;
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
            transmute(vtable(list, CL_GET_COUNT));
        f(list, &raw mut count)
    };
    if hr < 0 {
        return None;
    }
    for i in 0..count {
        let mut cookie: *mut c_void = null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                transmute(vtable(list, CL_GET_VALUE_AT_INDEX));
            f(list, i, &raw mut cookie)
        };
        if hr < 0 || cookie.is_null() {
            continue;
        }
        let found = unsafe { read_cookie_if_session(cookie) };
        unsafe { com_release(cookie) };
        if found.is_some() {
            return found;
        }
    }
    None
}

unsafe fn read_cookie_if_session(cookie: *mut c_void) -> Option<String> {
    let mut name_ptr: *mut u16 = null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            transmute(vtable(cookie, COOKIE_GET_NAME));
        f(cookie, &raw mut name_ptr)
    };
    if hr < 0 {
        return None;
    }
    let name = unsafe { take_cotask_string(name_ptr) };
    if name != "POESESSID" {
        return None;
    }

    let mut dom_ptr: *mut u16 = null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            transmute(vtable(cookie, COOKIE_GET_DOMAIN));
        f(cookie, &raw mut dom_ptr)
    };
    if hr < 0 {
        return None;
    }
    let domain = unsafe { take_cotask_string(dom_ptr) };
    if !is_poe_host(&domain) {
        return None;
    }

    let mut val_ptr: *mut u16 = null_mut();
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
            transmute(vtable(cookie, COOKIE_GET_VALUE));
        f(cookie, &raw mut val_ptr)
    };
    if hr < 0 {
        return None;
    }
    let val = unsafe { take_cotask_string(val_ptr) };
    is_valid_token(&val).then_some(val)
}

// ---------------------------------------------------------------- Win32 window

unsafe extern "system" fn login_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = unsafe {
        GetWindowLongPtrW(hwnd, -21 /* GWLP_USERDATA */)
    } as *const RefCell<LoginState>;
    if !ptr.is_null() {
        // Borrow via raw pointer without taking ownership (ownership stays in `login`).
        match msg {
            WM_SIZE => {
                if let Ok(s) = unsafe { (*ptr).try_borrow() } {
                    s.resize();
                }
                return 0;
            }
            WM_TIMER if w == TIMER_POLL => {
                // Reconstruct a temporary Rc clone safely via `Rc::increment_strong_count`.
                let rc = unsafe {
                    Rc::increment_strong_count(ptr);
                    Rc::from_raw(ptr)
                };
                check_login_progress(&rc);
                return 0;
            }
            WM_CLOSE => {
                let handles = unsafe { (*ptr).try_borrow_mut() }
                    .ok()
                    .map(|mut s| s.take_handles());
                if let Some(h) = handles {
                    h.close_and_release();
                }
                unsafe {
                    DestroyWindow(hwnd);
                }
                return 0;
            }
            WM_DESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, -21, 0);
                    PostQuitMessage(0);
                }
                return 0;
            }
            _ => {}
        }
    } else if msg == WM_DESTROY {
        unsafe {
            PostQuitMessage(0);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn create_login_window() -> Result<HWND, LoginError> {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide(CLASS_NAME);
        let icon = LoadImageW(
            hinst,
            std::ptr::without_provenance::<u16>(1),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        );
        let wc = WNDCLASSW {
            lpfnWndProc: Some(login_wndproc),
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&raw const wc);

        let w = 960;
        let h = 760;
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let x = if sw > w { (sw - w) / 2 } else { CW_USEDEFAULT };
        let y = if sh > h { (sh - h) / 2 } else { CW_USEDEFAULT };

        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide(WINDOW_TITLE).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return Err(LoginError::Failed(format!(
                "Не удалось открыть окно входа ({})",
                io::Error::last_os_error()
            )));
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        Ok(hwnd)
    }
}

/// Opens a native WebView2 window on the official Path of Exile sign-in page,
/// waits until sign-in completes, extracts `POESESSID`, closes the window, and
/// wipes the temporary browser profile.
///
/// Must be called on a dedicated worker thread (runs its own STA message loop).
pub fn login(lang: Lang) -> Result<Token, LoginError> {
    let loader = WebViewLoader::load()?;
    let host = lang.host();
    let start_url = format!("https://{host}/login");

    let seq = PROFILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let profile_dir = profile_root().join(format!("{PROFILE_PREFIX}{}-{seq}", std::process::id()));
    let _ = fs::create_dir_all(&profile_dir);

    let hr = unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) };
    if hr < 0 {
        let _ = fs::remove_dir_all(&profile_dir);
        return Err(LoginError::Failed(format!("COM init error 0x{hr:08X}")));
    }

    let result = run_login_loop(loader, &profile_dir, start_url);

    unsafe { CoUninitialize() };

    // Wait briefly for msedgewebview2.exe to release locks, then wipe profile.
    for _ in 0..15 {
        if !profile_dir.exists() || fs::remove_dir_all(&profile_dir).is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    result
}

fn run_login_loop(
    loader: WebViewLoader,
    profile_dir: &Path,
    start_url: String,
) -> Result<Token, LoginError> {
    let hwnd = create_login_window()?;
    OPEN_WINDOW.store(hwnd as isize, Ordering::Release);

    let state = Rc::new(RefCell::new(LoginState {
        hwnd,
        start_url,
        env: null_mut(),
        controller: null_mut(),
        webview: null_mut(),
        webview2: null_mut(),
        cookie_manager: null_mut(),
        checking: false,
        closing: false,
        result: None,
    }));

    unsafe {
        SetWindowLongPtrW(
            hwnd,
            -21, /* GWLP_USERDATA */
            Rc::as_ptr(&state) as isize,
        );
    }

    // Start async WebView2 environment creation.
    let st_env = Rc::clone(&state);
    let env_handler = ComHandler::<i32, *mut c_void>::create(IID_ENV_COMPLETED, move |hr, env| {
        if hr < 0 || env.is_null() {
            if let Ok(mut s) = st_env.try_borrow_mut() {
                s.result = Some(Err(LoginError::Failed(format!(
                    "WebView2 не запустился (0x{hr:08X})"
                ))));
                let hwnd = s.hwnd;
                drop(s);
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            }
            return S_OK;
        }
        let hwnd = {
            let Ok(mut s) = st_env.try_borrow_mut() else {
                return S_OK;
            };
            if s.closing {
                return S_OK;
            }
            unsafe { com_add_ref(env) };
            s.env = env;
            s.hwnd
        };

        let st_ctrl = Rc::clone(&st_env);
        let ctrl_handler =
            ComHandler::<i32, *mut c_void>::create(IID_CTRL_COMPLETED, move |hr, ctrl| {
                if hr < 0 || ctrl.is_null() {
                    if let Ok(mut s) = st_ctrl.try_borrow_mut() {
                        s.result = Some(Err(LoginError::Failed(format!(
                            "Не удалось создать окно браузера (0x{hr:08X})"
                        ))));
                        let hwnd = s.hwnd;
                        drop(s);
                        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                    }
                    return S_OK;
                }
                if let Err(e) = attach_controller(&st_ctrl, ctrl)
                    && let Ok(mut s) = st_ctrl.try_borrow_mut()
                {
                    s.result = Some(Err(e));
                    let hwnd = s.hwnd;
                    drop(s);
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                S_OK
            });

        let hr = unsafe {
            let create_ctrl: unsafe extern "system" fn(*mut c_void, HWND, *mut c_void) -> i32 =
                transmute(vtable(env, ENV_CREATE_CONTROLLER));
            let hr = create_ctrl(env, hwnd, ctrl_handler);
            com_release(ctrl_handler);
            hr
        };
        if hr < 0 {
            if let Ok(mut s) = st_env.try_borrow_mut() {
                s.result = Some(Err(LoginError::Failed(format!(
                    "CreateCoreWebView2Controller: 0x{hr:08X}"
                ))));
            }
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        S_OK
    });

    let udf = wide_os(profile_dir.as_os_str());
    let hr = unsafe {
        let hr = loader.create_environment(&udf, env_handler);
        com_release(env_handler);
        hr
    };
    if hr < 0 {
        state.borrow_mut().result = Some(Err(LoginError::Failed(format!(
            "Не удалось инициализировать WebView2 (0x{hr:08X})"
        ))));
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }

    let mut msg: MSG = unsafe { zeroed() };
    while unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }

    let _ = OPEN_WINDOW.compare_exchange(hwnd as isize, 0, Ordering::AcqRel, Ordering::Acquire);
    let handles = state.borrow_mut().take_handles();
    handles.close_and_release();
    state
        .borrow_mut()
        .result
        .take()
        .unwrap_or(Err(LoginError::Cancelled))
}

fn attach_controller(state: &Rc<RefCell<LoginState>>, ctrl: *mut c_void) -> Result<(), LoginError> {
    let (hwnd, start_url) = {
        let mut s = state.borrow_mut();
        if s.closing {
            return Ok(());
        }
        unsafe { com_add_ref(ctrl) };
        s.controller = ctrl;
        (s.hwnd, s.start_url.clone())
    };

    let mut webview: *mut c_void = null_mut();
    let hr = unsafe {
        let get_wv: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            transmute(vtable(ctrl, CTRL_GET_CORE_WEBVIEW2));
        get_wv(ctrl, &raw mut webview)
    };
    if hr < 0 || webview.is_null() {
        return Err(LoginError::Failed(format!("get_CoreWebView2: 0x{hr:08X}")));
    }

    let webview2 = unsafe { com_qi(webview, &IID_CORE_WEBVIEW2_2) }.ok_or_else(|| {
        unsafe { com_release(webview) };
        LoginError::Failed("WebView2 не поддерживает ICoreWebView2_2".into())
    })?;

    let mut cookie_manager: *mut c_void = null_mut();
    let hr = unsafe {
        let get_cm: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            transmute(vtable(webview2, WV2_GET_COOKIE_MANAGER));
        get_cm(webview2, &raw mut cookie_manager)
    };
    if hr < 0 || cookie_manager.is_null() {
        unsafe {
            com_release(webview2);
            com_release(webview);
        }
        return Err(LoginError::Failed(format!("get_CookieManager: 0x{hr:08X}")));
    }

    {
        let mut s = state.borrow_mut();
        s.webview = webview;
        s.webview2 = webview2;
        s.cookie_manager = cookie_manager;
        s.resize();
    }

    unsafe {
        // Minimize WebView2 surface: no host COM objects, no web messages, no DevTools.
        let mut settings: *mut c_void = null_mut();
        let get_settings: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            transmute(vtable(webview, WV_GET_SETTINGS));
        if get_settings(webview, &raw mut settings) >= 0 && !settings.is_null() {
            for slot in [
                SETTINGS_PUT_WEB_MESSAGE,
                SETTINGS_PUT_DEVTOOLS,
                SETTINGS_PUT_HOST_OBJECTS,
            ] {
                let put: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
                    transmute(vtable(settings, slot));
                put(settings, 0);
            }
            com_release(settings);
        }

        let put_vis: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
            transmute(vtable(ctrl, CTRL_PUT_IS_VISIBLE));
        put_vis(ctrl, 1);
    }

    // Restrict top-level navigation to official sign-in / OAuth domains and
    // show the active host in the window title bar.
    let st_start = Rc::clone(state);
    let nav_start_handler =
        ComHandler::<*mut c_void, *mut c_void>::create(IID_NAV_STARTING, move |_, args| {
            if args.is_null() {
                return S_OK;
            }
            let mut uri_ptr: *mut u16 = null_mut();
            let hr = unsafe {
                let get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                    transmute(vtable(args, NAV_ARGS_GET_URI));
                get_uri(args, &raw mut uri_ptr)
            };
            if hr < 0 || uri_ptr.is_null() {
                return S_OK;
            }
            let uri = unsafe { take_cotask_string(uri_ptr) };
            if is_allowed_login_url(&uri) {
                if let Ok(s) = st_start.try_borrow() {
                    update_window_title(s.hwnd, &uri);
                }
            } else {
                unsafe {
                    let put_cancel: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
                        transmute(vtable(args, NAV_ARGS_PUT_CANCEL));
                    put_cancel(args, 1);
                    let mut user_init = 0i32;
                    let get_user: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                        transmute(vtable(args, NAV_ARGS_GET_IS_USER_INITIATED));
                    if get_user(args, &raw mut user_init) >= 0 && user_init != 0 {
                        open_in_browser(&uri);
                    }
                }
            }
            S_OK
        });

    // Keep popups controlled: allowed login URLs navigate inside this window,
    // while unrelated external links open in the user's normal browser.
    let st_popup = Rc::clone(state);
    let popup_handler =
        ComHandler::<*mut c_void, *mut c_void>::create(IID_NEW_WINDOW_REQUESTED, move |_, args| {
            if args.is_null() {
                return S_OK;
            }
            let mut uri_ptr: *mut u16 = null_mut();
            let hr = unsafe {
                let get_uri: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                    transmute(vtable(args, NEW_WIN_ARGS_GET_URI));
                get_uri(args, &raw mut uri_ptr)
            };
            unsafe {
                let put_handled: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
                    transmute(vtable(args, NEW_WIN_ARGS_PUT_HANDLED));
                put_handled(args, 1);
            }
            if hr < 0 || uri_ptr.is_null() {
                return S_OK;
            }
            let uri = unsafe { take_cotask_string(uri_ptr) };
            if is_allowed_login_url(&uri) {
                let wv = st_popup.try_borrow().map_or(null_mut(), |s| s.webview);
                if !wv.is_null() {
                    unsafe {
                        let nav: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
                            transmute(vtable(wv, WV_NAVIGATE));
                        nav(wv, wide(&uri).as_ptr());
                    }
                }
            } else {
                open_in_browser(&uri);
            }
            S_OK
        });

    // Listen to navigation completion to detect post-login redirect immediately.
    let st_nav = Rc::clone(state);
    let nav_handler =
        ComHandler::<*mut c_void, *mut c_void>::create(IID_NAV_COMPLETED, move |_, _| {
            check_login_progress(&st_nav);
            S_OK
        });
    let mut token = 0i64;
    unsafe {
        let add_start: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32 =
            transmute(vtable(webview, WV_ADD_NAV_STARTING));
        add_start(webview, nav_start_handler, &raw mut token);
        com_release(nav_start_handler);

        let add_popup: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32 =
            transmute(vtable(webview, WV_ADD_NEW_WINDOW_REQUESTED));
        add_popup(webview, popup_handler, &raw mut token);
        com_release(popup_handler);

        let add_nav: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32 =
            transmute(vtable(webview, WV_ADD_NAV_COMPLETED));
        add_nav(webview, nav_handler, &raw mut token);
        com_release(nav_handler);
    }

    // Also poll gently in case the login page finishes via client-side routing.
    unsafe {
        SetTimer(hwnd, TIMER_POLL, POLL_MS, None);
        let nav: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
            transmute(vtable(webview, WV_NAVIGATE));
        nav(webview, wide(&start_url).as_ptr());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_encrypts_and_restores() {
        let secret = "0123456789abcdef0123456789abcdef";
        let cipher = protect(secret.as_bytes()).expect("CryptProtectData");
        assert_ne!(cipher, secret.as_bytes());
        assert!(
            !cipher.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "ciphertext must not contain plaintext token"
        );
        let restored = unprotect(&cipher).expect("CryptUnprotectData");
        assert_eq!(restored, secret.as_bytes());
    }

    #[test]
    fn save_load_clear_roundtrip() {
        clear();
        assert!(load().is_none());
        let raw = "abcdef0123456789abcdef0123456789";
        let token = Token::new(raw.into()).expect("valid token");
        assert_eq!(format!("{token:?}"), "Token([redacted])");
        assert!(save(&token).expect("save"));
        assert_eq!(load().as_ref().map(Token::as_str), Some(raw));
        clear();
        assert!(load().is_none());

        assert!(persist_allowed(
            Path::new("C:\\Users\\a\\AppData\\Local\\poe2-lite-overlay"),
            Some(Path::new("C:\\Users\\a\\Documents"))
        ));
        assert!(!persist_allowed(
            Path::new("C:\\Users\\a\\Documents\\poe2-lite-overlay"),
            Some(Path::new("C:\\Users\\a\\Documents"))
        ));
        // Case-insensitive match and sibling-prefix non-collision on Windows.
        assert!(!persist_allowed(
            Path::new("c:\\users\\a\\documents\\poe2-lite-overlay"),
            Some(Path::new("C:\\Users\\a\\Documents"))
        ));
        assert!(persist_allowed(
            Path::new("C:\\Users\\a\\Documents2\\poe2-lite-overlay"),
            Some(Path::new("C:\\Users\\a\\Documents"))
        ));
    }

    #[test]
    fn allowed_login_urls_restrict_to_sign_in_domains() {
        assert!(is_allowed_login_url("about:blank"));
        assert!(is_allowed_login_url("https://ru.pathofexile.com/login"));
        assert!(is_allowed_login_url(
            "https://steamcommunity.com/openid/login"
        ));
        assert!(is_allowed_login_url("https://store.steampowered.com/login"));
        assert!(is_allowed_login_url("https://www.epicgames.com/id/login"));
        assert!(is_allowed_login_url("https://login.live.com/oauth20"));
        assert!(is_allowed_login_url(
            "https://challenges.cloudflare.com/turnstile"
        ));

        assert!(!is_allowed_login_url("http://ru.pathofexile.com/login"));
        assert!(!is_allowed_login_url("https://evil.example.com/login"));
        assert!(!is_allowed_login_url("https://evilpathofexile.com/login"));
        assert!(!is_allowed_login_url(
            "https://evil.com\\@pathofexile.com/login"
        ));
        assert!(!is_allowed_login_url("file:///C:/Windows/win.ini"));
        assert!(!is_allowed_login_url("javascript:alert(1)"));
    }

    #[test]
    fn token_validation_rejects_bad_values() {
        assert!(is_valid_token("0123456789abcdef0123456789abcdef"));
        assert!(!is_valid_token(""));
        assert!(!is_valid_token("short"));
        assert!(!is_valid_token("0123456789abcdef; evil=1"));
        assert!(!is_valid_token("0123456789abcdef\r\nX-Test: 1"));
        assert!(!is_valid_token("0123456789abcdef with space"));
    }

    #[test]
    fn url_classification_handles_login_and_account_pages() {
        assert!(is_poe_host("ru.pathofexile.com"));
        assert!(is_poe_host(".pathofexile.com"));
        assert!(is_poe_host("www.pathofexile.com"));
        assert!(!is_poe_host("evilpathofexile.com"));
        assert!(!is_poe_host("poe.ninja"));

        assert!(is_auth_or_challenge_path(
            "https://ru.pathofexile.com/login"
        ));
        assert!(is_auth_or_challenge_path(
            "https://ru.pathofexile.com/oauth/steam/callback"
        ));
        assert!(is_auth_or_challenge_path(
            "https://steamcommunity.com/openid/login"
        ));
        assert!(is_auth_or_challenge_path(
            "https://ru.pathofexile.com/cdn-cgi/challenge-platform"
        ));
        assert!(is_auth_or_challenge_path(
            "http://ru.pathofexile.com/trade2/search/poe2"
        ));
        assert!(!is_auth_or_challenge_path("https://ru.pathofexile.com/"));
        assert!(!is_auth_or_challenge_path(
            "https://ru.pathofexile.com/trade2/search/poe2"
        ));
    }

    /// Live smoke test against the real Windows Edge WebView2 Runtime on this
    /// machine: verifies loader, COM environment/controller, x64 RECT ABI,
    /// `ICoreWebView2_2::get_CookieManager`, `GetCookies`, `ExecuteScript`,
    /// clean close, and temp profile removal.
    #[test]
    #[ignore]
    fn live_webview2_smoke_test() {
        let loader = WebViewLoader::load().expect("WebView2 runtime must be available");
        let profile = std::env::temp_dir().join(format!("poe2lo-wv2-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&profile);
        fs::create_dir_all(&profile).unwrap();

        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) };
        assert!(hr >= 0, "CoInitializeEx failed: 0x{hr:08X}");

        let hwnd = create_login_window().expect("window");
        let state = Rc::new(RefCell::new(LoginState {
            hwnd,
            start_url: "about:blank".into(),
            env: null_mut(),
            controller: null_mut(),
            webview: null_mut(),
            webview2: null_mut(),
            cookie_manager: null_mut(),
            checking: false,
            closing: false,
            result: None,
        }));
        unsafe {
            SetWindowLongPtrW(hwnd, -21, Rc::as_ptr(&state) as isize);
        }

        let st = Rc::clone(&state);
        let env_handler =
            ComHandler::<i32, *mut c_void>::create(IID_ENV_COMPLETED, move |hr, env| {
                assert!(hr >= 0 && !env.is_null(), "env failed: 0x{hr:08X}");
                unsafe { com_add_ref(env) };
                st.borrow_mut().env = env;
                let st2 = Rc::clone(&st);
                let ctrl_handler =
                    ComHandler::<i32, *mut c_void>::create(IID_CTRL_COMPLETED, move |hr, ctrl| {
                        assert!(hr >= 0 && !ctrl.is_null(), "ctrl failed: 0x{hr:08X}");
                        attach_controller(&st2, ctrl).expect("attach_controller");
                        // Verify put_Bounds / get_Bounds x64 RECT ABI.
                        let mut bounds: RECT = unsafe { zeroed() };
                        unsafe {
                            let get_bounds: unsafe extern "system" fn(
                                *mut c_void,
                                *mut RECT,
                            )
                                -> i32 = transmute(vtable(ctrl, 5 /* get_Bounds */));
                            assert!(get_bounds(ctrl, &raw mut bounds) >= 0);
                        }
                        assert!(
                            bounds.right > 0 && bounds.bottom > 0,
                            "bounds=({}, {}, {}, {})",
                            bounds.left,
                            bounds.top,
                            bounds.right,
                            bounds.bottom
                        );

                        // Test ExecuteScript, CreateCookie + AddOrUpdateCookie + GetCookies("") + extract_poesessid!
                        let (wv, cm) = {
                            let s = st2.borrow();
                            (s.webview, s.cookie_manager)
                        };
                        let synthetic = "0123456789abcdef0123456789abcdef";
                        let mut ck: *mut c_void = null_mut();
                        unsafe {
                            let create_ck: unsafe extern "system" fn(
                                *mut c_void,
                                *const u16,
                                *const u16,
                                *const u16,
                                *const u16,
                                *mut *mut c_void,
                            )
                                -> i32 = transmute(vtable(cm, 3 /* CreateCookie */));
                            let add_ck: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
                                transmute(vtable(cm, 6 /* AddOrUpdateCookie */));
                            assert!(
                                create_ck(
                                    cm,
                                    wide("POESESSID").as_ptr(),
                                    wide(synthetic).as_ptr(),
                                    wide(".pathofexile.com").as_ptr(),
                                    wide("/").as_ptr(),
                                    &raw mut ck,
                                ) >= 0
                            );
                            assert!(!ck.is_null());
                            assert!(add_ck(cm, ck) >= 0);
                            com_release(ck);
                        }
                        let st3 = Rc::clone(&st2);
                        let sc_handler = ComHandler::<i32, *const u16>::create(
                            IID_EXEC_SCRIPT_COMPLETED,
                            move |hr, res| {
                                assert!(hr >= 0 && !res.is_null(), "script hr=0x{hr:08X}");
                                let mut len = 0;
                                unsafe {
                                    while *res.add(len) != 0 {
                                        len += 1;
                                    }
                                }
                                let out = String::from_utf16_lossy(unsafe {
                                    std::slice::from_raw_parts(res, len)
                                });
                                assert_eq!(out, "2");
                                let st4 = Rc::clone(&st3);
                                let ck_handler = ComHandler::<i32, *mut c_void>::create(
                                    IID_GET_COOKIES_COMPLETED,
                                    move |hr, list| {
                                        assert!(
                                            hr >= 0 && !list.is_null(),
                                            "cookies hr=0x{hr:08X}"
                                        );
                                        let got = extract_poesessid(list);
                                        assert_eq!(got.as_deref(), Some(synthetic));
                                        st4.borrow_mut().result =
                                            Some(Ok(Token::new(synthetic.into()).unwrap()));
                                        let hwnd = st4.borrow().hwnd;
                                        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                                        S_OK
                                    },
                                );
                                let uri = wide("https://www.pathofexile.com/");
                                unsafe {
                                    let get_ck: unsafe extern "system" fn(
                                        *mut c_void,
                                        *const u16,
                                        *mut c_void,
                                    )
                                        -> i32 = transmute(vtable(cm, CM_GET_COOKIES));
                                    assert!(get_ck(cm, uri.as_ptr(), ck_handler) >= 0);
                                    com_release(ck_handler);
                                }
                                S_OK
                            },
                        );
                        let js = wide("1 + 1");
                        unsafe {
                            let exec: unsafe extern "system" fn(
                                *mut c_void,
                                *const u16,
                                *mut c_void,
                            )
                                -> i32 = transmute(vtable(wv, WV_EXECUTE_SCRIPT));
                            assert!(exec(wv, js.as_ptr(), sc_handler) >= 0);
                            com_release(sc_handler);
                        }
                        S_OK
                    });
                unsafe {
                    let create_ctrl: unsafe extern "system" fn(
                        *mut c_void,
                        HWND,
                        *mut c_void,
                    ) -> i32 = transmute(vtable(env, ENV_CREATE_CONTROLLER));
                    assert!(create_ctrl(env, hwnd, ctrl_handler) >= 0);
                    com_release(ctrl_handler);
                }
                S_OK
            });

        let udf = wide_os(profile.as_os_str());
        unsafe {
            assert!(loader.create_environment(&udf, env_handler) >= 0);
            com_release(env_handler);
        }

        let mut msg: MSG = unsafe { zeroed() };
        while unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
        }

        let handles = state.borrow_mut().take_handles();
        handles.close_and_release();
        unsafe { CoUninitialize() };
        for _ in 0..20 {
            if !profile.exists() || fs::remove_dir_all(&profile).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(
            state
                .borrow_mut()
                .result
                .take()
                .and_then(Result::ok)
                .map(|t| t.as_str().to_owned()),
            Some("0123456789abcdef0123456789abcdef".to_owned())
        );
        assert!(!profile.exists(), "temp WebView2 profile must be removed");
    }
}
