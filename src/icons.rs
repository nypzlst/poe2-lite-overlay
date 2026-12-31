//! Currency icons: fetched from the game's CDN once, then kept in `data/icons`.
//!
//! Only icons that are actually on screen are asked for.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::path::Path;
use std::ptr::{null, null_mut};
// The system library has a constant with the same name.
use std::result::Result::Ok;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;

use egui::{Color32, ColorImage, TextureHandle, TextureId, TextureOptions};
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

#[link(name = "ole32")]
unsafe extern "system" {
    fn CreateStreamOnHGlobal(
        hglobal: *mut c_void,
        fdeleteonrelease: i32,
        ppstm: *mut *mut c_void,
    ) -> i32;
}

use crate::http::Client;
use crate::store;

const HOST: &str = "web.poecdn.com";
/// Item art is a few kilobytes; anything much bigger is not an icon.
const MAX_BYTES: usize = 512 * 1024;
const MAX_SIDE: u32 = 512;
/// `PixelFormat32bppPARGB`: premultiplied, as the painter wants it.
const PARGB: i32 = 0x000e_200b;

struct Job {
    id: String,
    path: String,
    px: usize,
}

pub struct Loaded {
    id: String,
    px: usize,
    image: Option<ColorImage>,
}

enum State {
    /// Asked for, or not available at all: nothing to draw either way.
    Empty,
    Image(ColorImage),
    Ready(TextureHandle),
}

pub struct Icons {
    jobs: Sender<Job>,
    known: RefCell<HashMap<(String, usize), State>>,
}

impl Icons {
    pub fn new(done: impl Fn(Loaded) + Send + 'static) -> Self {
        let (jobs, inbox) = mpsc::channel();
        thread::spawn(move || worker(&inbox, &done));
        Self {
            jobs,
            known: RefCell::default(),
        }
    }

    pub fn put(&self, l: Loaded) {
        if let Some(i) = l.image {
            let key = (l.id, l.px);
            self.known.borrow_mut().insert(key, State::Image(i));
        }
    }

    /// The icon scaled to `px` pixels, if it is already here. One icon may be
    /// on screen in several sizes at once.
    pub fn get(&self, ctx: &egui::Context, id: &str, path: &str, px: usize) -> Option<TextureId> {
        let mut known = self.known.borrow_mut();
        let key = (id.to_owned(), px);
        let Some(s) = known.get_mut(&key) else {
            known.insert(key, State::Empty);
            let _ = self.jobs.send(Job {
                id: id.to_owned(),
                path: path.to_owned(),
                px,
            });
            return None;
        };
        if let State::Image(i) = s {
            let i = std::mem::take(i);
            *s = State::Ready(ctx.load_texture(id, i, TextureOptions::LINEAR));
        }
        match s {
            State::Ready(t) => Some(t.id()),
            _ => None,
        }
    }
}

/// Started on first use: many sessions never show an icon.
fn gdi() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 1,
        };
        unsafe { GdiplusStartup(&mut token, &input, null_mut()) == 0 }
    })
}

fn worker(inbox: &Receiver<Job>, done: &dyn Fn(Loaded)) {
    let mut http: Option<Arc<Client>> = None;
    for j in inbox {
        let image = gdi().then(|| load(&mut http, &j)).flatten();
        done(Loaded {
            id: j.id,
            px: j.px,
            image,
        });
    }
}

fn load(http: &mut Option<Arc<Client>>, j: &Job) -> Option<ColorImage> {
    // Comes from the network: must not leave its place.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if j.id.is_empty() || !j.id.chars().all(plain) {
        return None;
    }
    let dir = store::cache().join("icons");
    let file = dir.join(format!("{}.png", j.id));
    if let Some(i) = file.exists().then(|| decode(&file, j.px)).flatten() {
        return Some(i);
    }
    if http.is_none() {
        *http = Client::shared().ok();
    }
    let body = png(http.as_deref()?, &j.path).ok()??;
    if fs::create_dir_all(&dir).is_ok() {
        let tmp = file.with_extension("tmp");
        let _ = fs::write(&tmp, &body).and_then(|()| fs::rename(&tmp, &file));
    }
    let (w, h, all) = open_bytes(&body)?;
    Some(shrink(w, h, &all, j.px))
}

/// `Ok(None)` if the site has something else there, `Err` if it is out of
/// reach and asking again later makes sense.
fn png(http: &Client, path: &str) -> Result<Option<Vec<u8>>, String> {
    if !path.starts_with("/gen/image/") {
        return Ok(None);
    }
    let r = http.get_limit(HOST, path, MAX_BYTES)?;
    match r.status {
        200 => {
            let ok = r.body.len() <= MAX_BYTES && r.body.starts_with(b"\x89PNG");
            Ok(ok.then_some(r.body))
        }
        404 => Ok(None),
        s => Err(format!("сайт с картинками ответил {s}")),
    }
}

/// A picture in its own size: `(width, height, 0xAARRGGBB premultiplied)`.
/// Decodes PNG bytes directly in memory via `CreateStreamOnHGlobal` + GDI+,
/// avoiding hundreds of temporary disk writes and antivirus scans.
pub fn fetch(http: &Client, path: &str) -> Result<Option<(usize, usize, Vec<u32>)>, String> {
    let Some(body) = png(http, path)? else {
        return Ok(None);
    };
    Ok(gdi().then(|| open_bytes(&body)).flatten())
}

fn decode(file: &Path, px: usize) -> Option<ColorImage> {
    let (w, h, all) = open(file)?;
    Some(shrink(w, h, &all, px))
}

/// Decodes a PNG buffer in memory using Windows GDI+ (`IStream`).
fn open_bytes(data: &[u8]) -> Option<(usize, usize, Vec<u32>)> {
    if data.is_empty() || data.len() > MAX_BYTES {
        return None;
    }
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if hmem.is_null() {
            return None;
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            GlobalFree(hmem);
            return None;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        GlobalUnlock(hmem);
        let mut stream: *mut c_void = null_mut();
        // `fDeleteOnRelease = 1` transfers ownership of `hmem` to the IStream.
        if CreateStreamOnHGlobal(hmem, 1, &raw mut stream) != 0 || stream.is_null() {
            GlobalFree(hmem);
            return None;
        }
        let mut bmp = null_mut();
        let status = GdipCreateBitmapFromStream(stream, &mut bmp);
        let image = (status == 0 && !bmp.is_null())
            .then(|| pixels(bmp))
            .flatten();
        if !bmp.is_null() {
            GdipDisposeImage(bmp.cast());
        }
        let vt = *(stream as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*vt.add(2));
        release(stream);
        image
    }
}

/// Reads a PNG with the decoder Windows already has.
fn open(file: &Path) -> Option<(usize, usize, Vec<u32>)> {
    let name: Vec<u16> = file.to_str()?.encode_utf16().chain([0]).collect();
    unsafe {
        let mut bmp = null_mut();
        if GdipCreateBitmapFromFile(name.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return None;
        }
        let image = pixels(bmp);
        GdipDisposeImage(bmp.cast());
        image
    }
}

unsafe fn pixels(bmp: *mut GpBitmap) -> Option<(usize, usize, Vec<u32>)> {
    unsafe {
        let (mut w, mut h) = (0, 0);
        GdipGetImageWidth(bmp.cast(), &mut w);
        GdipGetImageHeight(bmp.cast(), &mut h);
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return None;
        }
        let mut d: BitmapData = std::mem::zeroed();
        let mode = ImageLockModeRead as u32;
        if GdipBitmapLockBits(bmp, null(), mode, PARGB, &mut d) != 0 {
            return None;
        }
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as isize {
            let row = d.Scan0.cast::<u8>().offset(y * d.Stride as isize);
            out.extend_from_slice(std::slice::from_raw_parts(row.cast::<u32>(), w as usize));
        }
        GdipBitmapUnlockBits(bmp, &mut d);
        Some((w as usize, h as usize, out))
    }
}

/// Area average into a `px` square, keeping the proportions. Scaling once
/// here keeps small icons sharp and lets the painter copy them 1:1.
fn shrink(w: usize, h: usize, src: &[u32], px: usize) -> ColorImage {
    let step = w.max(h) as f32 / px as f32;
    let (ox, oy) = (
        (px as f32 * step - w as f32) / 2.0,
        (px as f32 * step - h as f32) / 2.0,
    );
    let mut out = Vec::with_capacity(px * px);
    for y in 0..px {
        for x in 0..px {
            let (x0, y0) = (x as f32 * step - ox, y as f32 * step - oy);
            let mut sum = [0.0f32; 4];
            for sy in y0.floor().max(0.0) as usize..((y0 + step).ceil().max(0.0) as usize).min(h) {
                for sx in
                    x0.floor().max(0.0) as usize..((x0 + step).ceil().max(0.0) as usize).min(w)
                {
                    let part = |s: usize, a: f32| {
                        ((s as f32 + 1.0).min(a + step) - (s as f32).max(a)).max(0.0)
                    };
                    let k = part(sx, x0) * part(sy, y0);
                    for (s, b) in sum.iter_mut().zip(src[sy * w + sx].to_be_bytes()) {
                        *s += k * f32::from(b);
                    }
                }
            }
            let [a, r, g, b] = sum.map(|v| (v / (step * step) + 0.5) as u8);
            out.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new([px, px], out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_evenly_and_keeps_proportions() {
        let i = shrink(4, 4, &[0xff80_4020; 16], 2);
        assert_eq!(i.size, [2, 2]);
        assert!(
            i.pixels
                .iter()
                .all(|p| *p == Color32::from_rgb(0x80, 0x40, 0x20))
        );
        // A tall picture gets transparent sides.
        let i = shrink(2, 4, &[0xffff_ffff; 8], 4);
        assert_eq!(i.pixels[0], Color32::TRANSPARENT);
        assert_eq!(i.pixels[1], Color32::WHITE);
        assert_eq!(i.pixels[3], Color32::TRANSPARENT);
    }
}
