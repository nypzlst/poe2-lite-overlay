//! Finds the stacks in any stash tab: ordinary, quad, currency or special.
//!
//! The game paints the same navy square behind every item and puts it into
//! cells of one size, so a cell can be found without knowing the tab. What
//! lies in it is told by its picture, how much of it by the number.

use serde::{Deserialize, Serialize};

use crate::pictures::{Book, Match};
use crate::vision::{BASE, Number, Picture, Reader, SLOTS, locate};

/// Sizes below were measured in a window of this height and scale with it.
const REF: f32 = 1440.0;
/// The bright line between the tab names and the open tab.
const LINE: f32 = 165.5;
/// First grid line of an ordinary tab, its pitch and number of cells.
const GRID: (f32, f32) = (22.5, 168.5);
const PITCH: f32 = 70.0;
const CELLS: usize = 12;
/// An item's square inside its cell.
const SIDE: f32 = 68.0;
/// Right edge and bottom of everything a tab may contain.
const PANEL: (f32, f32) = (866.0, 1150.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Currency,
    Grid,
    Special,
}

/// The name of a tab as the game draws it. Letters need not be read: it is
/// enough to tell one name from another and to show it to the player.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub w: usize,
    /// `rrggbb` for every pixel.
    pub px: String,
}

#[derive(Clone, Debug)]
pub struct Stack {
    /// Usually one trade id, more if the picture does not tell them apart.
    pub ids: Vec<String>,
    pub count: u32,
    pub sure: bool,
    /// How many cells were added up.
    pub cells: u32,
    /// As it was read, if it was a single cell.
    pub number: Option<Number>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub kind: Kind,
    pub label: Option<Label>,
    pub stacks: Vec<Stack>,
    /// Stacks whose picture is not in the book.
    pub strangers: usize,
}

struct Cell {
    cx: f32,
    cy: f32,
    side: f32,
    /// Where the centre of an ordinary cell with the same upper left corner
    /// would be: the number keeps its distance from that corner.
    number: (f32, f32),
}

impl Cell {
    fn new(x: f32, y: f32, side: f32, k: f32) -> Self {
        let half = (SIDE / 2.0 - 0.5) * k;
        Self {
            cx: x + side / 2.0,
            cy: y + side / 2.0,
            side,
            number: (x + half, y + half),
        }
    }
}

fn light(c: [u8; 3]) -> i32 {
    c.iter().map(|v| i32::from(*v)).sum()
}

fn navy([r, g, b]: [u8; 3]) -> bool {
    let rg = r.max(g);
    // Tolerates warm Windows Night Light shifts where blue drops slightly.
    (12..=65).contains(&b) && rg <= 24 && b >= rg + 5
}

impl Label {
    fn cut(p: &Picture, x0: i32, x1: i32, y0: i32, y1: i32) -> Self {
        let all = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
        Self {
            w: (x1 - x0) as usize,
            px: all
                .map(|(x, y)| {
                    let [r, g, b] = p.at(x, y);
                    format!("{r:02x}{g:02x}{b:02x}")
                })
                .collect(),
        }
    }

    /// Colours row by row; empty if the text is damaged.
    pub fn colors(&self) -> Vec<[u8; 3]> {
        let b = self.px.as_bytes();
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let one = |c: &[u8]| Some(hex(c[0])? << 4 | hex(c[1])?);
        let all: Option<Vec<_>> = b
            .as_chunks::<6>()
            .0
            .iter()
            .map(|c| Some([one(&c[..2])?, one(&c[2..4])?, one(&c[4..])?]))
            .collect();
        all.filter(|v| self.w > 0 && v.len().is_multiple_of(self.w))
            .unwrap_or_default()
    }

    /// Letters against their background: how much every pixel stands out.
    /// Uses absolute difference so both light text on dark tabs and black text
    /// on white/light tabs produce the same silhouette.
    fn ink(&self) -> Vec<Vec<f32>> {
        let all: Vec<i32> = self.colors().into_iter().map(light).collect();
        if all.is_empty() {
            return vec![];
        }
        all.chunks_exact(self.w)
            .map(|row| {
                let mut s = row.to_vec();
                s.sort_unstable();
                let back = s[s.len() / 2];
                row.iter().map(|v| (v - back).abs() as f32).collect()
            })
            .collect()
    }

    /// The same name, give or take a few pixels of border, height jitter, or a
    /// resolution change (e.g. 1080p ↔ 1440p).
    pub fn same(&self, o: &Self) -> bool {
        let (a, b) = (self.ink(), o.ink());
        let (ah, bh) = (a.len(), b.len());
        if ah == 0 || bh == 0 {
            return false;
        }
        let dw = self.w.abs_diff(o.w);
        let dh = ah.abs_diff(bh);
        let (a, b, w, h, rx, ry) = if dh <= 2 && dw <= 6 {
            (
                a,
                b,
                self.w.max(o.w) as i32,
                ah.max(bh) as i32,
                (dw as i32).max(3),
                (dh as i32).max(1),
            )
        } else {
            let ar_a = self.w as f32 / ah as f32;
            let ar_b = o.w as f32 / bh as f32;
            if (ar_a / ar_b - 1.0).abs() > 0.18 {
                return false;
            }
            let tw = self.w.min(o.w);
            let th = ah.min(bh);
            (
                resample_ink(&a, tw, th),
                resample_ink(&b, tw, th),
                tw as i32,
                th as i32,
                3,
                1,
            )
        };
        let at = |v: &[Vec<f32>], x: i32, y: i32| {
            let row = usize::try_from(y).ok().and_then(|y| v.get(y));
            row.and_then(|r| r.get(usize::try_from(x).ok()?))
                .copied()
                .unwrap_or(0.0)
        };
        let near = |dx: i32, dy: i32| {
            let (mut ab, mut aa, mut bb) = (0.0, 1.0, 1.0);
            for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                let (p, q) = (at(&a, x, y), at(&b, x + dx, y + dy));
                ab += p * q;
                aa += p * p;
                bb += q * q;
            }
            ab / (aa * bb).sqrt()
        };
        (-rx..=rx).any(|dx| (-ry..=ry).any(|dy| near(dx, dy) > 0.88))
    }
}

fn resample_ink(src: &[Vec<f32>], tw: usize, th: usize) -> Vec<Vec<f32>> {
    let sh = src.len();
    let sw = src.first().map_or(0, Vec::len);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return vec![];
    }
    if sw == tw && sh == th {
        return src.to_vec();
    }
    (0..th)
        .map(|y| {
            let sy = (y as f32 + 0.5) * sh as f32 / th as f32 - 0.5;
            let y0 = (sy.floor() as isize).clamp(0, sh as isize - 1) as usize;
            let y1 = (y0 + 1).min(sh - 1);
            let fy = (sy - y0 as f32).clamp(0.0, 1.0);
            (0..tw)
                .map(|x| {
                    let sx = (x as f32 + 0.5) * sw as f32 / tw as f32 - 0.5;
                    let x0 = (sx.floor() as isize).clamp(0, sw as isize - 1) as usize;
                    let x1 = (x0 + 1).min(sw - 1);
                    let fx = (sx - x0 as f32).clamp(0.0, 1.0);
                    let top = src[y0][x0] * (1.0 - fx) + src[y0][x1] * fx;
                    let bot = src[y1][x0] * (1.0 - fx) + src[y1][x1] * fx;
                    top * (1.0 - fy) + bot * fy
                })
                .collect()
        })
        .collect()
}

/// Tabs inside an open folder hang lower, under a second row of names.
const FOLDER: f32 = 47.0;

/// Median brightness of a horizontal strip across the stash panel, and how
/// many sampled points deviate strongly from it.
fn line_strip(p: &Picture, k: f32, y: i32) -> (i32, usize, usize) {
    let mut v: Vec<i32> = (30..845)
        .step_by(9)
        .map(|x| light(p.at((x as f32 * k) as i32, y)))
        .collect();
    v.sort_unstable();
    let mid = v[v.len() / 2];
    let off = v.iter().filter(|c| (**c - mid).abs() > mid / 5).count();
    (mid, off, v.len())
}

/// Where the line under the tab names is, the lower row of names first.
fn lines(p: &Picture, k: f32) -> Vec<i32> {
    let near = |at: f32| {
        let y = (at * k) as i32;
        (y - 3..=y + 3).find(|&y| {
            let (mid, off, len) = line_strip(p, k, y);
            let below = line_strip(p, k, y + (4.0 * k).round() as i32).0;
            // Allow up to a quarter of the line to be covered by a tooltip or cursor,
            // and tolerate dark/black stash tabs down to brightness 24.
            off * 4 < len && mid >= 24 && below * 2 < mid
        })
    };
    [LINE + FOLDER, LINE].into_iter().filter_map(near).collect()
}

fn color_dist(a: [u8; 3], b: [u8; 3]) -> i32 {
    (i32::from(a[0]) - i32::from(b[0])).abs()
        + (i32::from(a[1]) - i32::from(b[1])).abs()
        + (i32::from(a[2]) - i32::from(b[2])).abs()
}

/// Median RGB colour of the horizontal separator line at `y`.
fn line_rgb(p: &Picture, k: f32, y: i32) -> [u8; 3] {
    let (mut rs, mut gs, mut bs) = (vec![], vec![], vec![]);
    for x in (30..845).step_by(9) {
        let [r, g, b] = p.at((x as f32 * k) as i32, y);
        rs.push(r);
        gs.push(g);
        bs.push(b);
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let m = rs.len() / 2;
    [rs[m], gs[m], bs[m]]
}

/// The open tab seamlessly joins the separator line in the exact same colour,
/// whereas inactive tabs (even brighter white/light ones) either have a dark
/// seam or a different colour.
fn label(p: &Picture, k: f32, line: i32) -> Option<Label> {
    let at = |v: f32| (v * k).round() as i32;
    let base = line_rgb(p, k, line);
    let bright = light(base);
    if bright < 24 {
        return None;
    }
    let y = line - at(2.5).max(1);
    let limit = (bright + 40) / 4;
    let range = at(30.0)..at(500.0);
    // Pick the run whose colour right above `line` matches `base` most closely.
    let mut best: Option<(i32, i32, i32)> = None; // (avg_dist, x0, x1)
    let mut start: Option<(i32, i32)> = None; // (x0, dist_sum)
    for x in 0..=at(PANEL.0) {
        let dist = if x < at(PANEL.0) {
            color_dist(p.at(x, y), base)
        } else {
            i32::MAX
        };
        let on = dist <= limit;
        match (on, start) {
            (true, None) => start = Some((x, dist)),
            (true, Some((s, sum))) => start = Some((s, sum + dist)),
            (false, Some((s, sum))) => {
                let w = x - s;
                if range.contains(&w) {
                    let avg = sum / w;
                    let better = match best {
                        None => true,
                        Some((ba, bx0, bx1)) => avg < ba || (avg == ba && w > bx1 - bx0),
                    };
                    if better {
                        best = Some((avg, s, x));
                    }
                }
                start = None;
            }
            (false, None) => {}
        }
    }
    let (_, x0, x1) = best?;
    let edge = at(5.0);
    Some(Label::cut(
        p,
        x0 + edge,
        x1 - edge,
        line - at(26.0),
        line - at(4.0),
    ))
}

/// Share of cell borders that can be seen where a grid moved up and left by
/// `shift` would have them.
fn borders(p: &Picture, k: f32, down: i32, shift: f32) -> f32 {
    let off = ((5.0 * k).round() as i32).max(3);
    let (mut seen, mut all) = (0, 0);
    for i in 0..CELLS - 1 {
        let line = PITCH * (i as f32 + 1.0) - shift;
        for j in 0..CELLS * 2 {
            let mean = |d: i32| {
                let along = |t: i32| {
                    let a = (PITCH * (j as f32 / 2.0) + 6.0 + 4.0 * t as f32) * k;
                    let up = ((GRID.0 + line) * k).round() as i32 + d;
                    let left = ((GRID.1 + line) * k).round() as i32 + d + down;
                    let (x, y) = ((GRID.0 * k + a) as i32, (GRID.1 * k + a) as i32 + down);
                    (light(p.at(up, y)), light(p.at(x, left)))
                };
                (0..6)
                    .map(along)
                    .fold((0, 0), |s, v| (s.0 + v.0, s.1 + v.1))
            };
            let (a, b) = (mean(-off), mean(off));
            let mid: Vec<_> = (-1..=1).map(mean).collect();
            let top = |f: fn(&(i32, i32)) -> i32| mid.iter().map(f).max().unwrap_or(0);
            for (line, sides) in [
                (top(|v| v.0), (a.0 + b.0) / 2),
                (top(|v| v.1), (a.1 + b.1) / 2),
            ] {
                all += 1;
                // Six points were added up.
                seen += u32::from(line > sides + 6 * 12);
            }
        }
    }
    seen as f32 / all as f32
}

/// Cells in a row of a plain grid, if there is one. Items cover its lines,
/// and any texture has some, so the right places must win against wrong ones.
fn grid(p: &Picture, k: f32, down: i32) -> Option<usize> {
    let seen = |part: f32| borders(p, k, down, PITCH * part);
    let chance = seen(0.25).max(seen(0.75));
    if seen(0.0) < chance + 0.2 {
        return None;
    }
    let quad = seen(0.5) > chance + 0.2;
    Some(if quad { CELLS * 2 } else { CELLS })
}

fn grid_cells(p: &Picture, k: f32, down: i32, n: usize) -> Vec<Cell> {
    let pitch = PITCH * CELLS as f32 / n as f32 * k;
    let side = pitch - (PITCH - SIDE) * k;
    (0..n * n)
        .map(|i| {
            let edge = (PITCH - SIDE) / 2.0 * k;
            let x = GRID.0 * k + (i % n) as f32 * pitch + edge;
            let y = GRID.1 * k + (i / n) as f32 * pitch + edge + down as f32;
            Cell::new(x, y, side, k)
        })
        .filter(|c| {
            let (x0, y0) = ((c.cx - side / 2.0) as i32, (c.cy - side / 2.0) as i32);
            let s = side as i32;
            let all = (0..s * s).filter(|i| navy(p.at(x0 + i % s, y0 + i / s)));
            all.count() as i32 * 25 > s * s
        })
        .collect()
}

/// Navy squares anywhere in the panel. Slots of special tabs are a little
/// smaller than ordinary cells, but all of one tab have the same size.
fn loose_cells(p: &Picture, k: f32, line: i32) -> Vec<Cell> {
    let (w, h) = ((PANEL.0 * k) as usize, (PANEL.1 * k) as usize + 1);
    let mut sum = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0;
        for x in 0..w {
            row += u32::from(navy(p.at(x as i32, y as i32)));
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
        }
    }
    let count = |x: i32, y: i32, cw: i32, ch: i32| {
        let c = |v: i32, max: usize| v.clamp(0, max as i32) as usize;
        let (x0, y0, x1, y1) = (c(x, w), c(y, h), c(x + cw, w), c(y + ch, h));
        let at = |x: usize, y: usize| sum[y * (w + 1) + x];
        (at(x1, y1) + at(x0, y0) - at(x1, y0) - at(x0, y1)) as f32
    };
    let squares = |side: i32| {
        let c = (side as f32 * 0.15).round() as i32;
        let mut all: Vec<(f32, i32, i32)> = vec![];
        for y in line + 2..h as i32 - side {
            for x in 2..w as i32 - side {
                // A glowing icon in a gilded slot leaves little of the
                // background, empty slots have none at all.
                let mut score = 0.0;
                let real = [(0, 0), (1, 1), (1, 0), (0, 1)].iter().all(|&(i, j)| {
                    let (cx, cy) = (x + i * (side - c), y + j * (side - c));
                    let inside = count(cx, cy, c, c) / (c * c) as f32;
                    if inside < 0.12 {
                        return false;
                    }
                    // The two sides of the corner that look out of the cell.
                    let out = count(x - 3 + i * (side + 4), cy, 2, c)
                        + count(cx, y - 3 + j * (side + 4), c, 2);
                    let out = out / (4 * c) as f32;
                    score += inside - out;
                    out < inside / 3.0
                });
                if real {
                    all.push((score, x, y));
                }
            }
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(i32, i32)> = vec![];
        let mut total = 0.0;
        for (score, x, y) in all {
            let clear = |o: &(i32, i32)| (o.0 - x).abs().max((o.1 - y).abs()) * 10 > side * 8;
            if out.iter().all(clear) {
                out.push((x, y));
                total += score;
            }
        }
        (total, side, out)
    };
    let size = |s: i32| squares((s as f32 * k).round() as i32);
    let better = |a: &(f32, i32, Vec<_>), b: &(f32, i32, Vec<_>)| a.0.total_cmp(&b.0);
    let rough = [61, 64, 67, 70].map(|s| (s, size(s)));
    let Some((s, first)) = rough.into_iter().max_by(|a, b| better(&a.1, &b.1)) else {
        return vec![];
    };
    let fine = [size(s - 1), first, size(s + 1)];
    let Some((_, side, mut out)) = fine.into_iter().max_by(better) else {
        return vec![];
    };
    out.sort_by_key(|(x, y)| (*y, *x));
    out.into_iter()
        .map(|(x, y)| Cell::new(x as f32, y as f32, side as f32, k))
        .collect()
}

/// Strokes of the mark in the lower right corner: II for greater, III for
/// perfect, white with a dark rim like the number.
fn strokes(p: &Picture, c: &Cell) -> usize {
    let s = c.side;
    let (x0, y0) = ((c.cx + s * 0.05) as i32, (c.cy + s * 0.05) as i32);
    let (w, h) = ((s * 0.5) as i32, (s * 0.48) as i32);
    let ink = |x: i32, y: i32| p.at(x0 + x, y0 + y).iter().all(|v| *v >= 170);
    let dark = |x: i32, y: i32| p.at(x0 + x, y0 + y).iter().all(|v| *v < 90);
    // A stroke is a column of ink of the right height with dark on both sides.
    let tall = |x: i32| {
        let (mut best, mut run, mut top) = (0, 0, 0);
        for y in 0..h {
            run = if ink(x, y) { run + 1 } else { 0 };
            if run > best {
                (best, top) = (run, y + 1 - run);
            }
        }
        (best, top)
    };
    let mut bars: Vec<(i32, i32, i32)> = vec![];
    let mut x = 0;
    while x < w {
        let (len, top) = tall(x);
        if (len as f32) < s * 0.1 || (len as f32) > s * 0.3 {
            x += 1;
            continue;
        }
        let from = x;
        while x < w && tall(x).0 as f32 >= s * 0.1 {
            x += 1;
        }
        let mid = top + len / 2;
        let reach = (s * 0.05).ceil() as i32;
        let rim = |d: i32| (1..=reach).any(|i| dark(if d < 0 { from - i } else { x - 1 + i }, mid));
        if (x - from) as f32 <= (s * 0.08).max(3.0) && rim(-1) && rim(1) {
            bars.push((from, top, len));
        }
    }
    let mut best = 0;
    for (i, a) in bars.iter().enumerate() {
        let mut run = 1;
        for pair in bars[i..].windows(2) {
            let same = (pair[1].1 - a.1).abs() <= 2 && (pair[1].2 - a.2).abs() <= 3;
            if !same || (pair[1].0 - pair[0].0) as f32 > s * 0.17 {
                break;
            }
            run += 1;
        }
        best = best.max(run);
    }
    if best > 3 { 0 } else { best }
}

/// Greater and perfect orbs share the picture of the plain one.
fn by_mark(ids: Vec<String>, marks: usize) -> Vec<String> {
    let rank = |id: &str| match id {
        _ if id.starts_with("greater-") => 2,
        _ if id.starts_with("perfect-") => 3,
        _ => 0,
    };
    if ids.len() < 2 || ids.iter().all(|i| rank(i) == rank(&ids[0])) {
        return ids;
    }
    let marks = if marks < 2 { 0 } else { marks };
    let fit: Vec<String> = ids.iter().filter(|i| rank(i) == marks).cloned().collect();
    if fit.is_empty() { ids } else { fit }
}

/// Without a stack size it may be an amulet that only resembles something:
/// one did at 0.81, while real things reach 0.86 and nothing else comes close.
fn believable(m: &Match) -> bool {
    m.score >= if m.sure { 0.85 } else { 0.92 }
}

fn put(all: &mut Vec<Stack>, new: Stack) {
    match all.iter_mut().find(|s| s.ids == new.ids) {
        Some(s) => {
            s.count += new.count;
            s.sure &= new.sure;
            s.cells += 1;
            s.number = None;
        }
        None => all.push(new),
    }
}

/// `None` if the picture does not show an open stash tab. Without the book
/// only the fixed slots of the currency tab can be read.
pub fn look(p: &Picture, reader: &Reader, book: Option<&Book>) -> Option<Found> {
    if p.width == 0 || p.height == 0 {
        return None;
    }
    let (k, small) = (p.height as f32 / REF, p.height as f32 / BASE);
    let usual = (LINE * k) as i32;
    let mut tries = lines(p, k);
    let framed = !tries.is_empty();
    if !tries.iter().any(|l| (l - usual).abs() <= 2) {
        tries.push(usual);
    }
    let mut found = None;
    for &line in &tries {
        let down = if (line - usual).abs() <= 2 {
            0
        } else {
            line - usual
        };
        if let Some(at) = locate(p, (down as f32 / small).round() as i32) {
            found = Some((Kind::Currency, line, fixed_slots(p, reader, small, at)));
            break;
        }
        if let Some(n) = grid(p, k, down) {
            found = Some((Kind::Grid, line, (vec![], grid_cells(p, k, down, n))));
            break;
        }
    }
    let (kind, line, (mut stacks, mut cells)) = match found {
        Some(f) => f,
        None if framed => (Kind::Special, tries[0], (vec![], vec![])),
        None => return None,
    };
    if kind != Kind::Grid && book.is_some() {
        let taken = std::mem::take(&mut cells);
        let free = |c: &Cell| {
            let hit = |t: &Cell| (t.cx - c.cx).abs().max((t.cy - c.cy).abs()) < c.side / 2.0;
            !taken.iter().any(hit)
        };
        cells = loose_cells(p, k, line).into_iter().filter(free).collect();
    }
    let mut strangers = 0;
    let mut usual_way = None;
    for c in cells.iter().filter(|_| book.is_some()) {
        let full = c.side / (SIDE * k);
        // A quad tab has smaller digits, by how much is not known; the edges
        // of a glowing slot are only roughly known. What worked for the last
        // cell comes first.
        let sizes: &[f32] = if full > 0.8 { &[1.0] } else { &[0.5, 0.6, 0.7] };
        let steps: &[f32] = if kind == Kind::Special {
            &[0.0, -4.0, 4.0]
        } else {
            &[0.0]
        };
        let all = sizes.iter().flat_map(|f| {
            let ys = steps.iter();
            ys.flat_map(move |y| steps.iter().map(move |x| (*f, *x, *y)))
        });
        let mut number: Option<Number> = None;
        for way in usual_way.into_iter().chain(all) {
            let (f, dx, dy) = way;
            let (x, y) = c.number;
            // Smaller digits stand closer to the corner.
            let d = 32.0 * k * (f - 1.0);
            let n = reader.number(p, x + d + dx * k, y + d + dy * k, small * f);
            let Some(n) = n.filter(|n| number.as_ref().is_none_or(|o| n.score > o.score)) else {
                continue;
            };
            let done = n.sure;
            number = Some(n);
            if done {
                usual_way = Some(way);
                break;
            }
        }
        let known = book.and_then(|b| b.find(p, c.cx, c.cy, c.side));
        match (known, number) {
            // No number and no picture: an item, not a stack.
            (None, None) => {}
            (None, Some(n)) => strangers += usize::from(n.sure),
            (Some(m), _) if m.ids.is_empty() => {}
            (Some(m), None) if !believable(&m) => {}
            (Some(m), n) => {
                // Only their level is written on these, at the bottom.
                let single = m.ids.iter().all(|i| i.ends_with("-wombgift"));
                let sure = m.sure && n.as_ref().map_or(single, |n| n.sure);
                put(
                    &mut stacks,
                    Stack {
                        ids: by_mark(m.ids, strokes(p, c)),
                        count: n.as_ref().map_or(1, |n| n.count),
                        sure,
                        cells: 1,
                        number: n,
                    },
                );
            }
        }
    }
    if kind == Kind::Special && stacks.is_empty() && strangers == 0 && book.is_some() {
        return None;
    }
    Some(Found {
        kind,
        label: label(p, k, line),
        stacks,
        strangers,
    })
}

/// The slots every currency tab has: their content is known by the place.
fn fixed_slots(p: &Picture, r: &Reader, k: f32, (dx, dy): (i32, i32)) -> (Vec<Stack>, Vec<Cell>) {
    let mut stacks = vec![];
    let mut cells = vec![];
    for (x, y, id) in SLOTS {
        let (cx, cy) = ((x + dx) as f32 * k, (y + dy) as f32 * k);
        if let Some(n) = r.number(p, cx, cy, k) {
            put(
                &mut stacks,
                Stack {
                    ids: vec![id.to_owned()],
                    count: n.count,
                    sure: n.sure,
                    cells: 1,
                    number: Some(n),
                },
            );
        }
        let side = SIDE * k * BASE / REF;
        cells.push(Cell::new(
            cx - side / 2.0,
            cy - side / 2.0,
            side,
            side / SIDE,
        ));
    }
    (stacks, cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pictures::tests::{drawing, made_up};
    use crate::vision::tests::write;

    const BOOK: [&str; 4] = ["chaos", "exalted|greater-exalted-orb", "divine", "a|b"];

    struct Drawn(Picture, f32);

    impl Drawn {
        /// A window with the row of tab names; `name` changes the letters.
        fn new(height: usize, folder: bool, name: u32) -> Self {
            let k = height as f32 / REF;
            let width = (900.0 * k) as usize;
            let pixels = vec![0xff14_1210; width * height];
            let mut d = Self(
                Picture {
                    width,
                    height,
                    pixels,
                },
                k,
            );
            let line = LINE + if folder { FOLDER } else { 0.0 };
            d.fill(20.0, line - 30.0, 846.0, 30.0, 0xff28_2018);
            d.fill(100.0, line - 30.0, 120.0, 30.0, 0xff78_6040);
            d.fill(20.0, line - 1.5, 846.0, 3.0, 0xff78_6040);
            for i in 0..6 {
                let x = 115.0 + 15.0 * i as f32;
                let tall = 4.0 + (name >> (2 * i) & 3) as f32 * 4.0;
                d.fill(x, line - 22.0, 6.0, tall, 0xfff0_e8d8);
            }
            d
        }

        fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
            let at = |v: f32| (v * self.1).round() as usize;
            for y in at(y)..at(y + h) {
                self.0.pixels[y * self.0.width..][at(x)..at(x + w)].fill(c);
            }
        }

        fn lines(&mut self, n: usize, down: f32) {
            for i in 0..=n {
                let at = PITCH * 12.0 / n as f32 * i as f32 - 1.0;
                self.fill(GRID.0 + at, GRID.1 + down, 2.0, 840.0, 0xff58_4c3c);
                self.fill(GRID.0, GRID.1 + at + down, 840.0, 2.0, 0xff58_4c3c);
            }
        }

        /// The square of an item at `x`, `y`, both for a 1440 px window.
        fn item(&mut self, x: f32, y: f32, side: f32, picture: u32, n: u32) {
            self.fill(x, y, side, side, 0xff03_041c);
            let Self(p, k) = self;
            let (x0, y0, s) = (x * *k, y * *k, side * *k);
            let icon = drawing(picture);
            for y in y0.round() as usize..(y0 + s) as usize {
                for x in x0.round() as usize..(x0 + s) as usize {
                    let at = |v: usize, from: f32| ((v as f32 - from).max(0.0) / s * 64.0) as usize;
                    let c = icon[at(y, y0).min(63) * 64 + at(x, x0).min(63)];
                    if c != 0 {
                        p.pixels[y * p.width + x] = c;
                    }
                }
            }
            if n > 0 {
                let half = (SIDE / 2.0 - 0.5) * *k;
                write(p, x0 + half, y0 + half, n);
            }
        }

        fn cell(&mut self, column: usize, row: usize, down: f32, picture: u32, n: u32) {
            let at = |i: usize, from: f32| from + PITCH * i as f32 + 1.0;
            let (x, y) = (at(column, GRID.0), at(row, GRID.1) + down);
            self.item(x, y, SIDE, picture, n);
        }

        fn look(&self) -> Option<Found> {
            look(&self.0, &Reader::new(vec![]), Some(&made_up(&BOOK)))
        }
    }

    fn counts(f: &Found) -> Vec<(String, u32, u32)> {
        let one = |s: &Stack| (s.ids.join("|"), s.count, s.cells);
        let mut all: Vec<_> = f.stacks.iter().map(one).collect();
        all.sort();
        all
    }

    #[test]
    fn stacks_of_an_ordinary_tab_are_added_up() {
        for (h, folder) in [(1080, false), (1080, true), (1440, false), (2160, true)] {
            let down = if folder { FOLDER } else { 0.0 };
            let mut d = Drawn::new(h, folder, 7);
            d.lines(12, down);
            d.cell(0, 0, down, 1, 20);
            d.cell(5, 3, down, 1, 13);
            d.cell(11, 11, down, 3, 4);
            // Two currencies with one picture, an item, an unknown stack.
            d.cell(2, 7, down, 4, 5);
            d.cell(8, 8, down, 90, 0);
            d.cell(9, 1, down, 91, 7);
            let f = d
                .look()
                .unwrap_or_else(|| panic!("высота {h}, папка {folder}"));
            assert_eq!(f.kind, Kind::Grid);
            assert!(f.label.is_some());
            let want = [("a|b", 5, 1), ("chaos", 33, 2), ("divine", 4, 1)];
            let want = want.map(|(id, n, c)| (id.to_owned(), n, c));
            assert_eq!(counts(&f), want, "высота {h}, папка {folder}");
            assert_eq!(f.strangers, 1);
        }
    }

    #[test]
    fn slots_of_a_special_tab_are_found_anywhere() {
        let mut d = Drawn::new(1440, false, 7);
        d.item(63.0, 243.0, 66.0, 1, 8);
        d.item(511.0, 507.0, 66.0, 3, 12);
        let f = d.look().unwrap();
        assert_eq!(f.kind, Kind::Special);
        let want = [("chaos", 8, 1), ("divine", 12, 1)];
        assert_eq!(counts(&f), want.map(|(id, n, c)| (id.to_owned(), n, c)));
    }

    #[test]
    fn an_empty_tab_is_a_tab_and_the_game_world_is_not() {
        let mut d = Drawn::new(1080, false, 7);
        d.lines(12, 0.0);
        let f = d.look().unwrap();
        assert_eq!((f.kind, f.stacks.len()), (Kind::Grid, 0));
        let mut world = Drawn::new(1080, false, 7);
        world.fill(0.0, 0.0, 900.0, 1440.0, 0xff30_3828);
        assert!(world.look().is_none());
    }

    #[test]
    fn tabs_are_told_apart_by_name() {
        let name = |h, n| {
            let mut d = Drawn::new(h, false, n);
            d.lines(12, 0.0);
            d.look().and_then(|f| f.label).unwrap()
        };
        assert!(name(1080, 7).same(&name(1080, 7)));
        assert!(!name(1080, 7).same(&name(1080, 0b11_01_00_11_10_01)));
        assert!(!name(1080, 7).same(&Label::default()));
        assert!(
            Label {
                w: 3,
                px: "zz".into()
            }
            .colors()
            .is_empty()
        );
        // A tooltip covering part of the separator line (including x = 400) must
        // not hide the active tab's label.
        let mut covered = Drawn::new(1080, false, 7);
        covered.lines(12, 0.0);
        covered.fill(350.0, LINE - 2.0, 120.0, 10.0, 0xff10_1010);
        let found = covered.look().unwrap();
        assert!(found.label.as_ref().is_some_and(|l| l.same(&name(1080, 7))));

        // A wider, brighter inactive tab of another colour (e.g. white/grey) must
        // not steal the label from a darker green active tab.
        let mut coloured = Drawn::new(1080, false, 7);
        coloured.lines(12, 0.0);
        // Active tab (green) at x=100..220 + matching green separator line.
        coloured.fill(20.0, LINE - 1.5, 846.0, 3.0, 0xff54_6e00);
        coloured.fill(100.0, LINE - 30.0, 120.0, 30.0, 0xff4f_6800);
        for i in 0..6 {
            let x = 115.0 + 15.0 * i as f32;
            let tall = 4.0 + (7 >> (2 * i) & 3) as f32 * 4.0;
            coloured.fill(x, LINE - 22.0, 6.0, tall, 0xfff0_e8d8);
        }
        // Inactive white/light-grey tab (wider: x=260..420) with black text.
        coloured.fill(260.0, LINE - 30.0, 160.0, 28.0, 0xffb0_b0b0);
        coloured.fill(280.0, LINE - 20.0, 40.0, 10.0, 0xff10_1010);
        let got = coloured.look().and_then(|f| f.label).unwrap();
        assert!(got.same(&name(1080, 7)));

        // Recolouring a tab from dark (white text) to light (black text) keeps matching.
        let mut light_tab = Drawn::new(1080, false, 7);
        light_tab.lines(12, 0.0);
        light_tab.fill(20.0, LINE - 1.5, 846.0, 3.0, 0xffc0_c0c0);
        light_tab.fill(100.0, LINE - 30.0, 120.0, 30.0, 0xffc0_c0c0);
        for i in 0..6 {
            let x = 115.0 + 15.0 * i as f32;
            let tall = 4.0 + (7 >> (2 * i) & 3) as f32 * 4.0;
            light_tab.fill(x, LINE - 22.0, 6.0, tall, 0xff10_1010);
        }
        let light_lbl = light_tab.look().and_then(|f| f.label).unwrap();
        assert!(light_lbl.same(&name(1080, 7)));
    }

    #[test]
    fn the_mark_tells_greater_from_plain() {
        let ids = || BOOK[1].split('|').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(by_mark(ids(), 0), ["exalted"]);
        assert_eq!(by_mark(ids(), 2), ["greater-exalted-orb"]);
        // Nothing perfect in this list: better to ask than to guess.
        assert_eq!(by_mark(ids(), 3).len(), 2);
    }

    #[test]
    fn a_look_alike_without_a_number_is_no_stack() {
        let found = |score, sure| {
            believable(&Match {
                ids: vec!["a".into()],
                score,
                sure,
            })
        };
        // An amulet taken for an essence, a wombgift, an unreadable rune.
        assert!(!found(0.813, false));
        assert!(found(0.865, true));
        assert!(found(0.96, false) && !found(0.87, false));
    }
}
