//! Reads stack counts from a screenshot of the stash: white digits with a
//! black outline in the top-left corner of every cell.
//!
//! The currency tab has a fixed layout, so there only digits have to be
//! recognised; the other tabs are in `tabs`.

use serde::{Deserialize, Serialize};

/// Slot positions were measured at this window height; the UI scales with it.
pub const BASE: f32 = 1080.0;
/// Similarity from which something is taken for a digit, and from which there
/// is no doubt; real digits mostly score 0.9 and more.
const MAYBE: f32 = 0.7;
const SURE: f32 = 0.76;
/// How far behind the second best digit must be.
const LEAD: f32 = 0.1;
/// What follows the last digit looks too much like one more: the end of the
/// number may have been missed. Icons behind it reach 0.59.
const REST: f32 = 0.64;
/// In windows lower than this the digits are only a few pixels wide and more
/// likely to be missed; below the second height no number can be trusted.
const SMALL: (usize, f32) = (1000, 0.5);
pub const TINY: usize = 860;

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
        let i = |o: usize| Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
        let u = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
        let (from, w, h) = (u(10)? as usize, i(18)?, i(22)?);
        // Only its own kind: 32 bits, rows from top to bottom.
        if !b.starts_with(b"BM") || b.get(28)? != &32 || w <= 0 || h >= 0 {
            return None;
        }
        let (width, height) = (w as usize, h.unsigned_abs() as usize);
        let bytes = width.checked_mul(height)?.checked_mul(4)?;
        let end = from.checked_add(bytes)?;
        let data = b.get(from..end)?;
        Some(Self {
            width,
            height,
            pixels: data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes(*c))
                .collect(),
        })
    }
}

/// One digit with a rim of its surroundings, in pixels of a 1440 px high
/// window. All are cut at the same height, so they line up by themselves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glyph {
    pub digit: u8,
    /// Without the rim.
    pub w: u8,
    pub px: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Number {
    pub count: u32,
    /// False when a digit looked unfamiliar and the user should check it.
    pub sure: bool,
    /// How well it fits, to choose between several readings of one cell.
    pub score: f32,
    /// Kept so that a corrected number can teach new digits.
    strip: Strip,
    /// Where the first digit was found.
    start: (usize, usize),
}

/// The corner of a cell with the number, in half pixels of a 1440 px window.
#[derive(Clone, Debug)]
struct Strip {
    px: Vec<f32>,
}

/// Half pixels in one step of a glyph.
const FINE: usize = 2;
const RIM: usize = 2;
const TALL: usize = 20;
/// Room for the first digit to be off, and for five digits after it.
const LOOSE: usize = 2;
const STRIP: (usize, usize) = (76 * FINE, (TALL + 2 * LOOSE) * FINE);
/// Left edge of the first digit and top of all glyphs from the cell's centre.
const FIRST: (f32, f32) = (-26.3, -31.0);

impl Strip {
    fn cut(p: &Picture, cx: f32, cy: f32, k: f32) -> Self {
        // A pixel of a glyph must be averaged over what it covers.
        let pad = (LOOSE + RIM) as f32;
        let (x0, y0) = (cx + (FIRST.0 - pad) * k, cy + (FIRST.1 - LOOSE as f32) * k);
        let step = k / FINE as f32;
        let half = (k / 2.0).max(0.5);
        let part =
            |i: i32, c: f32| ((i as f32 + 1.0).min(c + half) - (i as f32).max(c - half)).max(0.0);
        let mut px = Vec::with_capacity(STRIP.0 * STRIP.1);
        for j in 0..STRIP.1 {
            let y = y0 + (j as f32 + FINE as f32 / 2.0) * step;
            for i in 0..STRIP.0 {
                let x = x0 + (i as f32 + FINE as f32 / 2.0) * step;
                let mut sum = 0.0;
                for sy in (y - half).floor() as i32..(y + half).ceil() as i32 {
                    for sx in (x - half).floor() as i32..(x + half).ceil() as i32 {
                        // White/grey text stays bright on all channels, while
                        // Windows Night Light shifts white warm (lower blue).
                        let [r, g, b] = p.at(sx, sy);
                        let white = if b >= 55
                            && u16::from(b) * 2 >= u16::from(r)
                            && u16::from(g) * 5 >= u16::from(r) * 4
                        {
                            r.min(g)
                        } else {
                            r.min(g).min(b)
                        };
                        sum += part(sx, x) * part(sy, y) * f32::from(white);
                    }
                }
                px.push(sum / (4.0 * half * half));
            }
        }
        Self { px }
    }

    fn at(&self, x: usize, y: usize) -> f32 {
        if x < STRIP.0 && y < STRIP.1 {
            self.px[y * STRIP.0 + x]
        } else {
            0.0
        }
    }
}

/// A glyph ready to be compared: its strokes and their dark outline.
#[derive(Clone)]
struct Known {
    glyph: Glyph,
    /// Place in half pixels and what is expected there.
    dots: Vec<(usize, usize, f32)>,
}

/// Brightness from which a pixel of a glyph belongs to a stroke.
const INK: u8 = 110;

impl Known {
    fn new(glyph: Glyph) -> Option<Self> {
        let w = usize::from(glyph.w) + 2 * RIM;
        if glyph.digit > 9 || glyph.px.len() != w * TALL {
            return None;
        }
        let ink = |x: usize, y: usize| x < w && y < TALL && glyph.px[y * w + x] >= INK;
        let near = |x: usize, y: usize| {
            ink(x, y)
                || ink(x + 1, y)
                || ink(x, y + 1)
                || (x > 0 && ink(x - 1, y))
                || (y > 0 && ink(x, y - 1))
        };
        let all = (0..TALL).flat_map(|y| (0..w).map(move |x| (x, y)));
        let mut dots: Vec<(usize, usize, f32)> = all
            .filter(|&(x, y)| near(x, y))
            .map(|(x, y)| (x * FINE, y * FINE, f32::from(glyph.px[y * w + x])))
            .collect();
        let mean = dots.iter().map(|d| d.2).sum::<f32>() / dots.len() as f32;
        dots.iter_mut().for_each(|d| d.2 -= mean);
        let len = dots.iter().map(|d| d.2 * d.2).sum::<f32>().sqrt();
        dots.iter_mut().for_each(|d| d.2 /= len);
        (len > 1.0).then_some(Self { glyph, dots })
    }

    /// Correlation with the strip, `x` and `y` being the glyph's corner.
    fn fits(&self, s: &Strip, x: usize, y: usize) -> f32 {
        let (mut sum, mut squares, mut both) = (0.0, 0.0, 0.0);
        for (dx, dy, want) in &self.dots {
            let v = s.at(x + dx, y + dy);
            sum += v;
            squares += v * v;
            both += v * want;
        }
        let spread = (squares - sum * sum / self.dots.len() as f32).max(0.0);
        // Faint noise can have any shape: digits are white on black.
        both / spread.sqrt().max(60.0)
    }
}

/// A digit found in a strip.
struct Hit {
    digit: u8,
    score: f32,
    /// Advantage over the best other digit.
    lead: f32,
    x: usize,
    w: usize,
}

#[derive(Clone)]
pub struct Reader {
    known: Vec<Known>,
    learned: usize,
}

impl Reader {
    pub fn new(learned: Vec<Glyph>) -> Self {
        let own: Vec<Glyph> =
            serde_json::from_str(include_str!("../assets/digits.json")).expect("bundled digits");
        let mut known: Vec<Known> = own.into_iter().filter_map(Known::new).collect();
        let n = known.len();
        // Glyphs learned by versions before 1.0 have another size.
        known.extend(learned.into_iter().filter_map(Known::new));
        let learned = known.len() - n;
        Self { known, learned }
    }

    pub fn learned(&self) -> Vec<&Glyph> {
        let new = &self.known[self.known.len() - self.learned..];
        new.iter().map(|k| &k.glyph).collect()
    }

    /// The most likely digit whose left edge is in the given range.
    fn digit(&self, s: &Strip, xs: std::ops::RangeInclusive<usize>, y: usize) -> Hit {
        let mut best = [(0.0f32, 0, 0); 10];
        for k in &self.known {
            for x in xs.clone() {
                let score = k.fits(s, x, y);
                let b = &mut best[usize::from(k.glyph.digit)];
                if score > b.0 {
                    *b = (score, x, usize::from(k.glyph.w) * FINE);
                }
            }
        }
        let better = |a: &usize, b: &usize| best[*a].0.total_cmp(&best[*b].0);
        let top = (0..10).max_by(better).unwrap_or(0);
        let next = (0..10).filter(|d| *d != top).map(|d| best[d].0);
        let (score, x, w) = best[top];
        Hit {
            digit: top as u8,
            score,
            lead: score - next.fold(0.0, f32::max),
            x,
            w,
        }
    }

    /// The number of a cell given by its centre in the picture. `k` is the
    /// scale of the digits against a 1080 px high window.
    pub fn number(&self, p: &Picture, cx: f32, cy: f32, k: f32) -> Option<Number> {
        let strip = Strip::cut(p, cx, cy, k * BASE / 1440.0);
        if strip.px.iter().all(|v| *v < f32::from(INK)) {
            return None;
        }
        let first = |y: usize| self.digit(&strip, 0..=2 * LOOSE * FINE, y);
        let rough = (0..=2 * LOOSE * FINE).step_by(2);
        let (_, y) = rough
            .map(|y| (first(y).score, y))
            .filter(|(s, _)| *s >= MAYBE)
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let mut best: Option<(f32, usize, Vec<Hit>, f32)> = None;
        for y in y.saturating_sub(1)..=(y + 1).min(2 * LOOSE * FINE) {
            let mut hits = vec![first(y)];
            let mut rest = 0.0;
            while let Some(h) = hits.last().filter(|_| hits.len() < 5) {
                let from = h.x + h.w;
                let h = self.digit(&strip, from..=from + 7, y);
                if h.score < MAYBE {
                    rest = h.score;
                    break;
                }
                hits.push(h);
            }
            let sum = hits.iter().map(|h| h.score - 0.6).sum::<f32>();
            if hits[0].score >= MAYBE && best.as_ref().is_none_or(|b| sum > b.0) {
                best = Some((sum, y, hits, rest));
            }
        }
        let (score, y, hits, rest) = best?;
        let limit = if p.height < SMALL.0 { SMALL.1 } else { REST };
        Some(Number {
            count: hits.iter().fold(0, |n, h| n * 10 + u32::from(h.digit)),
            // No stack is numbered 07.
            sure: hits[0].digit != 0
                && p.height >= TINY
                && rest < limit
                && hits.iter().all(|h| h.score >= SURE && h.lead >= LEAD),
            score,
            start: (hits[0].x, y),
            strip,
        })
    }

    /// The user corrected a number: remember digits we got wrong or barely
    /// recognised. Returns true if there is something new to save.
    pub fn learn(&mut self, n: &Number, actual: u32) -> bool {
        let (mut x, y) = n.start;
        let mut new: Vec<Glyph> = vec![];
        for (i, d) in actual.to_string().bytes().map(|b| b - b'0').enumerate() {
            let xs = if i == 0 {
                x.saturating_sub(2)..=x + 2
            } else {
                x..=x + 7
            };
            let same = self.known.iter().filter(|k| k.glyph.digit == d);
            let found = same
                .flat_map(|k| {
                    xs.clone()
                        .map(move |x| (k.fits(&n.strip, x, y), x, k.glyph.w))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let Some((score, at, w)) = found else {
                return false;
            };
            if score < 0.4 {
                // Nothing like this digit is there: a typing mistake.
                return false;
            }
            if score < 0.9 {
                let wide = usize::from(w) + 2 * RIM;
                let all = (0..TALL).flat_map(|j| (0..wide).map(move |i| (i, j)));
                let px = all.map(|(i, j)| n.strip.at(at + i * FINE, y + j * FINE) as u8);
                new.push(Glyph {
                    digit: d,
                    w,
                    px: px.collect(),
                });
            }
            x = at + usize::from(w) * FINE;
        }
        let room = 60usize.saturating_sub(self.learned);
        let before = self.known.len();
        self.known
            .extend(new.into_iter().filter_map(Known::new).take(room));
        self.learned += self.known.len() - before;
        self.known.len() > before
    }
}

/// How far the tab may sit from where it is expected.
const SLACK: i32 = 6;

/// Summed-area table of `r + g + b` for O(1) box brightness queries in `locate()`.
struct Integral {
    w: usize,
    h: usize,
    sat: Vec<u64>,
}

impl Integral {
    fn of(p: &Picture) -> Self {
        let (w, h) = (p.width, p.height);
        let stride = w + 1;
        let mut sat = vec![0u64; stride * (h + 1)];
        for y in 0..h {
            let mut row = 0u64;
            let src = &p.pixels[y * w..(y + 1) * w];
            let prev_off = y * stride;
            let cur_off = (y + 1) * stride;
            for (x, &px) in src.iter().enumerate() {
                let [_, r, g, b] = px.to_be_bytes();
                row += u64::from(r) + u64::from(g) + u64::from(b);
                sat[cur_off + x + 1] = sat[prev_off + x + 1] + row;
            }
        }
        Self { w, h, sat }
    }

    fn box_sum(&self, x0: i32, y0: i32, bw: i32, bh: i32) -> i32 {
        let x1 = (x0 + bw).clamp(0, self.w as i32) as usize;
        let y1 = (y0 + bh).clamp(0, self.h as i32) as usize;
        let x0 = x0.clamp(0, self.w as i32) as usize;
        let y0 = y0.clamp(0, self.h as i32) as usize;
        if x1 <= x0 || y1 <= y0 {
            return 0;
        }
        let s = self.w + 1;
        let sum = self.sat[y1 * s + x1] + self.sat[y0 * s + x0]
            - self.sat[y1 * s + x0]
            - self.sat[y0 * s + x1];
        sum as i32
    }
}

/// Brightness of a slot's four frame lines above the dark area inside it.
fn frame(sat: &Integral, k: f32, x: i32, y: i32) -> [i32; 4] {
    let light = |x: i32, y: i32, w: i32, h: i32| {
        let at = |v: i32| (v as f32 * k).round() as i32;
        let (bw, bh) = (at(w).max(1), at(h).max(1));
        sat.box_sum(at(x), at(y), bw, bh) / (bw * bh)
    };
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
    let sat = Integral::of(p);
    let k = p.height as f32 / BASE;
    let score = |dx: i32, dy: i32| -> i32 {
        let lines = SLOTS
            .iter()
            .flat_map(|&(x, y, _)| frame(&sat, k, x + dx, y + dy));
        lines.map(|v| v.clamp(-150, 150)).sum()
    };
    let (dx, dy) = (-SLACK..=SLACK)
        .flat_map(|dy| (-SLACK..=SLACK).map(move |dx| (dx, dy + down)))
        .max_by_key(|&(dx, dy)| (score(dx, dy), -(dx.abs() + (dy - down).abs())))?;
    let framed = SLOTS
        .iter()
        .filter(|&&(x, y, _)| {
            let lines = frame(&sat, k, x + dx, y + dy);
            lines.iter().filter(|v| **v > 20).count() >= 3
        })
        .count();
    // A tooltip or the cursor may cover a few slots.
    (framed * 4 >= SLOTS.len() * 3).then_some((dx, dy))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Writes a number into the cell with this centre.
    pub fn write(p: &mut Picture, cx: f32, cy: f32, n: u32) {
        let k = p.height as f32 / 1440.0;
        let r = Reader::new(vec![]);
        let mut left = cx + FIRST.0 * k;
        for (i, d) in n.to_string().bytes().map(|b| b - b'0').enumerate() {
            let first = i == 0;
            let g = &r.known.iter().find(|g| g.glyph.digit == d).unwrap().glyph;
            let wide = usize::from(g.w) + 2 * RIM;
            let (x0, y0) = (left - RIM as f32 * k, cy + FIRST.1 * k);
            for y in y0.round() as i32..(y0 + TALL as f32 * k) as i32 {
                for x in x0.round() as i32..(x0 + wide as f32 * k) as i32 {
                    // Bilinear, or thin strokes would fall apart.
                    let pos = |v: i32, from: f32, n: usize| {
                        let f = ((v as f32 + 0.5 - from) / k - 0.5).clamp(0.0, n as f32 - 1.0);
                        (f as usize, (f as usize + 1).min(n - 1), f.fract())
                    };
                    let ((a, b, u), (c, d, v)) = (pos(x, x0, wide), pos(y, y0, TALL));
                    let at = |x: usize, y: usize| f32::from(g.px[y * wide + x]);
                    let top = at(a, c) * (1.0 - u) + at(b, c) * u;
                    let low = at(a, d) * (1.0 - u) + at(b, d) * u;
                    let v = (top * (1.0 - v) + low * v) as u8;
                    let i = y as usize * p.width + x as usize;
                    // The rim must not wipe out the digit before, only what
                    // was under the number.
                    let shared = !first && (x as f32 + 0.5) < left + k;
                    let old = if shared {
                        p.pixels[i].to_be_bytes()[1]
                    } else {
                        0
                    };
                    let v = v.max(old);
                    p.pixels[i] = u32::from_be_bytes([255, v, v, v.max(40)]);
                }
            }
            left += (f32::from(g.w) + 1.0) * k;
        }
    }

    /// Paints a tab with the bundled glyphs at the given window height.
    fn tab(height: usize, counts: &[(usize, u32)]) -> Picture {
        let k = height as f32 / BASE;
        let mut p = Picture {
            width: (670.0 * k) as usize,
            height,
            pixels: vec![0xff0e_0c0a; (670.0 * k) as usize * height],
        };
        let mut fill = |x0: i32, y0: i32, x1: i32, y1: i32, c: u32| {
            let at = |v: i32| (v as f32 * k).round() as usize;
            for y in at(y0)..at(y1) {
                for x in at(x0)..at(x1) {
                    p.pixels[y * p.width + x] = c;
                }
            }
        };
        for (i, &(cx, cy, _)) in SLOTS.iter().enumerate() {
            fill(cx - 29, cy - 29, cx + 29, cy + 29, 0xff56_4c3a);
            let full = counts.iter().any(|(s, _)| *s == i);
            let inside = if full { 0xff00_0028 } else { 0xff0e_0c0a };
            fill(cx - 27, cy - 27, cx + 28, cy + 28, inside);
        }
        for (i, n) in counts {
            let (cx, cy, _) = SLOTS[*i];
            write(&mut p, cx as f32 * k, cy as f32 * k, *n);
        }
        p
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
        r.known.retain(|g| g.glyph.digit != 6 || g.glyph.w > 9);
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

    #[test]
    fn malformed_bmp_dimensions_do_not_overflow() {
        let mut b = vec![0u8; 64];
        b[0..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&54u32.to_le_bytes());
        b[18..22].copy_from_slice(&0x4000_0000i32.to_le_bytes());
        b[22..26].copy_from_slice(&i32::MIN.to_le_bytes());
        b[28] = 32;
        assert!(Picture::from_bmp(&b).is_none());

        // Unsigned offset with bit 31 set must also return None.
        b[10..14].copy_from_slice(&0x8000_0000u32.to_le_bytes());
        b[18..22].copy_from_slice(&1i32.to_le_bytes());
        b[22..26].copy_from_slice(&(-1i32).to_le_bytes());
        assert!(Picture::from_bmp(&b).is_none());
    }
}
