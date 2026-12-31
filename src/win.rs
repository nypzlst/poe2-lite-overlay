//! Windows host: a layered topmost window, hotkeys, clipboard, screen, tray.
//!
//! Everything is event driven. Nothing here polls: the program sleeps in
//! `GetMessage` until a key, a mouse move over the panel or a reply arrives.

use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Instant;

use egui::{
    Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, ViewportId, pos2,
    vec2,
};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::GUID;

use crate::app::{Action, App, CopyMode, Tab};
use crate::config::{ALT, CTRL, Hotkey, SHIFT, Slot};
use crate::guide::Folders;
use crate::item;
use crate::raster::{Canvas, Painter};
use crate::{clip, store, ui, update, vision};

/// The game's window title is the same in every language.
const GAME: &str = "Path of Exile 2";
const NAME: &str = "PoE2 Lite Overlay";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

const WM_WAKE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_FOREGROUND: u32 = WM_APP + 3;
/// Lives in the `Controls` module, not worth a whole feature.
const WM_MOUSELEAVE: u32 = 0x02a3;
const TIMER_PAINT: usize = 1;
const TIMER_COPY: usize = 2;
const TIMER_RELEASE: usize = 3;
const TIMER_DEALS: usize = 4;
const TIMER_CHAT: usize = 5;
const TIMER_NAP: usize = 6;
const HOTKEY_ESC: i32 = 100;

/// Side panels of the game are this wide relative to the window height.
const SIDE: f32 = 0.617;
/// The game draws nothing wider than 21:9 and leaves the rest black.
const WIDEST: f32 = 43.0 / 18.0;

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Surface {
    fn new(w: i32, h: i32) -> Self {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader = header(w, h);
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            SelectObject(dc, bitmap);
            Self {
                dc,
                bitmap,
                bits: bits.cast(),
                w,
                h,
            }
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        if self.bits.is_null() {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

fn header(w: i32, h: i32) -> BITMAPINFOHEADER {
    let mut b: BITMAPINFOHEADER = unsafe { zeroed() };
    b.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    b.biWidth = w;
    b.biHeight = -h; // top-down
    b.biPlanes = 1;
    b.biBitCount = 32;
    b
}

struct Host {
    hwnd: HWND,
    game: HWND,
    app: App,
    ctx: egui::Context,
    painter: Painter,
    surface: Surface,
    events: Vec<Event>,
    pointer: Pos2,
    started: Instant,
    visible: bool,
    hotkeys: bool,
    esc_on: bool,
    slots_paused: bool,
    /// Copy requested from the game, along with what was in the clipboard before.
    copying: Option<Copying>,
    /// Keys we still have to let go of.
    release: Vec<(VIRTUAL_KEY, bool)>,
    chat: Option<Chat>,
    origin: (i32, i32),
    /// Width of the black bar beside the game's picture.
    bar: i32,
    scale: f32,
    cursor: egui::CursorIcon,
    tracking: bool,
    /// A paint is due within one frame; more mouse moves can just wait for it.
    soon: bool,
    /// What the surface shows now, to skip frames that change nothing.
    drawn: Vec<egui::epaint::ClippedShape>,
    restart: bool,
}

/// Copy requested from the game, along with what was in the clipboard before.
struct Copying {
    mode: CopyMode,
    before: clip::Snapshot,
}

/// One line on its way to the chat, by one press of a button.
struct Chat {
    line: String,
    /// What the player had in the clipboard.
    before: clip::Snapshot,
    step: u32,
    /// How long the game has not been in front.
    waited: u32,
}

/// Work that re-enters the window procedure and so must run unborrowed.
enum After {
    Drag,
    Focus(HWND),
    PickGuide,
    Destroy,
    Menu,
}

pub fn run() {
    unsafe {
        let only = CreateMutexW(null(), 1, wide("poe2-lite-overlay").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(wide(NAME).as_ptr(), null());
            if !other.is_null() {
                PostMessageW(other, WM_TRAY, 0, WM_LBUTTONUP as isize);
            }
            return;
        }
        // Known before an update renames the file under us.
        let exe = std::env::current_exe();
        std::thread::spawn(update::clean);
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = wide(NAME);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        let target = hwnd as usize;
        let mut app = App::new(today, move || {
            PostMessageW(target as HWND, WM_WAKE, 0, 0);
        });
        app.autostart = autostart();
        app.guide.folders = folders();
        app.check_updates(false);
        let first_run = app.first_run;
        if first_run {
            let _ = store::save("config.json", &app.cfg);
        }
        let ctx = egui::Context::default();
        ui::style(&ctx);
        let mut host = Host {
            hwnd,
            game: null_mut(),
            app,
            ctx,
            painter: Painter::default(),
            surface: Surface::new(1, 1),
            events: vec![],
            pointer: Pos2::ZERO,
            started: Instant::now(),
            visible: false,
            hotkeys: false,
            esc_on: false,
            slots_paused: false,
            copying: None,
            release: vec![],
            chat: None,
            origin: (0, 0),
            bar: 0,
            scale: 1.0,
            cursor: egui::CursorIcon::Default,
            tracking: false,
            soon: false,
            drawn: vec![],
            restart: false,
        };
        host.follow_deals();
        HOST.with(|h| *h.borrow_mut() = Some(host));
        tray(hwnd, NIM_ADD);
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        PostMessageW(hwnd, WM_FOREGROUND, 0, 0);
        // The tray icon alone is easy to miss the first time.
        if first_run {
            PostMessageW(hwnd, WM_TRAY, 0, WM_LBUTTONUP as isize);
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        tray(hwnd, NIM_DELETE);
        crate::auth::cancel_open_login();
        // Drop the worker channels before the process goes away.
        let host = HOST.with(|h| h.borrow_mut().take());
        if host.is_some_and(|h| h.restart)
            && let Ok(exe) = exe
        {
            // The new copy must not find this one still holding the place.
            CloseHandle(only);
            let _ = std::process::Command::new(exe).spawn();
        }
    }
}

unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    unsafe {
        let own = FindWindowW(wide(NAME).as_ptr(), null());
        if !own.is_null() {
            PostMessageW(own, WM_FOREGROUND, 0, 0);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut after = vec![];
    let handled = HOST.with(|h| match h.try_borrow_mut() {
        Ok(mut h) => h.as_mut().and_then(|h| h.message(msg, w, l, &mut after)),
        Err(_) => None,
    });
    unsafe {
        while !after.is_empty() {
            match after.remove(0) {
                After::Drag => {
                    let from = corner(hwnd);
                    ReleaseCapture();
                    // Comes back when the button is released.
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    let to = corner(hwnd).filter(|to| from != Some(*to));
                    PostMessageW(hwnd, WM_LBUTTONUP, 0, 0);
                    HOST.with(|h| {
                        if let Ok(mut h) = h.try_borrow_mut()
                            && let Some((h, to)) = h.as_mut().zip(to)
                        {
                            h.dropped(to);
                        }
                    });
                }
                After::Focus(to) => {
                    SetForegroundWindow(to);
                    // Hidden while typing, the window stays the active one of
                    // its thread, and Windows does not give it the keyboard
                    // when it comes back.
                    if to == hwnd {
                        SetFocus(hwnd);
                    }
                }
                After::PickGuide => {
                    let file = pick_guide(hwnd);
                    HOST.with(|h| {
                        if let Ok(mut h) = h.try_borrow_mut()
                            && let Some(h) = h.as_mut()
                        {
                            h.picked(file, &mut after);
                        }
                    });
                }
                After::Destroy => {
                    DestroyWindow(hwnd);
                }
                After::Menu => menu(hwnd),
            }
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, w, l))
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, 1, wide("Открыть").as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide("Выход").as_ptr());
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd);
        let pick = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(m);
        match pick {
            1 => {
                PostMessageW(hwnd, WM_TRAY, 0, WM_LBUTTONUP as isize);
            }
            2 => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn point(l: LPARAM) -> (f32, f32) {
    (f32::from(l as i16), f32::from((l >> 16) as i16))
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

fn modifiers() -> Modifiers {
    let ctrl = down(VK_CONTROL);
    Modifiers {
        alt: down(VK_MENU),
        ctrl,
        shift: down(VK_SHIFT),
        mac_cmd: false,
        command: ctrl,
    }
}

impl Host {
    fn message(
        &mut self,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        after: &mut Vec<After>,
    ) -> Option<LRESULT> {
        match msg {
            WM_WAKE => {
                if self.app.poll() {
                    self.after_app(after);
                    self.repaint(after);
                }
            }
            WM_FOREGROUND => self.foreground(after),
            WM_HOTKEY => self.hotkey(w as i32, after),
            WM_CLIPBOARDUPDATE => self.copied(after),
            WM_TIMER if w == TIMER_COPY => {
                self.stop_copying();
                self.app.note = Some("Наведи курсор на предмет и нажми ещё раз".into());
                self.app.check = None;
                self.app.tab = Tab::Price;
                self.show(after);
            }
            WM_TIMER if w == TIMER_RELEASE => {
                unsafe { KillTimer(self.hwnd, TIMER_RELEASE) };
                send_keys(&std::mem::take(&mut self.release));
            }
            WM_TIMER if w == TIMER_PAINT => {
                unsafe { KillTimer(self.hwnd, TIMER_PAINT) };
                self.repaint(after);
            }
            WM_TIMER if w == TIMER_CHAT => self.chat_step(),
            WM_TIMER if w == TIMER_NAP => self.watch_mouse(after),
            WM_TIMER if w == TIMER_DEALS => {
                let news = self.app.follow_deals();
                if !self.visible && news && !self.app.deals.list.is_empty() {
                    self.show_deals(after);
                } else if self.visible && (news || self.app.small) {
                    // The clock on the cards goes on.
                    self.repaint(after);
                }
            }
            WM_TRAY => match l as u32 {
                WM_LBUTTONUP => self.toggle(true, after),
                WM_RBUTTONUP => after.push(After::Menu),
                _ => {}
            },
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut t) };
                }
                let p = self.to_ui(point(l));
                if p != self.pointer {
                    self.pointer = p;
                    if let Some(Event::PointerMoved(last)) = self.events.last_mut() {
                        *last = p;
                    } else {
                        self.events.push(Event::PointerMoved(p));
                    }
                    self.repaint_soon();
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.events.push(Event::PointerGone);
                self.repaint(after);
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                let pressed = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN);
                let left = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP);
                unsafe {
                    if pressed {
                        SetCapture(self.hwnd)
                    } else {
                        ReleaseCapture();
                        null_mut()
                    };
                }
                self.pointer = self.to_ui(point(l));
                self.events.push(Event::PointerMoved(self.pointer));
                self.events.push(Event::PointerButton {
                    pos: self.pointer,
                    button: if left {
                        PointerButton::Primary
                    } else {
                        PointerButton::Secondary
                    },
                    pressed,
                    modifiers: modifiers(),
                });
                self.repaint(after);
            }
            WM_MOUSEWHEEL => {
                let lines = f32::from((w >> 16) as i16) / 120.0;
                self.events.push(Event::MouseWheel {
                    unit: MouseWheelUnit::Line,
                    delta: vec2(0.0, lines),
                    modifiers: modifiers(),
                });
                self.repaint(after);
            }
            WM_SETCURSOR => {
                let id = match self.cursor {
                    egui::CursorIcon::PointingHand => IDC_HAND,
                    egui::CursorIcon::Text => IDC_IBEAM,
                    egui::CursorIcon::ResizeHorizontal | egui::CursorIcon::ResizeColumn => {
                        IDC_SIZEWE
                    }
                    egui::CursorIcon::Move => IDC_SIZEALL,
                    _ => IDC_ARROW,
                };
                unsafe { SetCursor(LoadCursorW(null_mut(), id)) };
                return Some(1);
            }
            WM_CHAR => {
                if let Some(c) = char::from_u32(w as u32).filter(|c| !c.is_control()) {
                    self.events.push(Event::Text(c.to_string()));
                    self.repaint(after);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
                if !self.key(w as VIRTUAL_KEY, pressed, after) {
                    return None;
                }
            }
            WM_ENDSESSION => self.app.stash_changed(),
            _ => return None,
        }
        Some(0)
    }

    fn to_ui(&self, (x, y): (f32, f32)) -> Pos2 {
        pos2(x / self.scale, y / self.scale)
    }

    // ------------------------------------------------------------ keyboard

    fn key(&mut self, vk: VIRTUAL_KEY, pressed: bool, after: &mut Vec<After>) -> bool {
        if let (Some(slot), true) = (self.app.rebinding, pressed) {
            return self.rebind(slot, vk, after);
        }
        let m = modifiers();
        if vk == VK_ESCAPE && pressed && !self.ctx.wants_keyboard_input() {
            self.hide(after);
            return true;
        }
        if pressed && m.ctrl && !m.alt {
            // Layout-independent editing shortcuts.
            let edit = match vk {
                0x43 => {
                    self.events.push(Event::Copy);
                    true
                }
                0x58 => {
                    self.events.push(Event::Cut);
                    true
                }
                0x56 => {
                    if let Some(t) = clip::text(self.hwnd) {
                        self.events.push(Event::Paste(t));
                    }
                    true
                }
                _ => false,
            };
            if edit {
                self.repaint(after);
                return true;
            }
        }
        let key = match vk {
            VK_LEFT => Key::ArrowLeft,
            VK_RIGHT => Key::ArrowRight,
            VK_UP => Key::ArrowUp,
            VK_DOWN => Key::ArrowDown,
            VK_HOME => Key::Home,
            VK_END => Key::End,
            VK_BACK => Key::Backspace,
            VK_DELETE => Key::Delete,
            VK_RETURN => Key::Enter,
            VK_TAB => Key::Tab,
            VK_ESCAPE => Key::Escape,
            0x41 => Key::A,
            0x5a => Key::Z,
            _ => return false,
        };
        self.events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: m,
        });
        self.repaint(after);
        true
    }

    fn rebind(&mut self, slot: Slot, vk: VIRTUAL_KEY, after: &mut Vec<After>) -> bool {
        if matches!(vk, VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
            return true;
        }
        let m = modifiers();
        let mods = [(m.ctrl, CTRL), (m.alt, ALT), (m.shift, SHIFT)];
        let mods = mods.iter().filter(|(on, _)| *on).map(|(_, b)| b).sum();
        let new = Hotkey { mods, key: vk };
        let taken = Slot::ALL
            .into_iter()
            .any(|s| s != slot && self.app.cfg.key(s) == new);
        if vk == VK_ESCAPE {
            self.app.rebinding = None;
        } else if taken {
            self.app.note = Some(format!("{} уже занята другим действием", new.label()));
        } else if new.is_safe() {
            self.app.cfg.set_key(slot, new);
            self.app.rebinding = None;
            self.app.note = None;
            self.app.actions.push(Action::Apply);
            self.after_app(after);
        } else {
            self.app.note = Some("Добавь Ctrl или Alt, иначе клавиша пропадёт в игре".into());
        }
        self.repaint(after);
        true
    }

    fn set_hotkeys(&mut self, on: bool) {
        unsafe {
            for id in 0..Slot::ALL.len() as i32 {
                UnregisterHotKey(self.hwnd, id);
            }
            self.hotkeys = on;
            self.slots_paused = on && self.app.rebinding.is_some();
            self.set_esc();
            if !on || self.slots_paused {
                return;
            }
            let mut busy = vec![];
            for (id, s) in Slot::ALL.into_iter().enumerate() {
                let k = self.app.cfg.key(s);
                let mods = [(CTRL, MOD_CONTROL), (ALT, MOD_ALT), (SHIFT, MOD_SHIFT)]
                    .iter()
                    .filter(|(b, _)| k.mods & b != 0)
                    .fold(MOD_NOREPEAT, |a, (_, m)| a | m);
                if RegisterHotKey(self.hwnd, id as i32, mods, u32::from(k.key)) == 0 {
                    busy.push(k.label());
                }
            }
            if !busy.is_empty() {
                self.app.note = Some(format!("Занято другой программой: {}", busy.join(", ")));
            }
        }
    }

    fn sync_hotkeys(&mut self) {
        let want_pause = self.hotkeys && self.app.rebinding.is_some();
        if want_pause != self.slots_paused {
            if want_pause {
                unsafe {
                    for id in 0..Slot::ALL.len() as i32 {
                        UnregisterHotKey(self.hwnd, id);
                    }
                }
                self.slots_paused = true;
            } else {
                self.set_hotkeys(self.hotkeys);
            }
        }
        self.set_esc();
    }

    fn hotkey(&mut self, id: i32, after: &mut Vec<After>) {
        if id == HOTKEY_ESC {
            return self.hide(after);
        }
        match Slot::ALL.get(id as usize) {
            Some(Slot::Price | Slot::Inspect)
                if self.panel() && self.app.tab == Tab::Price && !self.over_item() =>
            {
                self.hide(after);
            }
            Some(Slot::Price) => self.copy_item(CopyMode::Price),
            Some(Slot::Inspect) => self.copy_item(CopyMode::Inspect),
            Some(Slot::Add) => self.copy_item(CopyMode::Add),
            Some(Slot::Panel) => self.toggle(false, after),
            Some(Slot::Snapshot) => self.snapshot(after),
            None => {}
        }
    }

    /// A second press with the mouse over the panel means "close it".
    fn over_item(&self) -> bool {
        unsafe {
            let mut p: POINT = zeroed();
            GetCursorPos(&mut p);
            WindowFromPoint(p) != self.hwnd
        }
    }

    // ------------------------------------------------------------ game

    /// Hotkeys exist only while the game is in front, so they never get in
    /// the way of other programs.
    fn foreground(&mut self, after: &mut Vec<After>) {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                // Focus is on its way to another window; its own event follows.
                return;
            }
            let mut buf = [0u16; 64];
            let n = GetWindowTextW(fg, buf.as_mut_ptr(), buf.len() as i32) as usize;
            if String::from_utf16_lossy(&buf[..n]) == GAME {
                self.game = fg;
                self.find_game_folder();
                if !self.hotkeys {
                    self.set_hotkeys(true);
                }
            } else if fg == self.hwnd {
                return;
            } else if self.hotkeys {
                self.set_hotkeys(false);
            }
        }
        self.let_go();
        self.repaint(after);
    }

    /// The panel stays open when the player goes to another window, but it
    /// must not keep typing for itself: a repaint would call the focus back.
    fn let_go(&mut self) {
        self.app.rebinding = None;
        self.ctx.memory_mut(egui::Memory::stop_text_input);
        unsafe { set_activatable(self.hwnd, false) };
        self.sync_hotkeys();
    }

    /// Esc closes the panel over the game; other programs (and active text
    /// inputs or hotkey rebinding inside the panel) need their own Esc.
    fn set_esc(&mut self) {
        let want = self.panel()
            && self.hotkeys
            && self.app.rebinding.is_none()
            && !self.ctx.wants_keyboard_input();
        if want == self.esc_on {
            return;
        }
        unsafe {
            UnregisterHotKey(self.hwnd, HOTKEY_ESC);
            if want {
                RegisterHotKey(self.hwnd, HOTKEY_ESC, MOD_NOREPEAT, u32::from(VK_ESCAPE));
            }
        }
        self.esc_on = want;
    }

    /// The log lies beside the game. Only the program's path is asked for.
    fn find_game_folder(&mut self) {
        let Some(dir) = program_folder(self.game) else {
            return;
        };
        if dir != self.app.cfg.game_dir {
            self.app.cfg.game_dir = dir;
            let _ = store::save("config.json", &self.app.cfg);
        }
    }

    fn game_rect(&self) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let mut r: RECT = zeroed();
            let mut p: POINT = zeroed();
            let ok = !self.game.is_null()
                && IsWindow(self.game) != 0
                && IsIconic(self.game) == 0
                && GetClientRect(self.game, &mut r) != 0
                && ClientToScreen(self.game, &mut p) != 0;
            (ok && r.right > 0 && r.bottom > 0).then_some((p.x, p.y, r.right, r.bottom))
        }
    }

    /// The game's picture inside its window, without black bars.
    fn view(&mut self) -> Option<(i32, i32, i32, i32)> {
        let (x, y, w, h) = self.game_rect()?;
        let spare = (w as f32 - h as f32 * WIDEST) / 2.0;
        if spare < h as f32 * 0.02 {
            return Some((x, y, w, h));
        }
        // The panel itself may have been moved onto the bar.
        if !self.visible || self.origin.0 > x + w / 3 {
            let rows: Vec<_> = (1..8).map(|i| grab(x, y + h * i / 8, w / 3, 1)).collect();
            self.bar = black_bar(&rows, spare, h as f32 * 0.1);
        }
        Some((x + self.bar, y, w - 2 * self.bar, h))
    }

    /// Asks the game to copy the item under the cursor: one key press by the
    /// player, one Ctrl+C sent, one clipboard read.
    ///
    /// Alt must stay out of it: the game pins the item description for as long
    /// as it believes Alt is held. Since 1.0 the text is detailed without it.
    fn copy_item(&mut self, mode: CopyMode) {
        let held = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk)) < 0 };
        unsafe {
            if self.copying.is_some() || GetForegroundWindow() != self.game || self.game.is_null() {
                return;
            }
        }
        let before = clip::Snapshot::capture(self.hwnd);
        unsafe {
            self.copying = Some(Copying { mode, before });
            AddClipboardFormatListener(self.hwnd);
            SetTimer(self.hwnd, TIMER_COPY, 700, None);
        }
        let mut keys = vec![];
        if held(VK_SHIFT) {
            keys.push((VK_SHIFT, false));
        }
        if !held(VK_CONTROL) {
            keys.push((VK_CONTROL, true));
            // The game misses a release that comes in the same instant.
            self.release = vec![(VK_CONTROL, false)];
            unsafe { SetTimer(self.hwnd, TIMER_RELEASE, 20, None) };
        }
        keys.extend([(0x43, true), (0x43, false)]);
        send_keys(&keys);
    }

    /// Writes one line into the chat: opens it, pastes, sends. The player has
    /// pressed a button for exactly this line; nothing else calls it.
    fn say(&mut self, line: String, after: &mut Vec<After>) {
        if self.chat.is_some() || self.copying.is_some() || self.game_rect().is_none() {
            return;
        }
        let before = clip::Snapshot::capture(self.hwnd);
        clip::set_private_text(self.hwnd, &line);
        self.chat = Some(Chat {
            line,
            before,
            step: 0,
            waited: 0,
        });
        if unsafe { GetForegroundWindow() } != self.game {
            after.push(After::Focus(self.game));
        }
        unsafe { SetTimer(self.hwnd, TIMER_CHAT, 40, None) };
    }

    fn chat_step(&mut self) {
        const V: VIRTUAL_KEY = 0x56;
        let Some(c) = &mut self.chat else {
            unsafe { KillTimer(self.hwnd, TIMER_CHAT) };
            return;
        };
        let tap = |k| [(k, true), (k, false)];
        let in_front = unsafe { GetForegroundWindow() } == self.game;
        if c.step == 0 && !in_front && c.waited < 12 {
            c.waited += 1;
            return;
        }
        // Whatever else is in the clipboard by now must not get into the chat.
        let ours = c.step > 1 || clip::text(self.hwnd).as_deref() == Some(&*c.line);
        let mut keys = vec![];
        match c.step {
            // Ctrl goes up in any case, or the game believes it is held.
            2 => keys.push((VK_CONTROL, false)),
            _ if !in_front || !ours => c.step = 9,
            0 => {
                // Alt+Enter would switch the window mode.
                let held = |k: &VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(*k)) < 0 };
                let held = [VK_MENU, VK_SHIFT, VK_CONTROL].into_iter().filter(held);
                keys.extend(held.map(|k| (k, false)));
                keys.extend(tap(VK_RETURN));
            }
            1 => {
                keys.push((VK_CONTROL, true));
                keys.extend(tap(V));
            }
            3 => keys.extend(tap(VK_RETURN)),
            _ => {}
        }
        c.step += 1;
        send_keys(&keys);
        // The game has taken the text by now.
        if c.step > 6 {
            unsafe { KillTimer(self.hwnd, TIMER_CHAT) };
            if let Some(c) = self.chat.take() {
                c.before.restore_if_text(self.hwnd, &c.line);
            }
        }
    }

    fn stop_copying(&mut self) {
        unsafe {
            KillTimer(self.hwnd, TIMER_COPY);
            RemoveClipboardFormatListener(self.hwnd);
        }
        self.copying = None;
    }

    fn copied(&mut self, after: &mut Vec<After>) {
        let Some(copy) = self.copying.take() else {
            return;
        };
        self.stop_copying();
        match clip::take_item(self.hwnd, &copy.before, item::looks_like_item) {
            Some(t) => {
                clip::clean_history_async(t.clone());
                self.app.item_text(&t, copy.mode);
            }
            None => {
                self.app.check = None;
                self.app.tab = Tab::Price;
                self.app.note = Some(
                    "Не вижу предмета. Наведи курсор на вещь и нажми ещё раз. Язык игры должен \
                     быть русский или английский."
                        .into(),
                );
            }
        }
        self.after_app(after);
        self.show(after);
    }

    /// One screenshot of the stash side of the game per key press.
    fn snapshot(&mut self, after: &mut Vec<After>) {
        let Some((x, y, _, h)) = self.view() else {
            return;
        };
        let w = (h as f32 * SIDE) as i32;
        // Step aside only if the panel was dragged over the stash: hiding it
        // every time would be a visible blink.
        let (left, top) = self.origin;
        let covers =
            left < x + w && left + self.surface.w > x && top < y + h && top + self.surface.h > y;
        if self.visible && covers {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            // The desktop needs a couple of frames to really drop it.
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let shot = grab(x, y, w, h);
        self.app.tab_picture(vision::Picture {
            width: w as usize,
            height: h as usize,
            pixels: shot,
        });
        self.after_app(after);
        self.show(after);
    }

    // ------------------------------------------------------------ window

    /// Everything is on the screen, not just the trade requests.
    fn panel(&self) -> bool {
        self.visible && !self.app.small
    }

    fn toggle(&mut self, from_tray: bool, after: &mut Vec<After>) {
        if self.panel() {
            return self.hide(after);
        }
        // Until the first count there is nothing to see but the first steps.
        let counted = !self.app.stash.tabs.is_empty();
        if self.app.tab == Tab::Price && self.app.check.is_none() && counted {
            self.app.tab = Tab::Stash;
        }
        self.app.note = None;
        self.app.want_rates();
        self.show(after);
        if from_tray {
            self.activate(after);
        }
    }

    fn show(&mut self, after: &mut Vec<After>) {
        let (area, right_side) = match self.view() {
            Some(r) => {
                let mut p: POINT = unsafe { zeroed() };
                unsafe { GetCursorPos(&mut p) };
                (r, p.x > r.0 + r.2 / 2)
            }
            None => (work_area(), true),
        };
        self.app.check_updates(false);
        let (x, y, w, h) = area;
        let (scale, pw) = self.fit(h, false);
        if !self.panel() {
            // Beside the inventory or the stash, never on top of the item.
            let side = (h as f32 * SIDE) as i32;
            let gap = (8.0 * scale) as i32;
            let px = if right_side {
                x + w - side - gap - pw
            } else {
                x + side + gap
            };
            let beside = (
                px.clamp(x, x + (w - pw).max(0)),
                y + (h as f32 * 0.03) as i32,
            );
            // The monitor it was left on may be gone by now.
            let kept = self.app.cfg.place.filter(|p| on_screen(*p, pw, scale));
            self.origin = kept.unwrap_or(beside);
        }
        self.app.small = false;
        self.appear(after);
    }

    fn appear(&mut self, after: &mut Vec<After>) {
        self.visible = true;
        self.app.nap.sleep();
        unsafe {
            set_style(self.hwnd, WS_EX_TRANSPARENT, self.app.small);
            if self.app.small {
                SetTimer(self.hwnd, TIMER_NAP, 100, None);
            } else {
                KillTimer(self.hwnd, TIMER_NAP);
            }
        }
        self.set_esc();
        // A visible window counts as dragged if it stands anywhere else.
        let (x, y) = self.origin;
        let only_move = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(self.hwnd, null_mut(), x, y, 0, 0, only_move) };
        self.repaint(after);
        // The window may have to appear in a new place with the same content.
        self.present();
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// A sleeping window gets no mouse messages, so it has to look by itself
    /// where the mouse is. This only decides who gets the clicks.
    fn watch_mouse(&mut self, after: &mut Vec<After>) {
        if !self.visible || !self.app.small {
            unsafe { KillTimer(self.hwnd, TIMER_NAP) };
            return;
        }
        let mut p: POINT = unsafe { zeroed() };
        if unsafe { GetCursorPos(&mut p) } == 0 {
            return;
        }
        let at = self.to_ui(((p.x - self.origin.0) as f32, (p.y - self.origin.1) as f32));
        let down = |k: &VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(*k)) < 0 };
        let held = [VK_LBUTTON, VK_RBUTTON].iter().any(down);
        let was = self.app.nap.awake;
        if self.app.nap.mouse(at, held, Instant::now()) {
            let awake = self.app.nap.awake;
            if was != awake {
                unsafe { set_style(self.hwnd, WS_EX_TRANSPARENT, !awake) };
            }
            if was && !awake {
                self.tracking = false;
                self.pointer = pos2(-1.0, -1.0);
                self.events.push(Event::PointerGone);
            }
            self.repaint(after);
        }
    }

    /// The part of the surface that something is drawn on.
    fn width(&self) -> i32 {
        if self.app.small {
            ((ui::NARROW * self.scale).ceil() as i32).min(self.surface.w)
        } else {
            self.surface.w
        }
    }

    /// Makes the surface fit a game `h` pixels high. Returns the scale and the
    /// width of the window.
    fn fit(&mut self, h: i32, small: bool) -> (f32, i32) {
        let scale = (h as f32 / 1080.0).clamp(0.75, 3.0) * self.app.cfg.scale;
        let (pw, ph) = if small {
            (
                (ui::NARROW * scale).ceil() as i32,
                (h as f32 * 0.45).ceil() as i32,
            )
        } else {
            ((ui::WIDTH * scale).ceil() as i32, (h as f32 * 0.86) as i32)
        };
        if self.surface.w != pw || self.surface.h != ph {
            self.surface = Surface::new(pw, ph);
            self.drawn.clear();
        }
        self.scale = scale;
        (scale, pw)
    }

    /// The small window with trade requests. It comes by itself, so nothing
    /// may be read from the screen for it.
    fn show_deals(&mut self, after: &mut Vec<After>) {
        let (x, y, w, h) = self.game_rect().unwrap_or_else(work_area);
        let (scale, _) = self.fit(h, true);
        self.app.small = true;
        // Between the stash and the inventory, both may be open.
        let pw = self.width();
        let middle = (x + (w - pw) / 2, y + h / 10);
        let kept = self.app.cfg.deals_place;
        let kept = kept.filter(|p| on_screen(*p, pw, scale));
        self.origin = kept.unwrap_or(middle);
        self.events.clear();
        self.let_go();
        self.appear(after);
    }

    /// Looks into the log once a second while the player wants that.
    fn follow_deals(&mut self) {
        unsafe {
            if self.app.cfg.deals {
                SetTimer(self.hwnd, TIMER_DEALS, 1000, None);
            } else {
                KillTimer(self.hwnd, TIMER_DEALS);
                self.app.deals.stop();
            }
        }
    }

    fn hide(&mut self, after: &mut Vec<After>) {
        let had_focus = unsafe { GetForegroundWindow() } == self.hwnd;
        if had_focus && self.game_rect().is_some() {
            after.push(After::Focus(self.game));
        }
        if self.panel() && !self.restart && !self.app.deals.list.is_empty() {
            return self.show_deals(after);
        }
        self.app.small = false;
        self.visible = false;
        self.tracking = false;
        self.soon = false;
        self.events.clear();
        self.let_go();
        self.set_esc();
        unsafe {
            KillTimer(self.hwnd, TIMER_PAINT);
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Typing needs real keyboard focus; clicking around does not.
    fn activate(&mut self, after: &mut Vec<After>) {
        if unsafe { GetForegroundWindow() != self.hwnd || GetFocus() != self.hwnd } {
            unsafe { set_activatable(self.hwnd, true) };
            after.push(After::Focus(self.hwnd));
        }
    }

    /// A gaming mouse reports up to 1000 moves a second; 60 paints are enough.
    fn repaint_soon(&mut self) {
        if self.visible && !self.soon {
            self.soon = true;
            unsafe { SetTimer(self.hwnd, TIMER_PAINT, 15, None) };
        }
    }

    fn repaint(&mut self, after: &mut Vec<After>) {
        if !self.visible {
            return;
        }
        self.soon = false;
        // A click changes state that the same frame has already drawn. Run up
        // to 3 egui layout passes, but tessellate and rasterize only ONCE after
        // layout settles.
        let mut again = true;
        let mut textures_changed = false;
        let mut to_free = vec![];
        let mut last_out = None;
        for _ in 0..3 {
            let (want_again, out) = self.run_egui();
            again = want_again;
            if !out.textures_delta.set.is_empty() {
                textures_changed = true;
            }
            self.painter.set_textures(&out.textures_delta);
            if !out.textures_delta.free.is_empty() {
                to_free.push(out.textures_delta);
            }
            last_out = Some((out.shapes, out.pixels_per_point));
            self.after_app(after);
            if !again || !self.visible {
                break;
            }
        }
        if self.visible && self.app.small && self.app.deals.list.is_empty() {
            for delta in to_free {
                self.painter.free_textures(&delta);
            }
            return self.hide(after);
        }
        let mut dirty = false;
        if self.visible
            && let Some((shapes, ppp)) = last_out
        {
            let changed = textures_changed || shapes != self.drawn;
            if changed && !self.surface.bits.is_null() {
                self.drawn.clone_from(&shapes);
                let meshes = self.ctx.tessellate(shapes, ppp);
                let mut c = Canvas {
                    width: self.surface.w as usize,
                    height: self.surface.h as usize,
                    pixels: self.surface.pixels(),
                };
                self.painter.paint(&mut c, ppp, &meshes);
                dirty = true;
            }
        }
        for delta in to_free {
            self.painter.free_textures(&delta);
        }
        if self.visible {
            if dirty {
                self.present();
            }
            if again {
                // Smooth scrolling goes on over several frames.
                self.repaint_soon();
            }
            if self.ctx.wants_keyboard_input() || self.app.rebinding.is_some() {
                self.activate(after);
            }
            self.sync_hotkeys();
        }
    }

    /// Runs egui once without rasterizing yet. Returns whether another layout
    /// pass is wanted immediately, along with egui's `FullOutput`.
    fn run_egui(&mut self) -> (bool, egui::FullOutput) {
        let size = vec2(self.surface.w as f32, self.surface.h as f32) / self.scale;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(self.started.elapsed().as_secs_f64()),
            modifiers: modifiers(),
            events: std::mem::take(&mut self.events),
            focused: true,
            ..RawInput::default()
        };
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.native_pixels_per_point = Some(self.scale);
        }
        let app = &mut self.app;
        let out = self.ctx.run(input, |ctx| ui::show(ctx, app, size.y));
        self.cursor = out.platform_output.cursor_icon;
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                clip::set_text(self.hwnd, t);
            }
        }
        let delay = out
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|v| v.repaint_delay);
        let again = match delay {
            Some(d) if d.is_zero() => true,
            Some(d) if d.as_secs() < 3600 => {
                unsafe { SetTimer(self.hwnd, TIMER_PAINT, d.as_millis().max(15) as u32, None) };
                false
            }
            _ => false,
        };
        (again, out)
    }

    /// The player has chosen a file, or has changed their mind.
    fn picked(&mut self, file: Option<PathBuf>, after: &mut Vec<After>) {
        if let Some(f) = file {
            self.app.add_guide(&f);
            self.repaint(after);
        }
        if self.game_rect().is_some() {
            after.push(After::Focus(self.game));
        }
    }

    /// The player has let go of the window: it opens here from now on.
    fn dropped(&mut self, at: (i32, i32)) {
        if !self.visible {
            return;
        }
        self.origin = at;
        let width = self.width();
        if !on_screen(at, width, self.scale) {
            // Keep the title bar reachable on all 4 edges of the nearest monitor.
            let r = RECT {
                left: at.0,
                top: at.1,
                right: at.0 + width,
                bottom: at.1 + self.surface.h,
            };
            if let Some(m) = monitor(&r) {
                let keep_x = (80.0 * self.scale) as i32;
                let keep_y = (32.0 * self.scale) as i32;
                self.origin.0 = at.0.clamp(m.left - width + keep_x, m.right - keep_x);
                self.origin.1 = at.1.clamp(m.top, (m.bottom - keep_y).max(m.top));
            } else {
                self.origin.1 = at.1.max(0);
            }
            self.present();
        }
        if self.app.small {
            self.app.cfg.deals_place = Some(self.origin);
        } else {
            self.app.cfg.place = Some(self.origin);
        }
        let _ = store::save("config.json", &self.app.cfg);
    }

    fn present(&self) {
        let size = SIZE {
            cx: self.surface.w,
            cy: self.surface.h,
        };
        let src = POINT { x: 0, y: 0 };
        let dst = POINT {
            x: self.origin.0,
            y: self.origin.1,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &dst,
                &size,
                self.surface.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }

    fn after_app(&mut self, after: &mut Vec<After>) {
        for a in std::mem::take(&mut self.app.actions) {
            match a {
                Action::Close => self.hide(after),
                Action::Drag => after.push(After::Drag),
                Action::Open(what) => {
                    open(&what);
                }
                Action::PickGuide => after.push(After::PickGuide),
                Action::Say(line) => self.say(line, after),
                Action::Apply => {
                    if let Err(e) = store::save("config.json", &self.app.cfg) {
                        self.app.note = Some(format!("Настройки не сохранились: {e}"));
                    }
                    if self.visible {
                        let h = self.view().map_or_else(|| work_area().3, |r| r.3);
                        let old_w = self.surface.w;
                        self.fit(h, self.app.small);
                        if self.surface.w != old_w {
                            self.repaint_soon();
                        }
                    }
                    if self.hotkeys {
                        self.set_hotkeys(true);
                    }
                    self.follow_deals();
                }
                Action::Autostart(on) => {
                    set_autostart(on);
                    self.app.autostart = autostart();
                }
                Action::Restart => {
                    self.restart = true;
                    self.hide(after);
                    after.push(After::Destroy);
                }
                Action::Quit => after.push(After::Destroy),
            }
        }
        // The user may have dragged the window since the last frame.
        let mut r: RECT = unsafe { zeroed() };
        if self.visible
            && unsafe { IsWindowVisible(self.hwnd) != 0 && GetWindowRect(self.hwnd, &mut r) != 0 }
        {
            self.origin = (r.left, r.top);
        }
    }
}

/// The screen without the taskbar.
fn work_area() -> (i32, i32, i32, i32) {
    let mut r: RECT = unsafe { zeroed() };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0) };
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn corner(hwnd: HWND) -> Option<(i32, i32)> {
    let mut r: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some((r.left, r.top))
}

/// The monitor that shows most of it, or the nearest one.
fn monitor(r: &RECT) -> Option<RECT> {
    unsafe {
        let mut m: MONITORINFO = zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        let ok = GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut m) != 0;
        ok.then_some(m.rcMonitor)
    }
}

/// Is there enough of the window's title on some monitor to take hold of?
fn on_screen((x, y): (i32, i32), width: i32, scale: f32) -> bool {
    let part = |v: f32| (v * scale) as i32;
    let title = RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + part(40.0),
    };
    monitor(&title).is_some_and(|m| within(&title, &m, part(80.0)))
}

/// `title` is as high as the monitor `m` lets it be, and at least `least`
/// pixels of its width can be seen.
fn within(title: &RECT, m: &RECT, least: i32) -> bool {
    let wide = title.right.min(m.right) - title.left.max(m.left);
    wide >= least && title.top >= m.top && title.bottom <= m.bottom
}

fn program_folder(hwnd: HWND) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let ok = unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len);
        CloseHandle(p);
        ok != 0
    };
    let path = String::from_utf16_lossy(&path[..len as usize]);
    ok.then(|| Some(path.rsplit_once('\\')?.0.to_owned()))?
}

/// Virtual key and whether it goes down.
fn send_keys(keys: &[(VIRTUAL_KEY, bool)]) {
    let input: Vec<INPUT> = keys
        .iter()
        .map(|&(vk, press)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 },
                    dwFlags: if press { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    if !input.is_empty() {
        let size = size_of::<INPUT>() as i32;
        unsafe { SendInput(input.len() as u32, input.as_ptr(), size) };
    }
}

unsafe fn set_activatable(hwnd: HWND, on: bool) {
    unsafe { set_style(hwnd, WS_EX_NOACTIVATE, !on) }
}

unsafe fn set_style(hwnd: HWND, flag: WINDOW_EX_STYLE, on: bool) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flag = flag as isize;
        let new = if on { style | flag } else { style & !flag };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new);
    }
}

/// How many pixels every row begins with that are black. Without bars, or in
/// a dark place, it is nothing like the `expected` number.
fn black_bar(rows: &[Vec<u32>], expected: f32, slack: f32) -> i32 {
    let black = |c: &&u32| c.to_be_bytes()[1..].iter().all(|v| *v <= 2);
    let one = |r: &Vec<u32>| r.iter().take_while(black).count();
    let n = rows.iter().map(one).min().unwrap_or(0) as i32;
    if (n as f32 - expected).abs() < slack {
        n
    } else {
        0
    }
}

/// Copies a screen rectangle as `0xAARRGGBB` rows.
fn grab(x: i32, y: i32, w: i32, h: i32) -> Vec<u32> {
    let mut s = Surface::new(w, h);
    unsafe {
        let screen = GetDC(null_mut());
        BitBlt(s.dc, 0, 0, w, h, screen, x, y, SRCCOPY);
        ReleaseDC(null_mut(), screen);
        GdiFlush();
    }
    s.pixels().to_vec()
}

fn open(what: &str) {
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(what).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

/// The usual window for opening a file. Waits until it is closed.
fn pick_guide(owner: HWND) -> Option<PathBuf> {
    let filter = wide("Файлы гайда (*.build)\0*.build\0Все файлы\0*.*\0");
    let title = wide("Какой гайд загрузить?");
    let dir = folders().downloads;
    let dir = dir.map(|d| wide(&d.to_string_lossy()));
    let mut path = [0u16; 1024];
    let mut o: OPENFILENAMEW = unsafe { zeroed() };
    o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = owner;
    o.lpstrFilter = filter.as_ptr();
    o.lpstrTitle = title.as_ptr();
    o.lpstrInitialDir = dir.as_ref().map_or(null(), |d| d.as_ptr());
    o.lpstrFile = path.as_mut_ptr();
    o.nMaxFile = path.len() as u32;
    o.Flags =
        OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT;
    if unsafe { GetOpenFileNameW(&mut o) } == 0 {
        return None;
    }
    let len = path.iter().position(|c| *c == 0)?;
    Some(OsString::from_wide(&path[..len]).into())
}

/// Documents and downloads may have been moved to another drive.
fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut p: *mut u16 = null_mut();
        let ok = SHGetKnownFolderPath(id, 0, null_mut(), &mut p) == 0 && !p.is_null();
        let dir = ok.then(|| {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, len)))
        });
        CoTaskMemFree(p.cast());
        dir
    }
}

pub fn documents() -> Option<PathBuf> {
    known(&FOLDERID_Documents)
}

fn folders() -> Folders {
    Folders {
        game: documents().map(|d| d.join("My Games").join("Path of Exile 2")),
        downloads: known(&FOLDERID_Downloads),
    }
}

fn today() -> String {
    let t = unsafe {
        let mut t = zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

fn run_command() -> String {
    std::env::current_exe()
        .map(|p| format!("\"{}\"", p.display()))
        .unwrap_or_default()
}

fn autostart() -> bool {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut size = size_of_val(&buf) as u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(NAME).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        );
        // Another copy of the program does not count as "this one starts".
        r == ERROR_SUCCESS
            && String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)])
                == run_command()
    }
}

fn set_autostart(on: bool) {
    unsafe {
        if on {
            let v = wide(&run_command());
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN_KEY).as_ptr(),
                wide(NAME).as_ptr(),
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            );
        } else {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN_KEY).as_ptr(),
                wide(NAME).as_ptr(),
            );
        }
    }
}

/// The icon `build.rs` has put into the exe, in the size of the tray.
fn icon() -> HICON {
    const FIRST: *const u16 = 1 as _;
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        LoadImageW(GetModuleHandleW(null()), FIRST, IMAGE_ICON, w, h, 0)
    }
}

fn tray(hwnd: HWND, what: NOTIFY_ICON_MESSAGE) {
    unsafe {
        let mut d: NOTIFYICONDATAW = zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd;
        d.uID = 1;
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        if what == NIM_ADD {
            d.hIcon = icon();
            for (to, from) in d.szTip.iter_mut().zip(NAME.encode_utf16()) {
                *to = from;
            }
        }
        Shell_NotifyIconW(what, &d);
        // The tray has made a copy.
        DestroyIcon(d.hIcon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_out_of_reach_is_noticed() {
        let r = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let screen = r(0, 0, 1920, 1080);
        let at = |x, y| within(&r(x, y, x + 440, y + 40), &screen, 80);
        assert!(at(0, 0) && at(1480, 900));
        // Partly outside is fine as long as it can be pulled back.
        assert!(at(-350, 10) && at(1830, 10));
        assert!(!at(-400, 10) && !at(1900, 10));
        assert!(!at(500, -5) && !at(500, 1060));
    }

    #[test]
    fn black_bars_are_told_from_dark_places() {
        let row = |n: usize| {
            let mut r = vec![0xff00_0000; 1700];
            r[n..].fill(0xff30_2820);
            r
        };
        // 5120x1440 leaves 840 px on each side of 3440.
        let bar = |rows: &[Vec<u32>]| black_bar(rows, 840.0, 144.0);
        assert_eq!(bar(&[row(840), row(1100), row(840)]), 840);
        assert_eq!(bar(&[row(840), row(0)]), 0);
        assert_eq!(bar(&[row(1700), row(1700)]), 0);
        assert_eq!(bar(&[]), 0);
    }
}
