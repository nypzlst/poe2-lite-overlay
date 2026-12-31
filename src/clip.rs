//! Windows clipboard snapshot, restoration and Clipboard History (`Win+V`)
//! cleanup.
//!
//! When asking the game for an item (`Ctrl+C`), the game overwrites the active
//! clipboard and Windows' Clipboard History service (`cbdhsvc`) may record that
//! item. This module restores whatever the player had before (or clears the
//! clipboard if it was empty), marks internal clipboard writes so they never
//! enter Clipboard History or Cloud Clipboard, and removes specifically the
//! searched item text from Windows Clipboard History via WinRT.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::core::GUID;

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

/// Clipboard text of an item never comes near this (64K UTF-16 code units).
const MAX_CLIP: usize = 64 * 1024;
/// Upper bound on total bytes copied from the clipboard for a backup snapshot.
const MAX_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn registered(slot: &'static OnceLock<u32>, name: &str) -> u32 {
    *slot.get_or_init(|| unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) })
}

fn fmt_exclude() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "ExcludeClipboardContentFromMonitorProcessing")
}

fn fmt_no_history() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "CanIncludeInClipboardHistory")
}

fn fmt_no_cloud() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "CanUploadToCloudClipboard")
}

fn fmt_html() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "HTML Format")
}

fn fmt_rtf() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "Rich Text Format")
}

fn fmt_png() -> u32 {
    static F: OnceLock<u32> = OnceLock::new();
    registered(&F, "PNG")
}

fn open(hwnd: HWND) -> bool {
    // The game may still hold the clipboard briefly after announcing a change.
    (0..10).any(|_| {
        let ok = unsafe { OpenClipboard(hwnd) } != 0;
        if !ok {
            std::thread::sleep(Duration::from_millis(5));
        }
        ok
    })
}

/// Reads `CF_UNICODETEXT` while the caller already holds `OpenClipboard`.
unsafe fn read_text_open() -> Option<String> {
    unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            return None;
        }
        let p: *const u16 = GlobalLock(h).cast();
        if p.is_null() {
            return None;
        }
        let max = (GlobalSize(h) / 2).min(MAX_CLIP);
        let s = std::slice::from_raw_parts(p, max);
        let end = s.iter().position(|c| *c == 0).unwrap_or(max);
        let text = String::from_utf16_lossy(&s[..end]);
        GlobalUnlock(h);
        Some(text)
    }
}

/// Writes raw bytes for `format` while the caller already holds `OpenClipboard`.
unsafe fn put_bytes_open(format: u32, bytes: &[u8]) {
    if format == 0 || bytes.is_empty() {
        return;
    }
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if h.is_null() {
            return;
        }
        let p: *mut u8 = GlobalLock(h).cast();
        if p.is_null() {
            GlobalFree(h);
            return;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(h);
        if SetClipboardData(format, h).is_null() {
            GlobalFree(h);
        }
    }
}

unsafe fn put_text_open(text: &str) {
    let data = wide(text);
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2) };
    unsafe { put_bytes_open(CF_UNICODETEXT, bytes) };
}

/// Tells Windows Clipboard History and Cloud Clipboard to ignore this write.
unsafe fn put_private_flags_open() {
    let zero = 0u32.to_ne_bytes();
    unsafe {
        put_bytes_open(fmt_exclude(), &zero);
        put_bytes_open(fmt_no_history(), &zero);
        put_bytes_open(fmt_no_cloud(), &zero);
    }
}

/// Reads plain text from the Windows clipboard.
pub fn text(hwnd: HWND) -> Option<String> {
    if !open(hwnd) {
        return None;
    }
    unsafe {
        let t = read_text_open();
        CloseClipboard();
        t
    }
}

/// Writes user-requested text to the clipboard (normal copy, visible in Win+V).
pub fn set_text(hwnd: HWND, text: &str) {
    if !open(hwnd) {
        return;
    }
    unsafe {
        EmptyClipboard();
        put_text_open(text);
        CloseClipboard();
    }
}

/// Writes temporary internal text to the clipboard without adding it to Win+V.
pub fn set_private_text(hwnd: HWND, text: &str) {
    if !open(hwnd) {
        return;
    }
    unsafe {
        EmptyClipboard();
        put_text_open(text);
        put_private_flags_open();
        CloseClipboard();
    }
}

/// Saved clipboard contents taken before an internal copy operation.
#[derive(Clone, Default)]
pub struct Snapshot {
    entries: Vec<(u32, Vec<u8>)>,
    text: Option<String>,
}

impl Snapshot {
    /// Captures safe `HGLOBAL`-backed clipboard formats currently present.
    pub fn capture(hwnd: HWND) -> Self {
        if !open(hwnd) {
            return Self::default();
        }
        let formats = [
            CF_UNICODETEXT,
            CF_HDROP,
            CF_DIBV5,
            CF_DIB,
            fmt_png(),
            fmt_html(),
            fmt_rtf(),
        ];
        let mut entries = Vec::new();
        let mut total = 0usize;
        let text = unsafe { read_text_open() };
        unsafe {
            for fmt in formats {
                if fmt == 0 || IsClipboardFormatAvailable(fmt) == 0 {
                    continue;
                }
                let h = GetClipboardData(fmt);
                if h.is_null() {
                    continue;
                }
                let size = GlobalSize(h);
                if size == 0 || total.saturating_add(size) > MAX_SNAPSHOT_BYTES {
                    continue;
                }
                let p: *const u8 = GlobalLock(h).cast();
                if p.is_null() {
                    continue;
                }
                entries.push((fmt, std::slice::from_raw_parts(p, size).to_vec()));
                total += size;
                GlobalUnlock(h);
            }
            CloseClipboard();
        }
        Self { entries, text }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    unsafe fn restore_open(&self) {
        unsafe {
            EmptyClipboard();
            if !self.entries.is_empty() {
                for (fmt, bytes) in &self.entries {
                    put_bytes_open(*fmt, bytes);
                }
                put_private_flags_open();
            }
        }
    }

    /// Restores this snapshot only if the clipboard still holds `expected`.
    /// If the snapshot is empty, clears the clipboard instead.
    pub fn restore_if_text(&self, hwnd: HWND, expected: &str) {
        if !open(hwnd) {
            return;
        }
        unsafe {
            if read_text_open()
                .is_some_and(|cur| normalize_lines(&cur) == normalize_lines(expected))
            {
                if should_restore(self.text.as_deref(), expected, !self.entries.is_empty()) {
                    self.restore_open();
                } else {
                    EmptyClipboard();
                }
            }
            CloseClipboard();
        }
    }
}

/// Normalizes CRLF/CR line endings to LF for reliable comparison across Win32
/// and WinRT clipboard APIs.
fn normalize_lines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Decides whether the previous clipboard snapshot should be restored (`true`)
/// or the clipboard should simply be emptied (`false`).
///
/// Restoring is skipped if the previous clipboard was empty OR already held the
/// exact same searched text (so that the searched item is always cleared).
fn should_restore(before_text: Option<&str>, searched: &str, has_entries: bool) -> bool {
    if !has_entries {
        return false;
    }
    match before_text {
        Some(prev) => normalize_lines(prev) != normalize_lines(searched),
        None => true,
    }
}

/// Atomically reads the copied item text from the clipboard and, if it passes
/// `is_item`, immediately clears the searched item from the active clipboard
/// (restoring `before` when appropriate, or emptying the clipboard otherwise).
///
/// If the clipboard does not contain an item, leaves it untouched.
pub fn take_item(hwnd: HWND, before: &Snapshot, is_item: impl Fn(&str) -> bool) -> Option<String> {
    if !open(hwnd) {
        return None;
    }
    unsafe {
        let current = read_text_open();
        let taken = match current {
            Some(t) if is_item(&t) => {
                if should_restore(before.text.as_deref(), &t, !before.is_empty()) {
                    before.restore_open();
                } else {
                    EmptyClipboard();
                }
                Some(t)
            }
            _ => None,
        };
        CloseClipboard();
        taken
    }
}

/// Outcome of attempting to remove searched items from Windows Clipboard History.
#[derive(Debug, PartialEq, Eq)]
pub enum HistoryResult {
    /// Successfully inspected history; contains indices in `targets` that were
    /// found and deleted.
    Done(Vec<usize>),
    /// Windows denied access (usually because the calling app is not in the
    /// foreground).
    AccessDenied,
    /// Clipboard History is disabled or unsupported on this system.
    Disabled,
}

/// Returns `true` if Windows Clipboard History (`Win+V`) is currently enabled.
pub fn history_enabled() -> bool {
    winrt::is_history_enabled()
}

/// Serializes background `Win+V` cleanup calls so rapid searches do not race.
static HISTORY_LOCK: Mutex<()> = Mutex::new(());

/// Removes a single searched item text from Windows Clipboard History (`Win+V`)
/// on a background thread, without blocking the UI thread or stealing focus.
///
/// Retries briefly because Windows' Clipboard History service (`cbdhsvc`)
/// records `Ctrl+C` entries asynchronously (typically within 100–400 ms).
pub fn clean_history_async(text: String) {
    std::thread::spawn(move || {
        if !history_enabled() {
            return;
        }
        let target = [normalize_lines(&text)];
        for delay_ms in [150, 300, 500] {
            std::thread::sleep(Duration::from_millis(delay_ms));
            let _lock = HISTORY_LOCK.lock();
            match winrt::delete_matching(&target) {
                HistoryResult::Done(removed) if !removed.is_empty() => break,
                HistoryResult::Disabled => break,
                HistoryResult::Done(_) | HistoryResult::AccessDenied => {}
            }
        }
    });
}

/// Attempts to delete the newest matching entry in Windows Clipboard History
/// (`Win+V`) for each text in `targets`.
///
/// Runs the WinRT calls on a short dedicated STA worker thread so COM apartment
/// mode and async message pumping never conflict with the Win32 UI thread.
#[cfg(test)]
pub fn delete_from_history(targets: &[String]) -> HistoryResult {
    if targets.is_empty() {
        return HistoryResult::Done(Vec::new());
    }
    let normalized: Vec<String> = targets.iter().map(|s| normalize_lines(s)).collect();
    std::thread::spawn(move || {
        let _lock = HISTORY_LOCK.lock();
        winrt::delete_matching(&normalized)
    })
    .join()
    .unwrap_or(HistoryResult::Disabled)
}

/// Finds the first unmatched target whose normalized text equals `entry_text`.
fn next_matching_target(entry_text: &str, targets: &[String], matched: &[bool]) -> Option<usize> {
    let norm = normalize_lines(entry_text);
    targets
        .iter()
        .enumerate()
        .position(|(i, t)| !matched[i] && *t == norm)
}

/// Pure matching helper: given history texts (newest first) and normalized
/// target texts to remove, returns `(history_index, target_index)` pairs,
/// deleting at most one history item per target.
#[cfg(test)]
fn match_history_items(
    history_texts: &[Option<String>],
    targets: &[String],
) -> Vec<(usize, usize)> {
    let mut matched = vec![false; targets.len()];
    let mut pairs = Vec::new();
    for (hi, htext) in history_texts.iter().enumerate() {
        let Some(htext) = htext else { continue };
        if let Some(ti) = next_matching_target(htext, targets, &matched) {
            matched[ti] = true;
            pairs.push((hi, ti));
        }
    }
    pairs
}

/// Minimal WinRT FFI to `Windows.ApplicationModel.DataTransfer.Clipboard`
/// loaded dynamically from `combase.dll` (no extra crate dependencies).
mod winrt {
    use super::*;

    type Hstring = *mut c_void;
    type Hresult = i32;

    const RO_INIT_SINGLETHREADED: u32 = 0;
    const S_OK: Hresult = 0;
    const S_FALSE: Hresult = 1;
    const RPC_E_CHANGED_MODE: Hresult = 0x8001_0106u32 as i32;

    const ASYNC_STARTED: i32 = 0;
    const ASYNC_COMPLETED: i32 = 1;

    const HISTORY_SUCCESS: i32 = 0;
    const HISTORY_ACCESS_DENIED: i32 = 1;

    const OP_TIMEOUT: Duration = Duration::from_millis(120);
    const TOTAL_TIMEOUT: Duration = Duration::from_millis(250);

    // Verified against Windows.ApplicationModel.winmd & Windows.Foundation.winmd.
    const IID_ICLIPBOARD_STATICS2: GUID = GUID {
        data1: 0xd2ac_1b6a,
        data2: 0xd29f,
        data3: 0x554b,
        data4: [0xb3, 0x03, 0xf0, 0x45, 0x23, 0x45, 0xfe, 0x02],
    };
    const IID_IASYNC_INFO: GUID = GUID {
        data1: 0x0000_0036,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    struct Combase {
        ro_init: unsafe extern "system" fn(u32) -> Hresult,
        ro_uninit: unsafe extern "system" fn(),
        ro_get_activation_factory:
            unsafe extern "system" fn(Hstring, *const GUID, *mut *mut c_void) -> Hresult,
        win_create_string: unsafe extern "system" fn(*const u16, u32, *mut Hstring) -> Hresult,
        win_delete_string: unsafe extern "system" fn(Hstring) -> Hresult,
        win_get_string_raw_buffer: unsafe extern "system" fn(Hstring, *mut u32) -> *const u16,
    }

    // Function pointers into a loaded system DLL remain valid for the lifetime of the process.
    unsafe impl Send for Combase {}
    unsafe impl Sync for Combase {}

    fn combase() -> Option<&'static Combase> {
        static DLL: OnceLock<Option<Combase>> = OnceLock::new();
        DLL.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("combase.dll").as_ptr());
            if m.is_null() {
                return None;
            }
            type FarProc = unsafe extern "system" fn() -> isize;
            let sym = |name: &[u8]| GetProcAddress(m, name.as_ptr());
            Some(Combase {
                ro_init: std::mem::transmute::<FarProc, unsafe extern "system" fn(u32) -> Hresult>(
                    sym(b"RoInitialize\0")?,
                ),
                ro_uninit: std::mem::transmute::<FarProc, unsafe extern "system" fn()>(sym(
                    b"RoUninitialize\0",
                )?),
                ro_get_activation_factory: std::mem::transmute::<
                    FarProc,
                    unsafe extern "system" fn(Hstring, *const GUID, *mut *mut c_void) -> Hresult,
                >(sym(b"RoGetActivationFactory\0")?),
                win_create_string: std::mem::transmute::<
                    FarProc,
                    unsafe extern "system" fn(*const u16, u32, *mut Hstring) -> Hresult,
                >(sym(b"WindowsCreateString\0")?),
                win_delete_string: std::mem::transmute::<
                    FarProc,
                    unsafe extern "system" fn(Hstring) -> Hresult,
                >(sym(b"WindowsDeleteString\0")?),
                win_get_string_raw_buffer: std::mem::transmute::<
                    FarProc,
                    unsafe extern "system" fn(Hstring, *mut u32) -> *const u16,
                >(sym(b"WindowsGetStringRawBuffer\0")?),
            })
        })
        .as_ref()
    }

    struct RoGuard {
        cb: &'static Combase,
        uninit: bool,
    }

    impl RoGuard {
        fn init_sta(cb: &'static Combase) -> Option<Self> {
            let hr = unsafe { (cb.ro_init)(RO_INIT_SINGLETHREADED) };
            match hr {
                S_OK | S_FALSE => Some(Self { cb, uninit: true }),
                RPC_E_CHANGED_MODE => Some(Self { cb, uninit: false }),
                _ => None,
            }
        }
    }

    impl Drop for RoGuard {
        fn drop(&mut self) {
            if self.uninit {
                unsafe { (self.cb.ro_uninit)() };
            }
        }
    }

    struct WinString {
        cb: &'static Combase,
        raw: Hstring,
    }

    impl WinString {
        fn new(cb: &'static Combase, s: &str) -> Option<Self> {
            let utf16: Vec<u16> = s.encode_utf16().collect();
            let mut raw: Hstring = null_mut();
            let hr =
                unsafe { (cb.win_create_string)(utf16.as_ptr(), utf16.len() as u32, &mut raw) };
            (hr >= 0).then_some(Self { cb, raw })
        }

        fn from_raw(cb: &'static Combase, raw: Hstring) -> Self {
            Self { cb, raw }
        }

        fn to_string_lossy(&self) -> String {
            if self.raw.is_null() {
                return String::new();
            }
            let mut len = 0u32;
            let p = unsafe { (self.cb.win_get_string_raw_buffer)(self.raw, &mut len) };
            if p.is_null() || len == 0 {
                return String::new();
            }
            let slice = unsafe { std::slice::from_raw_parts(p, len as usize) };
            String::from_utf16_lossy(slice)
        }
    }

    impl Drop for WinString {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                unsafe { (self.cb.win_delete_string)(self.raw) };
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn from_raw(p: *mut c_void) -> Option<Self> {
            (!p.is_null()).then_some(Self(p))
        }

        unsafe fn vtable(&self) -> *const *const c_void {
            unsafe { *(self.0 as *const *const *const c_void) }
        }

        unsafe fn query_interface(&self, iid: &GUID) -> Option<Self> {
            unsafe {
                let qi: unsafe extern "system" fn(
                    *mut c_void,
                    *const GUID,
                    *mut *mut c_void,
                ) -> Hresult = std::mem::transmute(*self.vtable());
                let mut out = null_mut();
                if qi(self.0, iid, &mut out) >= 0 {
                    Self::from_raw(out)
                } else {
                    None
                }
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*self.vtable().add(2));
                release(self.0);
            }
        }
    }

    fn clipboard_statics2(cb: &'static Combase) -> Option<ComPtr> {
        let class = WinString::new(cb, "Windows.ApplicationModel.DataTransfer.Clipboard")?;
        let mut out = null_mut();
        let hr = unsafe {
            (cb.ro_get_activation_factory)(class.raw, &IID_ICLIPBOARD_STATICS2, &mut out)
        };
        if hr < 0 {
            return None;
        }
        ComPtr::from_raw(out)
    }

    unsafe fn wait_async(op: &ComPtr, deadline: Instant) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
        };

        let Some(info) = (unsafe { op.query_interface(&IID_IASYNC_INFO) }) else {
            return false;
        };
        let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
            unsafe { std::mem::transmute(*info.vtable().add(7)) };
        let limit = (Instant::now() + OP_TIMEOUT).min(deadline);
        loop {
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let mut status = -1i32;
            if unsafe { get_status(info.0, &mut status) } < 0 {
                return false;
            }
            match status {
                ASYNC_STARTED => {
                    if Instant::now() >= limit {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                ASYNC_COMPLETED => return true,
                _ => return false,
            }
        }
    }

    pub fn is_history_enabled() -> bool {
        let Some(cb) = combase() else { return false };
        let Some(_guard) = RoGuard::init_sta(cb) else {
            return false;
        };
        let Some(statics) = clipboard_statics2(cb) else {
            return false;
        };
        unsafe {
            // IClipboardStatics2[10]: IsHistoryEnabled(*mut u8) -> HRESULT
            let f: unsafe extern "system" fn(*mut c_void, *mut u8) -> Hresult =
                std::mem::transmute(*statics.vtable().add(10));
            let mut enabled = 0u8;
            f(statics.0, &mut enabled) >= 0 && enabled != 0
        }
    }

    unsafe fn item_text(
        cb: &'static Combase,
        item: &ComPtr,
        text_format: &WinString,
        deadline: Instant,
    ) -> Option<String> {
        unsafe {
            // IClipboardHistoryItem[8]: get_Content(*mut IDataPackageView*)
            let get_content: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
                std::mem::transmute(*item.vtable().add(8));
            let mut view_raw = null_mut();
            if get_content(item.0, &mut view_raw) < 0 {
                return None;
            }
            let view = ComPtr::from_raw(view_raw)?;

            // IDataPackageView[10]: Contains(HSTRING, *mut u8)
            let contains: unsafe extern "system" fn(*mut c_void, Hstring, *mut u8) -> Hresult =
                std::mem::transmute(*view.vtable().add(10));
            let mut has_text = 0u8;
            if contains(view.0, text_format.raw, &mut has_text) < 0 || has_text == 0 {
                return None;
            }

            // IDataPackageView[12]: GetTextAsync(*mut IAsyncOperation<HSTRING>*)
            let get_text_async: unsafe extern "system" fn(
                *mut c_void,
                *mut *mut c_void,
            ) -> Hresult = std::mem::transmute(*view.vtable().add(12));
            let mut op_raw = null_mut();
            if get_text_async(view.0, &mut op_raw) < 0 {
                return None;
            }
            let op = ComPtr::from_raw(op_raw)?;
            if !wait_async(&op, deadline) {
                return None;
            }

            // IAsyncOperation<HSTRING>[8]: GetResults(*mut HSTRING)
            let get_results: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> Hresult =
                std::mem::transmute(*op.vtable().add(8));
            let mut text_raw: Hstring = null_mut();
            if get_results(op.0, &mut text_raw) < 0 {
                return None;
            }
            let ws = WinString::from_raw(cb, text_raw);
            Some(ws.to_string_lossy())
        }
    }

    pub fn delete_matching(targets: &[String]) -> HistoryResult {
        let Some(cb) = combase() else {
            return HistoryResult::Disabled;
        };
        let Some(_guard) = RoGuard::init_sta(cb) else {
            return HistoryResult::Disabled;
        };
        let Some(statics) = clipboard_statics2(cb) else {
            return HistoryResult::Disabled;
        };
        let Some(text_format) = WinString::new(cb, "Text") else {
            return HistoryResult::Disabled;
        };
        let deadline = Instant::now() + TOTAL_TIMEOUT;

        unsafe {
            // IClipboardStatics2[10]: IsHistoryEnabled
            let is_enabled: unsafe extern "system" fn(*mut c_void, *mut u8) -> Hresult =
                std::mem::transmute(*statics.vtable().add(10));
            let mut enabled = 0u8;
            if is_enabled(statics.0, &mut enabled) < 0 || enabled == 0 {
                return HistoryResult::Disabled;
            }

            // IClipboardStatics2[6]: GetHistoryItemsAsync
            let get_history: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
                std::mem::transmute(*statics.vtable().add(6));
            let mut op_raw = null_mut();
            if get_history(statics.0, &mut op_raw) < 0 {
                return HistoryResult::Disabled;
            }
            let Some(op) = ComPtr::from_raw(op_raw) else {
                return HistoryResult::Disabled;
            };
            if !wait_async(&op, deadline) {
                return HistoryResult::Disabled;
            }

            // IAsyncOperation<ClipboardHistoryItemsResult>[8]: GetResults
            let get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
                std::mem::transmute(*op.vtable().add(8));
            let mut res_raw = null_mut();
            if get_results(op.0, &mut res_raw) < 0 {
                return HistoryResult::Disabled;
            }
            let Some(res) = ComPtr::from_raw(res_raw) else {
                return HistoryResult::Disabled;
            };

            // IClipboardHistoryItemsResult[6]: get_Status
            let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult =
                std::mem::transmute(*res.vtable().add(6));
            let mut status = -1i32;
            if get_status(res.0, &mut status) < 0 {
                return HistoryResult::Disabled;
            }
            if status == HISTORY_ACCESS_DENIED {
                return HistoryResult::AccessDenied;
            }
            if status != HISTORY_SUCCESS {
                return HistoryResult::Disabled;
            }

            // IClipboardHistoryItemsResult[7]: get_Items(*mut IVectorView*)
            let get_items: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult =
                std::mem::transmute(*res.vtable().add(7));
            let mut items_raw = null_mut();
            if get_items(res.0, &mut items_raw) < 0 {
                return HistoryResult::Disabled;
            }
            let Some(items) = ComPtr::from_raw(items_raw) else {
                return HistoryResult::Done(Vec::new());
            };

            // IVectorView[7]: get_Size
            let get_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult =
                std::mem::transmute(*items.vtable().add(7));
            let mut size = 0u32;
            if get_size(items.0, &mut size) < 0 || size == 0 {
                return HistoryResult::Done(Vec::new());
            }

            // IVectorView[6]: GetAt
            let get_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult =
                std::mem::transmute(*items.vtable().add(6));
            // IClipboardStatics2[8]: DeleteItemFromHistory(IClipboardHistoryItem*, *mut u8)
            let delete_item: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut u8,
            ) -> Hresult = std::mem::transmute(*statics.vtable().add(8));

            // Searched items are always at the top of the list; stop as soon as
            // every target has been removed or the time budget is spent.
            let limit = size.min((targets.len() as u32).saturating_add(4).min(8));
            let mut matched = vec![false; targets.len()];
            let mut remaining = targets.len();
            let mut removed = Vec::new();
            for i in 0..limit {
                if remaining == 0 || Instant::now() >= deadline {
                    break;
                }
                let mut item_raw = null_mut();
                if get_at(items.0, i, &mut item_raw) < 0 {
                    continue;
                }
                let Some(item) = ComPtr::from_raw(item_raw) else {
                    continue;
                };
                let Some(text) = item_text(cb, &item, &text_format, deadline) else {
                    continue;
                };
                if let Some(ti) = next_matching_target(&text, targets, &matched) {
                    let mut ok = 0u8;
                    if delete_item(statics.0, item.0, &mut ok) >= 0 && ok != 0 {
                        matched[ti] = true;
                        remaining -= 1;
                        removed.push(ti);
                    }
                }
            }
            HistoryResult::Done(removed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_decision_preserves_other_content_and_clears_searched_item() {
        let item = "Класс предмета: Амулеты\r\nРедкость: Уникальный\r\nМедальон твёрдого шага";
        let item_lf = "Класс предмета: Амулеты\nРедкость: Уникальный\nМедальон твёрдого шага";

        // Previous text was something else -> restore it.
        assert!(should_restore(Some("https://example.com"), item, true));
        // Previous clipboard held non-text data (image/files) -> restore it.
        assert!(should_restore(None, item, true));
        // Previous clipboard was empty -> clear it.
        assert!(!should_restore(None, item, false));
        // Previous clipboard already held the exact searched item -> clear it.
        assert!(!should_restore(Some(item), item, true));
        assert!(!should_restore(Some(item_lf), item, true));
    }

    #[test]
    fn history_matching_deletes_only_searched_entries() {
        let amulet = "Класс предмета: Амулеты\r\nРедкость: Уникальный\r\nМедальон твёрдого шага";
        let ring = "Item Class: Rings\r\nRarity: Rare\r\nDoom Band";
        let history = vec![
            Some("user link".into()),
            Some(amulet.replace("\r\n", "\n")),
            None, // image entry in Win+V
            Some("another user note".into()),
            Some(amulet.into()), // older duplicate
            Some(ring.into()),
        ];
        let targets = vec![normalize_lines(amulet), normalize_lines(ring)];
        // Deletes only the newest matching entry per target; leaves user items untouched.
        assert_eq!(
            match_history_items(&history, &targets),
            vec![(1, 0), (5, 1)]
        );
    }

    #[test]
    fn history_matching_handles_missing_items() {
        let history = vec![Some("hello".into()), Some("world".into())];
        let targets = vec!["Класс предмета: Амулеты".into()];
        assert!(match_history_items(&history, &targets).is_empty());
    }

    #[test]
    fn real_ru_amulet_is_matched_with_either_line_ending() {
        let amulet_crlf = "\
Класс предмета: Амулеты\r\n\
Редкость: Уникальный\r\n\
Медальон твёрдого шага\r\n\
Амулет с нефритом\r\n\
--------\r\n\
Требуется: Уровень 8\r\n\
--------\r\n\
Уровень предмета: 81\r\n\
--------\r\n\
{ Собственное свойство — Характеристика }\r\n\
+10(10-15) к ловкости\r\n\
--------\r\n\
Природная ловкость врождённая, а не приобретённая.";
        let amulet_lf = amulet_crlf.replace("\r\n", "\n");

        assert!(crate::item::looks_like_item(amulet_crlf));
        assert!(!should_restore(Some(&amulet_lf), amulet_crlf, true));
        assert!(should_restore(Some("другой текст"), amulet_crlf, true));
        let history = vec![Some("оставить".into()), Some(amulet_lf)];
        assert_eq!(
            match_history_items(&history, &[normalize_lines(amulet_crlf)]),
            vec![(1, 0)]
        );
    }

    #[test]
    #[ignore = "touches the live Windows clipboard and Win+V history"]
    fn live_clipboard_and_history_cleanup() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        struct TestWin(HWND);
        impl Drop for TestWin {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { DestroyWindow(self.0) };
                }
            }
        }

        struct RestoreGuard(HWND, Snapshot);
        impl Drop for RestoreGuard {
            fn drop(&mut self) {
                if open(self.0) {
                    unsafe {
                        self.1.restore_open();
                        CloseClipboard();
                    }
                }
            }
        }

        let class = wide("poe2-clip-test");
        let mut wc: WNDCLASSW = unsafe { std::mem::zeroed() };
        wc.lpfnWndProc = Some(DefWindowProcW);
        wc.lpszClassName = class.as_ptr();
        unsafe { RegisterClassW(&wc) };
        let win = TestWin(unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        });
        assert!(!win.0.is_null());
        let hwnd = win.0;
        let _guard = RestoreGuard(hwnd, Snapshot::capture(hwnd));

        let amulet = format!(
            "Класс предмета: Амулеты\r\nРедкость: Уникальный\r\nМедальон твёрдого шага\r\n--------\r\nУровень предмета: 81\r\n--------\r\n__test_{}__",
            std::process::id()
        );

        // 1. Previous user text is restored after searching an item.
        set_private_text(hwnd, "user-prev-text");
        let before = Snapshot::capture(hwnd);
        set_private_text(hwnd, &amulet);
        let got = take_item(hwnd, &before, crate::item::looks_like_item);
        assert_eq!(got.as_deref(), Some(amulet.as_str()));
        assert_eq!(text(hwnd).as_deref(), Some("user-prev-text"));

        // 2. Empty clipboard stays empty after searching an item.
        if open(hwnd) {
            unsafe {
                EmptyClipboard();
                CloseClipboard();
            }
        }
        let before_empty = Snapshot::capture(hwnd);
        assert!(before_empty.is_empty());
        set_private_text(hwnd, &amulet);
        let got = take_item(hwnd, &before_empty, crate::item::looks_like_item);
        assert_eq!(got.as_deref(), Some(amulet.as_str()));
        assert_eq!(text(hwnd), None);

        // 3. Same item already in clipboard is cleared, not restored.
        set_private_text(hwnd, &amulet);
        let before_same = Snapshot::capture(hwnd);
        let got = take_item(hwnd, &before_same, crate::item::looks_like_item);
        assert_eq!(got.as_deref(), Some(amulet.as_str()));
        assert_eq!(text(hwnd), None);

        // 4. Non-item text in clipboard is left untouched.
        set_private_text(hwnd, "keep me");
        let got = take_item(hwnd, &before_empty, crate::item::looks_like_item);
        assert_eq!(got, None);
        assert_eq!(text(hwnd).as_deref(), Some("keep me"));

        // 5. Verify full real flow: game copies item -> cbdhsvc records it ->
        //    take_item restores active clipboard -> background WinRT cleanup
        //    removes specifically that item from Win+V WITHOUT stealing focus
        //    and WITHOUT hanging the window message loop.
        if history_enabled() {
            let pump_join = |handle: std::thread::JoinHandle<HistoryResult>| {
                while !handle.is_finished() {
                    let mut msg: MSG = unsafe { std::mem::zeroed() };
                    while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                        unsafe {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                handle.join().unwrap()
            };

            set_private_text(hwnd, "user-prev-text");
            let before = Snapshot::capture(hwnd);
            set_text(hwnd, &amulet);
            std::thread::sleep(Duration::from_millis(350));
            let got = take_item(hwnd, &before, crate::item::looks_like_item);
            assert_eq!(got.as_deref(), Some(amulet.as_str()));
            assert_eq!(text(hwnd).as_deref(), Some("user-prev-text"));

            let target = amulet.clone();
            let res = pump_join(std::thread::spawn(move || delete_from_history(&[target])));
            assert_eq!(res, HistoryResult::Done(vec![0]));

            let target2 = amulet.clone();
            let again = pump_join(std::thread::spawn(move || delete_from_history(&[target2])));
            assert_eq!(again, HistoryResult::Done(vec![]));
        }
    }
}
