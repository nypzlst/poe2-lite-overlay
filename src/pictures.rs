//! What every tradable stack looks like: tiny prints of the game's icons.
//!
//! The icons come from the game's CDN once; only a 16×16 print of each stays
//! on disk. A cell of the stash is compared with all of them.

use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use crate::http::Client;
use crate::icons;
use crate::store;
use crate::vision::Picture;

pub const SIDE: usize = 16;
const BYTES: usize = SIDE * SIDE * 3;
const FILE: &str = "pictures.bin";
/// Background the game paints behind every item.
pub const NAVY: [u8; 3] = [3, 4, 28];
/// Enough to see that it is the same picture, even under a long number:
/// real matches reach 0.88 and more, foreign items stay below 0.67.
const ALIKE: f32 = 0.8;
/// Pictures more alike than this cannot be told apart in the stash. There are
/// recolours at 0.96 that still can.
const TWINS: f32 = 0.993;

/// Colours of a square, top to bottom, left to right.
pub type Raw = [u8; BYTES];

/// The stack size and the tier mark lie over the picture.
fn hidden(x: usize, y: usize) -> bool {
    (y < 6 && x < 10) || (y >= 10 && x >= 11)
}

/// Brightness and contrast differ between screens, so only the shape counts.
fn shape(raw: &Raw) -> Vec<f32> {
    let mut v: Vec<f32> = (0..SIDE * SIDE)
        .filter(|i| !hidden(i % SIDE, i / SIDE))
        .flat_map(|i| raw[i * 3..i * 3 + 3].iter().map(|c| f32::from(*c)))
        .collect();
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|c| *c -= mean);
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-3);
    v.iter_mut().for_each(|c| *c /= len);
    v
}

/// Area average of a square piece of anything into a print.
pub fn print(x0: f32, y0: f32, side: f32, at: impl Fn(i32, i32) -> [f32; 3]) -> Raw {
    let step = side / SIDE as f32;
    let part = |i: i32, a: f32| ((i as f32 + 1.0).min(a + step) - (i as f32).max(a)).max(0.0);
    let mut out = [0; BYTES];
    for (i, px) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = x0 + (i % SIDE) as f32 * step;
        let y = y0 + (i / SIDE) as f32 * step;
        let mut sum = [0.0; 3];
        for sy in y.floor() as i32..(y + step).ceil() as i32 {
            for sx in x.floor() as i32..(x + step).ceil() as i32 {
                let k = part(sx, x) * part(sy, y);
                for (s, c) in sum.iter_mut().zip(at(sx, sy)) {
                    *s += k * c;
                }
            }
        }
        for (p, s) in px.iter_mut().zip(sum) {
            *p = (s / (step * step) + 0.5) as u8;
        }
    }
    out
}

/// A square of the screenshot, given by its centre.
pub fn cell(p: &Picture, cx: f32, cy: f32, side: f32) -> Raw {
    print(cx - side / 2.0, cy - side / 2.0, side, |x, y| {
        p.at(x, y).map(f32::from)
    })
}

/// An icon the way the stash shows it. `src` is premultiplied `0xAARRGGBB`.
fn icon(side: usize, src: &[u32]) -> Raw {
    print(0.0, 0.0, side as f32, |x, y| {
        let [a, r, g, b] = src[y as usize * side + x as usize].to_be_bytes();
        let back = 1.0 - f32::from(a) / 255.0;
        let mut i = NAVY.into_iter();
        [r, g, b].map(|c| f32::from(c) + back * f32::from(i.next().unwrap_or(0)))
    })
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

struct Known {
    ids: Vec<String>,
    shape: Vec<f32>,
}

/// What a cell shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// Trade ids drawn with this picture. Different currencies may share one.
    pub ids: Vec<String>,
    pub score: f32,
    /// Nothing else comes close.
    pub sure: bool,
}

#[derive(Default)]
pub struct Book {
    known: Vec<Known>,
}

impl Book {
    pub fn new(prints: impl IntoIterator<Item = (Vec<String>, Raw)>) -> Self {
        let mut known: Vec<Known> = vec![];
        for (ids, raw) in prints {
            let shape = shape(&raw);
            match known.iter_mut().find(|k| dot(&k.shape, &shape) > TWINS) {
                Some(k) => k.ids.extend(ids),
                None => known.push(Known { ids, shape }),
            }
        }
        Self { known }
    }

    /// Looks around the expected place: a special tab may be drawn a pixel or
    /// two away from it.
    pub fn find(&self, p: &Picture, cx: f32, cy: f32, side: f32) -> Option<Match> {
        let look = |dx: f32, dy: f32| {
            let s = shape(&cell(p, cx + dx, cy + dy, side));
            move |k: &Known| dot(&k.shape, &s)
        };
        let first = look(0.0, 0.0);
        let mut best: Vec<(f32, &Known)> = self.known.iter().map(|k| (first(k), k)).collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        best.truncate(8);
        // Fast path: an already-crisp centre match with clear separation does
        // not need all 25 sub-pixel shifts.
        if let Some([(score, top), (next, _)]) = best.first_chunk::<2>()
            && *score >= 0.94
            && (1.0 - *next) > (1.0 - *score) * 1.5
        {
            return Some(Match {
                ids: top.ids.clone(),
                score: *score,
                sure: true,
            });
        }
        let step = (side / 34.0).max(0.5);
        for i in 0..25 {
            if i == 12 {
                continue; // (0, 0) was already evaluated above
            }
            let (dx, dy) = ((i % 5) as f32 - 2.0, (i / 5) as f32 - 2.0);
            let near = look(dx * step, dy * step);
            for (score, k) in &mut best {
                *score = score.max(near(k));
            }
        }
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        let [(score, top), (next, _)] = *best.first_chunk::<2>()?;
        (score >= ALIKE).then(|| Match {
            ids: top.ids.clone(),
            score,
            sure: (1.0 - next) > (1.0 - score) * 1.2,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }
}

/// `(path of the picture, trade ids that use it)`.
pub type Wanted = Vec<(String, Vec<String>)>;

fn read(b: &[u8]) -> Option<HashMap<String, Raw>> {
    let mut rest = b;
    let mut out = HashMap::new();
    while !rest.is_empty() {
        let (n, tail) = rest.split_first_chunk::<2>()?;
        let n = usize::from(u16::from_le_bytes(*n));
        let (path, tail) = tail.split_at_checked(n)?;
        let (raw, tail) = tail.split_first_chunk::<BYTES>()?;
        out.insert(String::from_utf8(path.to_vec()).ok()?, *raw);
        rest = tail;
    }
    Some(out)
}

fn write(all: &HashMap<String, Raw>) -> Vec<u8> {
    let mut out = vec![];
    for (path, raw) in all {
        out.extend((path.len() as u16).to_le_bytes());
        out.extend(path.as_bytes());
        out.extend(raw);
    }
    out
}

/// The book from disk, if it knows every wanted picture.
pub fn kept(want: &Wanted) -> Option<Book> {
    let have = read(&fs::read(store::cache().join(FILE)).ok()?)?;
    let all = want.iter().all(|(p, _)| have.contains_key(p));
    all.then(|| book(want, &have))
}

fn book(want: &Wanted, have: &HashMap<String, Raw>) -> Book {
    // An all-zero print marks a picture that is not one cell large.
    Book::new(want.iter().filter_map(|(p, ids)| {
        let raw = have.get(p).filter(|r| r.iter().any(|c| *c != 0))?;
        Some((ids.clone(), *raw))
    }))
}

/// Fetches the missing pictures; `tell` gets `(done, of)`.
pub fn load(want: &Wanted, tell: &(dyn Fn(usize, usize) + Sync)) -> Result<Book, String> {
    let file = store::cache().join(FILE);
    let mut have = fs::read(&file)
        .ok()
        .and_then(|b| read(&b))
        .unwrap_or_default();
    have.retain(|p, _| want.iter().any(|(w, _)| w == p));
    let missing: Vec<&String> = want
        .iter()
        .map(|(p, _)| p)
        .filter(|p| !have.contains_key(*p))
        .collect();
    let http = Client::shared()?;
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let results: Mutex<Vec<(String, Raw)>> = Mutex::new(Vec::with_capacity(missing.len()));
    let failed: Mutex<Option<String>> = Mutex::new(None);
    let workers = missing.len().clamp(1, 6);
    thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&path) = missing.get(i) else {
                        break;
                    };
                    match icons::fetch(&http, path) {
                        Ok(Some((w, h, px))) if w == h => {
                            if let Ok(mut g) = results.lock() {
                                g.push((path.clone(), icon(w, &px)));
                            }
                        }
                        Ok(_) => {
                            if let Ok(mut g) = results.lock() {
                                g.push((path.clone(), [0; BYTES]));
                            }
                        }
                        Err(e) => {
                            stop.store(true, Ordering::Relaxed);
                            if let Ok(mut f) = failed.lock()
                                && f.is_none()
                            {
                                *f = Some(e);
                            }
                            break;
                        }
                    }
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 8 == 0 || n == missing.len() {
                        tell(n, missing.len());
                    }
                }
            });
        }
    });
    if let Ok(mut g) = results.lock() {
        for (p, raw) in g.drain(..) {
            have.insert(p, raw);
        }
    }
    let failed = failed.into_inner().ok().flatten();
    // What has arrived is kept even if the connection broke.
    let tmp = file.with_extension("tmp");
    let _ = fs::write(&tmp, write(&have)).and_then(|()| store::rename_retry(&tmp, &file));
    match failed {
        Some(e) => Err(e),
        None => Ok(book(want, &have)),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A made-up icon: soft blobs whose places follow from the seed.
    pub fn drawing(seed: u32) -> Vec<u32> {
        let mut n = seed.wrapping_mul(2_654_435_761) | 1;
        let mut next = move |m: u32| {
            n ^= n << 13;
            n ^= n >> 17;
            n ^= n << 5;
            n % m
        };
        let spots: Vec<[f32; 6]> = (0..7)
            .map(|_| {
                [
                    12.0 + next(40) as f32,
                    12.0 + next(40) as f32,
                    5.0 + next(12) as f32,
                    next(256) as f32,
                    next(256) as f32,
                    next(256) as f32,
                ]
            })
            .collect();
        (0..64 * 64)
            .map(|i| {
                let (x, y) = ((i % 64) as f32, (i / 64) as f32);
                let hit = spots
                    .iter()
                    .rev()
                    .find(|s| (x - s[0]).hypot(y - s[1]) < s[2]);
                hit.map_or(0, |s| {
                    u32::from_be_bytes([255, s[3] as u8, s[4] as u8, s[5] as u8])
                })
            })
            .collect()
    }

    pub fn made_up(ids: &[&str]) -> Book {
        Book::new(ids.iter().enumerate().map(|(i, id)| {
            let raw = icon(64, &drawing(i as u32 + 1));
            (id.split('|').map(str::to_owned).collect(), raw)
        }))
    }

    #[test]
    fn file_survives_a_round_trip_and_damage_is_noticed() {
        let raw = icon(64, &drawing(3));
        let all: HashMap<_, _> = [("/gen/a.png".to_owned(), raw), ("/b".into(), [7; BYTES])].into();
        let bytes = write(&all);
        assert_eq!(read(&bytes).unwrap(), all);
        assert!(read(&bytes[..bytes.len() - 1]).is_none());
        assert!(read(&[9, 9, 1]).is_none());
    }

    #[test]
    fn transparent_parts_show_the_background() {
        let raw = icon(2, &[0; 4]);
        assert_eq!(raw[..3], NAVY);
    }
}
