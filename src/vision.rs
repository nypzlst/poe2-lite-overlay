//! Reads stack counts from a screenshot of the stash: white digits with a
//! black outline in the top-left corner of every cell.
//!
//! The currency tab has a fixed layout, so there only digits have to be
//! recognised; the other tabs are in `tabs`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Slot positions were measured at this window height; the UI scales with it.
pub const BASE: f32 = 1080.0;
const GW: usize = 8;
const GH: usize = 12;
/// Brightness from which a pixel can belong to a digit. Low values glue
/// neighbours together, high ones break thin strokes, so all are tried.
const WHITE: [u8; 4] = [112, 130, 150, 175];
/// Similarity needed to accept a digit; real matches score 0.97 and more,
/// the closest wrong digit stays around 0.7.
const SURE: f32 = 0.85;
const MAYBE: f32 = 0.6;

/// Centre of every slot and the trade id of the currency it holds.
pub const SLOTS: [(i32, i32, &str); 37] = [
    (63, 179, "transmute"),
    (124, 179, "greater-orb-of-transmutation"),
    (185, 179, "perfect-orb-of-transmutation"),
    (63, 247, "aug"),
    (124, 247, "greater-orb-of-augmentation"),
    (185, 247, "perfect-orb-of-augmentation"),
    (63, 315, "regal"),
    (124, 315, "greater-regal-orb"),
    (185, 315, "perfect-regal-orb"),
    (63, 382, "exalted"),
    (124, 382, "greater-exalted-orb"),
    (185, 382, "perfect-exalted-orb"),
    (63, 450, "chaos"),
    (124, 450, "greater-chaos-orb"),
    (185, 450, "perfect-chaos-orb"),
    (266, 179, "alch"),
    (334, 179, "vaal"),
    (401, 179, "annul"),
    (266, 247, "chance"),
    (334, 247, "fracturing-orb"),
    (401, 247, "divine"),
    (300, 315, "mirror"),
    (368, 315, "hinekoras-lock"),
    (481, 179, "lesser-jewellers-orb"),
    (543, 179, "greater-jewellers-orb"),
    (603, 179, "perfect-jewellers-orb"),
    (603, 247, "artificers"),
    (469, 335, "etcher"),
    (536, 335, "scrap"),
    (603, 335, "whetstone"),
    (536, 403, "bauble"),
    (603, 403, "gcp"),
    (603, 490, "wisdom"),
    (232, 578, "transmutation-shard"),
    (300, 578, "regal-shard"),
    (367, 578, "chance-shard"),
    (434, 578, "artificers-shard"),
];

pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// `0xAARRGGBB`
    pub pixels: Vec<u32>,
}

impl Picture {
    /// Outside the picture its edge goes on.
    pub fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        let [_, r, g, b] = self.pixels[y * self.width + x].to_be_bytes();
        [r, g, b]
    }

    /// Reads what `store::save_picture` has written.
    pub fn from_bmp(b: &[u8]) -> Option<Self> {
        let n = |i: usize| Some(i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
        let (from, w, h) = (n(10)? as usize, n(18)?, n(22)?);
        // Only its own kind: 32 bits, rows from top to bottom.
        if !b.starts_with(b"BM") || b.get(28)? != &32 || w <= 0 || h >= 0 {
            return None;
        }
        let (width, height) = (w as usize, h.unsigned_abs() as usize);
        let data = b.get(from..from + width * height * 4)?;
        Some(Self {
            width,
            height,
            pixels: data
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glyph {
    pub digit: u8,
    pub w: u8,
    pub h: u8,
    pub px: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Number {
    pub count: u32,
    /// False when a digit looked unfamiliar and the user should check it.
    pub sure: bool,
    /// Kept so that a corrected number can teach new digits.
    pub glyphs: Vec<Glyph>,
}

/// A piece of the picture in its own pixels: resampling would blur away the
/// thin strokes, so only the thresholds are scaled, never the image.
struct Patch<'a> {
    p: &'a Picture,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl<'a> Patch<'a> {
    /// Takes reference coordinates; `k` is the scale of the picture.
    fn cut(p: &'a Picture, k: f32, x: i32, y: i32, w: i32, h: i32) -> Self {
        let at = |v: i32| (v as f32 * k).round() as i32;
        Self {
            p,
            x: at(x),
            y: at(y),
            w: at(w).max(1),
            h: at(h).max(1),
        }
    }

    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        self.p.at(self.x + x, self.y + y)
    }

    /// The weakest channel: high only for white and grey.
    fn white(&self, x: i32, y: i32) -> u8 {
        self.at(x, y).into_iter().min().unwrap_or(0)
    }

    /// Mean whiteness of a box; a one-pixel box is bilinear sampling.
    fn mean(&self, cx: f32, cy: f32, w: f32, h: f32) -> u8 {
        let (x0, y0, x1, y1) = (cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0);
        let part = |i: i32, a: f32, b: f32| ((i as f32 + 1.0).min(b) - (i as f32).max(a)).max(0.0);
        let mut sum = 0.0;
        for y in y0.floor() as i32..y1.ceil() as i32 {
            for x in x0.floor() as i32..x1.ceil() as i32 {
                sum += part(x, x0, x1) * part(y, y0, y1) * f32::from(self.white(x, y));
            }
        }
        (sum / (w * h) + 0.5) as u8
    }

    fn brightness(&self) -> u32 {
        let all = (0..self.h).flat_map(|y| (0..self.w).map(move |x| (x, y)));
        let sum: u32 = all
            .map(|(x, y)| self.at(x, y).iter().map(|v| u32::from(*v)).sum::<u32>())
            .sum();
        sum / (self.w * self.h) as u32
    }
}

#[derive(Clone, Copy)]
struct Blob {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    size: usize,
}

fn blobs(p: &Patch<'_>, white: u8) -> Vec<Blob> {
    let mut on: BTreeSet<(i32, i32)> = (0..p.h)
        .flat_map(|y| (0..p.w).map(move |x| (x, y)))
        .filter(|&(x, y)| p.white(x, y) >= white)
        .collect();
    let mut out = vec![];
    while let Some(first) = on.pop_first() {
        let mut b = Blob {
            x0: first.0,
            y0: first.1,
            x1: first.0 + 1,
            y1: first.1 + 1,
            size: 0,
        };
        let mut todo = vec![first];
        while let Some((x, y)) = todo.pop() {
            b.size += 1;
            (b.x0, b.y0) = (b.x0.min(x), b.y0.min(y));
            (b.x1, b.y1) = (b.x1.max(x + 1), b.y1.max(y + 1));
            for d in 0..9 {
                let q = (x + d % 3 - 1, y + d / 3 - 1);
                if on.remove(&q) {
                    todo.push(q);
                }
            }
        }
        out.push(b);
    }
    out.sort_by_key(|b| b.x0);
    out
}

fn glyph(p: &Patch<'_>, b: &Blob, k: f32) -> Glyph {
    let (w, h) = ((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
    let (cw, ch) = (w / GW as f32, h / GH as f32);
    let mut px = Vec::with_capacity(GW * GH);
    for j in 0..GH {
        for i in 0..GW {
            let x = b.x0 as f32 + (i as f32 + 0.5) * cw;
            let y = b.y0 as f32 + (j as f32 + 0.5) * ch;
            px.push(p.mean(x, y, cw.max(1.0), ch.max(1.0)));
        }
    }
    Glyph {
        digit: 0,
        w: (w / k).round() as u8,
        h: (h / k).round() as u8,
        px,
    }
}

/// Correlation of two glyphs, lowered when their proportions differ.
fn similarity(a: &Glyph, b: &Glyph) -> f32 {
    let mean = |g: &Glyph| g.px.iter().map(|v| f32::from(*v)).sum::<f32>() / g.px.len() as f32;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.px.iter().zip(&b.px) {
        let (x, y) = (f32::from(*x) - ma, f32::from(*y) - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    let shape = f32::from(a.w.abs_diff(b.w).saturating_sub(1)) * 0.1
        + f32::from(a.h.abs_diff(b.h).saturating_sub(1)) * 0.05;
    ab / (aa * bb).sqrt().max(1.0) - shape
}

pub struct Reader {
    known: Vec<Glyph>,
    learned: usize,
}

impl Reader {
    pub fn new(learned: Vec<Glyph>) -> Self {
        let mut known: Vec<Glyph> =
            serde_json::from_str(include_str!("../assets/digits.json")).expect("bundled digits");
        let n = learned.len();
        known.extend(
            learned
                .into_iter()
                .filter(|g| g.px.len() == GW * GH && g.digit < 10),
        );
        Self { known, learned: n }
    }

    pub fn learned(&self) -> &[Glyph] {
        &self.known[self.known.len() - self.learned..]
    }

    fn classify(&self, g: &Glyph) -> (u8, f32) {
        self.known
            .iter()
            .map(|k| (k.digit, similarity(g, k)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 0.0))
    }

    /// The number of a cell given by its centre in the picture. `k` is the
    /// scale of the digits against a 1080 px high window.
    pub fn number(&self, p: &Picture, cx: f32, cy: f32, k: f32) -> Option<Number> {
        // Wide enough for five digits; origin 24 px up and left of the centre.
        let patch = Patch {
            p,
            x: (cx - 24.0 * k).round() as i32,
            y: (cy - 24.0 * k).round() as i32,
            w: (40.0 * k).round() as i32,
            h: (20.0 * k).round() as i32,
        };
        WHITE
            .into_iter()
            .filter_map(|w| self.number_at(&patch, k, w))
            .max_by_key(|r| (r.sure, r.glyphs.len()))
    }

    fn number_at(&self, patch: &Patch<'_>, k: f32, white: u8) -> Option<Number> {
        let gap = (2.0 * k).round() as i32;
        let (mut count, mut sure) = (0u32, true);
        let mut glyphs: Vec<Glyph> = vec![];
        let mut end = 0;
        for b in blobs(patch, white) {
            let (w, h) = ((b.x1 - b.x0) as f32 / k, (b.y1 - b.y0) as f32 / k);
            let near = if glyphs.is_empty() {
                b.x0 as f32 <= 9.0 * k
            } else {
                b.x0 - end <= gap
            };
            if !near && !glyphs.is_empty() {
                break;
            }
            // The thinnest digit, "1", is 9 px tall and covers 19 pixels.
            if !near
                || !(7.5..=13.5).contains(&h)
                || w > 9.5
                || (b.size as f32) < 14.0 * k * k
                || b.y0 as f32 > 8.0 * k
            {
                continue;
            }
            let mut g = glyph(patch, &b, k);
            let (digit, score) = self.classify(&g);
            if score < MAYBE {
                // Either an unknown digit or a bright piece of the icon. Next
                // to a number it may be a lost digit: never trust the rest.
                sure &= glyphs.is_empty();
                if !outlined(patch, &b) {
                    continue;
                }
                sure = false;
            }
            sure &= score >= SURE;
            g.digit = digit;
            count = count * 10 + u32::from(digit);
            end = b.x1;
            glyphs.push(g);
            if glyphs.len() == 5 {
                break;
            }
        }
        (!glyphs.is_empty()).then_some(Number {
            count,
            sure,
            glyphs,
        })
    }

    /// The user corrected a number: remember digits we got wrong or barely
    /// recognised. Returns true if there is something new to save.
    pub fn learn(&mut self, r: &Number, actual: u32) -> bool {
        let digits: Vec<u8> = actual.to_string().bytes().map(|b| b - b'0').collect();
        if digits.len() != r.glyphs.len() {
            return false;
        }
        let mut new = false;
        for (g, d) in r.glyphs.iter().zip(digits) {
            let (seen, score) = self.classify(g);
            if (seen != d || score < SURE) && self.learned < 60 {
                self.known.push(Glyph {
                    digit: d,
                    ..g.clone()
                });
                self.learned += 1;
                new = true;
            }
        }
        new
    }
}

/// Digits have a dark rim; highlights on an icon do not.
fn outlined(p: &Patch<'_>, b: &Blob) -> bool {
    let rim: Vec<u8> = (b.y0..b.y1)
        .flat_map(|y| [(b.x0 - 1, y), (b.x1, y)])
        .map(|(x, y)| p.white(x, y))
        .collect();
    rim.iter().filter(|v| **v < 60).count() * 4 >= rim.len() * 3
}

/// How far the tab may sit from where it is expected.
const SLACK: i32 = 6;

/// Brightness of a slot's four frame lines above the dark area inside it.
fn frame(p: &Picture, k: f32, x: i32, y: i32) -> [i32; 4] {
    let light = |x, y, w, h| Patch::cut(p, k, x, y, w, h).brightness() as i32;
    let inside = light(x - 26, y - 25, 3, 3);
    [
        light(x - 29, y - 18, 2, 36),
        light(x + 28, y - 18, 1, 36),
        light(x - 18, y - 29, 36, 2),
        light(x - 18, y + 28, 36, 1),
    ]
    .map(|v| v - inside)
}

/// Finds the tab by the frames of its slots. Returns its shift from the
/// expected place, or `None` if this is some other screen. `down` is how much
/// lower than usual the whole tab hangs.
pub fn locate(p: &Picture, down: i32) -> Option<(i32, i32)> {
    let k = p.height as f32 / BASE;
    let score = |dx: i32, dy: i32| -> i32 {
        let lines = SLOTS
            .iter()
            .flat_map(|&(x, y, _)| frame(p, k, x + dx, y + dy));
        lines.map(|v| v.clamp(-150, 150)).sum()
    };
    let (dx, dy) = (-SLACK..=SLACK)
        .flat_map(|dy| (-SLACK..=SLACK).map(move |dx| (dx, dy + down)))
        .max_by_key(|&(dx, dy)| (score(dx, dy), -(dx.abs() + (dy - down).abs())))?;
    let framed = SLOTS
        .iter()
        .filter(|&&(x, y, _)| {
            let lines = frame(p, k, x + dx, y + dy);
            lines.iter().filter(|v| **v > 20).count() >= 3
        })
        .count();
    // A tooltip or the cursor may cover a few slots.
    (framed * 4 >= SLOTS.len() * 3).then_some((dx, dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inverse of `glyph`: bilinear, or thin strokes would fall apart.
    fn sample(g: &Glyph, x: i32, y: i32) -> u8 {
        let pos = |v: i32, n: usize, size: u8| {
            let f = (v as f32 + 0.5) * n as f32 / f32::from(size) - 0.5;
            let f = f.clamp(0.0, n as f32 - 1.0);
            (f as usize, (f as usize + 1).min(n - 1), f.fract())
        };
        let ((x0, x1, u), (y0, y1, v)) = (pos(x, GW, g.w), pos(y, GH, g.h));
        let at = |x: usize, y: usize| f32::from(g.px[y * GW + x]);
        let top = at(x0, y0) * (1.0 - u) + at(x1, y0) * u;
        let low = at(x0, y1) * (1.0 - u) + at(x1, y1) * u;
        (top * (1.0 - v) + low * v) as u8
    }

    /// Paints a tab with the bundled glyphs at the given window height.
    fn tab(height: usize, counts: &[(usize, u32)]) -> Picture {
        let k = height as f32 / BASE;
        let r = Reader::new(vec![]);
        let (w, h) = (670, BASE as usize);
        let mut base = vec![[14u8, 12, 10]; w * h];
        let mut set = |x: i32, y: i32, c: [u8; 3]| base[y as usize * w + x as usize] = c;
        for (i, &(cx, cy, _)) in SLOTS.iter().enumerate() {
            for d in -29..=28 {
                for (x, y) in [
                    (cx - 29, cy + d),
                    (cx - 28, cy + d),
                    (cx + 28, cy + d),
                    (cx + d, cy - 29),
                    (cx + d, cy - 28),
                    (cx + d, cy + 28),
                ] {
                    set(x, y, [86, 76, 58]);
                }
            }
            let Some((_, n)) = counts.iter().find(|(s, _)| *s == i) else {
                continue;
            };
            for y in -27..27 {
                for x in -27..27 {
                    set(cx + x, cy + y, [0, 0, 40]);
                }
            }
            let mut x = cx - 20;
            for b in n.to_string().bytes() {
                let g = r.known.iter().find(|g| g.digit == b - b'0').unwrap();
                for gy in 0..i32::from(g.h) {
                    for gx in 0..i32::from(g.w) {
                        let v = sample(g, gx, gy);
                        set(x + gx, cy - 20 + gy, [v, v, v.max(40)]);
                    }
                }
                x += i32::from(g.w) + 1;
            }
        }
        let (pw, ph) = ((w as f32 * k) as usize, height);
        let pixels = (0..ph)
            .flat_map(|y| (0..pw).map(move |x| (x, y)))
            .map(|(x, y)| {
                let at = |v: usize, max: usize| (((v as f32 + 0.5) / k) as usize).min(max - 1);
                let [r, g, b] = base[at(y, h) * w + at(x, w)];
                u32::from_be_bytes([255, r, g, b])
            })
            .collect();
        Picture {
            width: pw,
            height: ph,
            pixels,
        }
    }

    /// Every filled slot of the currency tab.
    fn read(r: &Reader, p: &Picture) -> Option<Vec<(&'static str, Number)>> {
        let (dx, dy) = locate(p, 0)?;
        let k = p.height as f32 / BASE;
        let slot = |&(x, y, id): &(i32, i32, &'static str)| {
            let at = |v: i32| v as f32 * k;
            Some((id, r.number(p, at(x + dx), at(y + dy), k)?))
        };
        Some(SLOTS.iter().filter_map(slot).collect())
    }

    #[test]
    fn reads_every_digit_at_common_resolutions() {
        let want = [(0, 75), (3, 143), (12, 609), (20, 8), (33, 2)];
        for h in [1080, 1200, 1440, 2160] {
            let got = read(&Reader::new(vec![]), &tab(h, &want)).expect("tab");
            let got: Vec<_> = got.iter().map(|(id, r)| (*id, r.count)).collect();
            let want: Vec<_> = want.iter().map(|(s, n)| (SLOTS[*s].2, *n)).collect();
            assert_eq!(got, want, "высота {h}");
        }
    }

    #[test]
    fn other_screens_are_refused() {
        let blank = Picture {
            width: 660,
            height: 1080,
            pixels: vec![0xff20_2020; 660 * 1080],
        };
        assert!(locate(&blank, 0).is_none());
    }

    #[test]
    fn learns_from_a_correction() {
        let mut r = Reader::new(vec![]);
        r.known.retain(|g| g.digit != 6);
        let pic = tab(1080, &[(0, 6)]);
        let first = read(&r, &pic).unwrap();
        assert!(first.is_empty() || !first[0].1.sure || first[0].1.count != 6);
        if let Some((_, f)) = first.first() {
            assert!(r.learn(f, 6));
            let again = &read(&r, &pic).unwrap()[0].1;
            assert!(again.sure && again.count == 6);
            assert_eq!(r.learned().len(), 1);
        }
    }

    fn shifted(p: &Picture, dx: i32, dy: i32) -> Picture {
        let (w, h) = (p.width as i32, p.height as i32);
        let at = |x: i32, y: i32| {
            p.pixels[((y - dy).clamp(0, h - 1) * w + (x - dx).clamp(0, w - 1)) as usize]
        };
        let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        Picture {
            pixels: pixels.map(|(x, y)| at(x, y)).collect(),
            ..*p
        }
    }

    fn local(name: &str) -> Option<Picture> {
        let raw = std::fs::read(format!("tests/local/{name}.raw")).ok()?;
        let n = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        Some(Picture {
            width: n(0) as usize,
            height: n(4) as usize,
            pixels: (8..raw.len()).step_by(4).map(n).collect(),
        })
    }

    #[test]
    fn finds_a_shifted_tab() {
        let pic = tab(1080, &[(0, 75), (20, 8)]);
        for (dx, dy) in [(0, 0), (5, -4), (-3, 6)] {
            assert_eq!(locate(&shifted(&pic, dx, dy), 0), Some((dx, dy)));
        }
        // Too far away to be the same layout.
        assert_eq!(locate(&shifted(&pic, 22, 12), 0), None);
        assert_eq!(locate(&shifted(&pic, 2, 40), 37), Some((2, 40)));
    }

    /// The author's own screenshot is not in the repository; the check runs
    /// only where the file exists.
    #[test]
    fn real_screenshot() {
        let Some(pic) = local("tab") else {
            return;
        };
        let got = read(&Reader::new(vec![]), &pic).expect("tab");
        let list: Vec<_> = got.iter().map(|(id, r)| (*id, r.count)).collect();
        let want = [
            ("transmute", 75),
            ("greater-orb-of-transmutation", 27),
            ("aug", 143),
            ("greater-orb-of-augmentation", 9),
            ("regal", 39),
            ("greater-regal-orb", 1),
            ("exalted", 12),
            ("chaos", 15),
            ("alch", 12),
            ("lesser-jewellers-orb", 11),
            ("artificers", 18),
            ("etcher", 2),
            ("scrap", 28),
            ("whetstone", 18),
            ("bauble", 3),
            ("gcp", 11),
            ("wisdom", 37),
            ("transmutation-shard", 7),
            ("regal-shard", 5),
            ("chance-shard", 8),
            ("artificers-shard", 2),
        ];
        assert_eq!(list, want);
        assert!(got.iter().all(|(_, r)| r.sure), "{got:?}");
        for (dx, dy) in [(3, 2), (-4, -3)] {
            let moved = read(&Reader::new(vec![]), &shifted(&pic, dx, dy)).expect("tab");
            let moved: Vec<_> = moved.iter().map(|(id, r)| (*id, r.count)).collect();
            assert_eq!(moved, want);
        }
        for i in 0..8 {
            if let Some(other) = local(&format!("other{i}")) {
                assert_eq!(locate(&other, 0), None, "other{i}");
            }
        }
    }
}
