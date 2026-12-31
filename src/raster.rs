//! Paints egui output on the CPU into a premultiplied BGRA buffer.
//!
//! The panel is small and only repainted when something changes, so this is
//! cheaper than keeping a GPU context alive next to the game.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use egui::{Color32, ImageData, TextureId, TexturesDelta};

pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    /// `0xAARRGGBB`, premultiplied: the layout `UpdateLayeredWindow` expects.
    pub pixels: &'a mut [u32],
}

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}

#[derive(Default)]
pub struct Painter {
    textures: HashMap<TextureId, Texture>,
}

struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

#[inline]
fn mul(a: u8, b: u8) -> u8 {
    ((u32::from(a) * u32::from(b) + 127) / 255) as u8
}

#[inline]
fn tint(a: Color32, b: Color32) -> Color32 {
    Color32::from_rgba_premultiplied(
        mul(a.r(), b.r()),
        mul(a.g(), b.g()),
        mul(a.b(), b.b()),
        mul(a.a(), b.a()),
    )
}

#[inline]
fn blend(dst: &mut u32, s: Color32) {
    let keep = 255 - u32::from(s.a());
    let over = |shift: u32, c: u8| {
        let d = (*dst >> shift) & 0xff;
        (u32::from(c) + (d * keep + 127) / 255).min(255) << shift
    };
    *dst = over(24, s.a()) | over(16, s.r()) | over(8, s.g()) | over(0, s.b());
}

impl Texture {
    #[inline]
    fn at(&self, x: i32, y: i32) -> Color32 {
        let x = x.clamp(0, self.size[0] as i32 - 1) as usize;
        let y = y.clamp(0, self.size[1] as i32 - 1) as usize;
        self.pixels[y * self.size[0] + x]
    }

    fn linear(&self, u: f32, v: f32) -> Color32 {
        let (x, y) = (u * self.size[0] as f32 - 0.5, v * self.size[1] as f32 - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let [a, b, c, d] = [
            self.at(x, y).to_array(),
            self.at(x + 1, y).to_array(),
            self.at(x, y + 1).to_array(),
            self.at(x + 1, y + 1).to_array(),
        ];
        let mix = |i: usize| {
            let top = f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx;
            let low = f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx;
            (top * (1.0 - fy) + low * fy + 0.5) as u8
        };
        Color32::from_rgba_premultiplied(mix(0), mix(1), mix(2), mix(3))
    }
}

impl Painter {
    pub fn set_textures(&mut self, delta: &TexturesDelta) {
        for (id, change) in &delta.set {
            let ImageData::Color(img) = &change.image;
            if let Some([ox, oy]) = change.pos {
                if let Some(t) = self.textures.get_mut(id) {
                    for y in 0..img.size[1] {
                        let to = (oy + y) * t.size[0] + ox;
                        let from = y * img.size[0];
                        t.pixels[to..to + img.size[0]]
                            .copy_from_slice(&img.pixels[from..from + img.size[0]]);
                    }
                }
            } else {
                self.textures.insert(
                    *id,
                    Texture {
                        size: img.size,
                        pixels: img.pixels.clone(),
                    },
                );
            }
        }
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, scale: f32, shapes: &[ClippedPrimitive]) {
        canvas.pixels.fill(0);
        for ClippedPrimitive {
            clip_rect,
            primitive,
        } in shapes
        {
            let Primitive::Mesh(mesh) = primitive else {
                continue;
            };
            let Some(tex) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            if tex.size[0] == 0 || tex.size[1] == 0 || tex.pixels.is_empty() {
                continue;
            }
            let clip = Clip {
                x0: ((clip_rect.min.x * scale).round() as i32).max(0),
                y0: ((clip_rect.min.y * scale).round() as i32).max(0),
                x1: ((clip_rect.max.x * scale).round() as i32).min(canvas.width as i32),
                y1: ((clip_rect.max.y * scale).round() as i32).min(canvas.height as i32),
            };
            if clip.x0 >= clip.x1 || clip.y0 >= clip.y1 {
                continue;
            }
            let v = |i: usize| &mesh.vertices[mesh.indices[i] as usize];
            let mut i = 0;
            while i + 3 <= mesh.indices.len() {
                if i + 6 <= mesh.indices.len()
                    && quad(
                        canvas,
                        tex,
                        &clip,
                        scale,
                        [v(i), v(i + 1), v(i + 2)],
                        v(i + 5),
                    )
                {
                    i += 6;
                    continue;
                }
                triangle(canvas, tex, &clip, scale, [v(i), v(i + 1), v(i + 2)]);
                i += 3;
            }
        }
    }
}

/// Fast path for glyphs: an axis-aligned rectangle mapped 1:1 to texels.
/// egui always emits it as (lt, rt, lb), (lb, rt, rb).
fn quad(
    c: &mut Canvas<'_>,
    tex: &Texture,
    clip: &Clip,
    k: f32,
    [lt, rt, lb]: [&Vertex; 3],
    rb: &Vertex,
) -> bool {
    let axis = lt.pos.y == rt.pos.y
        && lt.pos.x == lb.pos.x
        && rb.pos.x == rt.pos.x
        && rb.pos.y == lb.pos.y
        && lt.uv.y == rt.uv.y
        && lt.uv.x == lb.uv.x
        && rb.uv == egui::pos2(rt.uv.x, lb.uv.y)
        && lt.color == rt.color
        && lt.color == lb.color
        && lt.color == rb.color;
    if !axis || rb.uv == lt.uv {
        return false;
    }
    let (tw, th) = (tex.size[0] as f32, tex.size[1] as f32);
    let (w, h) = ((rb.pos.x - lt.pos.x) * k, (rb.pos.y - lt.pos.y) * k);
    let (uw, vh) = ((rb.uv.x - lt.uv.x) * tw, (rb.uv.y - lt.uv.y) * th);
    if (w - uw).abs() > 0.02 || (h - vh).abs() > 0.02 {
        return false;
    }
    let (x, y) = ((lt.pos.x * k).round() as i32, (lt.pos.y * k).round() as i32);
    let (u, v) = ((lt.uv.x * tw).round() as i32, (lt.uv.y * th).round() as i32);
    let (w, h) = (w.round() as i32, h.round() as i32);
    for py in y.max(clip.y0)..(y + h).min(clip.y1) {
        let row = py as usize * c.width;
        for px in x.max(clip.x0)..(x + w).min(clip.x1) {
            let t = tex.at(u + px - x, v + py - y);
            if t != Color32::TRANSPARENT {
                blend(&mut c.pixels[row + px as usize], tint(t, lt.color));
            }
        }
    }
    true
}

fn triangle(c: &mut Canvas<'_>, tex: &Texture, clip: &Clip, k: f32, mut v: [&Vertex; 3]) {
    // 24.8 fixed point keeps shared edges exact: no gaps, no double blending.
    let fix = |v: &Vertex| {
        (
            (v.pos.x * k * 256.0).round() as i64,
            (v.pos.y * k * 256.0).round() as i64,
        )
    };
    let area = |a: (i64, i64), b: (i64, i64), p: (i64, i64)| {
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
    };
    let mut p = [fix(v[0]), fix(v[1]), fix(v[2])];
    let mut total = area(p[0], p[1], p[2]);
    if total == 0 {
        return;
    }
    if total < 0 {
        p.swap(1, 2);
        v.swap(1, 2);
        total = -total;
    }
    let ys = p.map(|p| p.1);
    let y0 = ((ys.iter().min().unwrap() + 127).div_euclid(256) as i32).max(clip.y0);
    let y1 = ((ys.iter().max().unwrap() + 128).div_euclid(256) as i32 + 1).min(clip.y1);

    let flat_color = v[0].color == v[1].color && v[0].color == v[2].color;
    let flat_uv = v[0].uv == v[1].uv && v[0].uv == v[2].uv;
    let sample = |u: f32, w: f32| {
        if flat_uv {
            tex.at(
                (u * tex.size[0] as f32) as i32,
                (w * tex.size[1] as f32) as i32,
            )
        } else {
            tex.linear(u, w)
        }
    };
    let solid = (flat_color && flat_uv).then(|| tint(sample(v[0].uv.x, v[0].uv.y), v[0].color));
    if solid == Some(Color32::TRANSPARENT) {
        return;
    }

    for y in y0..y1 {
        let cy = i64::from(y) * 256 + 128;
        // Span of pixel centres inside all three edges on this row.
        let (mut lo, mut hi) = (i64::from(clip.x0), i64::from(clip.x1) - 1);
        for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            // inside: dx*(cy-ay) - dy*(cx-ax) > 0, or == 0 on top/left edges
            let top_left = dy < 0 || (dy == 0 && dx > 0);
            let bias = i64::from(!top_left);
            let at0 = dx * (cy - a.1) - dy * (128 - a.0) - bias;
            let step = -dy * 256;
            if step > 0 {
                lo = lo.max((-at0 + step - 1).div_euclid(step));
            } else if step < 0 {
                hi = hi.min(at0.div_euclid(-step));
            } else if at0 < 0 {
                hi = -1;
            }
        }
        if lo > hi {
            continue;
        }
        let row = y as usize * c.width;
        let span = &mut c.pixels[row + lo as usize..=row + hi as usize];
        if let Some(s) = solid {
            if s.a() == 255 {
                span.fill(u32::from_be_bytes([255, s.r(), s.g(), s.b()]));
            } else {
                span.iter_mut().for_each(|d| blend(d, s));
            }
            continue;
        }
        for (n, d) in span.iter_mut().enumerate() {
            let q = ((lo + n as i64) * 256 + 128, cy);
            let w1 = area(p[2], p[0], q) as f32 / total as f32;
            let w2 = area(p[0], p[1], q) as f32 / total as f32;
            let w0 = 1.0 - w1 - w2;
            let mix = |f: &dyn Fn(&Vertex) -> f32| f(v[0]) * w0 + f(v[1]) * w1 + f(v[2]) * w2;
            let color = if flat_color {
                v[0].color
            } else {
                let ch = |i: usize| (mix(&|v| f32::from(v.color[i])) + 0.5).clamp(0.0, 255.0) as u8;
                Color32::from_rgba_premultiplied(ch(0), ch(1), ch(2), ch(3))
            };
            blend(d, tint(sample(mix(&|v| v.uv.x), mix(&|v| v.uv.y)), color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Mesh;
    use egui::{ColorImage, Rect, pos2};

    fn draw(mesh: Mesh) -> Vec<u32> {
        let mut p = Painter::default();
        p.textures.insert(
            TextureId::default(),
            Texture {
                size: [1, 1],
                pixels: vec![Color32::WHITE],
            },
        );
        let mut px = vec![0; 100];
        let mut c = Canvas {
            width: 10,
            height: 10,
            pixels: &mut px,
        };
        let clip_rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 9.0));
        p.paint(
            &mut c,
            1.0,
            &[ClippedPrimitive {
                clip_rect,
                primitive: Primitive::Mesh(mesh),
            }],
        );
        px
    }

    #[test]
    fn translucent_square_has_no_seam() {
        let mut m = Mesh::default();
        let col = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        m.add_colored_rect(Rect::from_min_max(pos2(1.0, 1.0), pos2(9.0, 12.0)), col);
        let px = draw(m);
        // The diagonal shared by both triangles must be blended exactly once.
        for y in 0..10 {
            for x in 0..10 {
                let inside = (1..9).contains(&x) && (1..9).contains(&y);
                assert_eq!(
                    px[y * 10 + x],
                    if inside { 0x8064_0000 } else { 0 },
                    "{x},{y}"
                );
            }
        }
    }

    #[test]
    fn partial_texture_update() {
        let mut p = Painter::default();
        let set = |size, c, pos| {
            let image = ImageData::Color(std::sync::Arc::new(ColorImage::filled(size, c)));
            let d = egui::epaint::ImageDelta {
                image,
                options: Default::default(),
                pos,
            };
            TexturesDelta {
                set: vec![(TextureId::default(), d)],
                free: vec![],
            }
        };
        p.set_textures(&set([4, 4], Color32::BLACK, None));
        p.set_textures(&set([2, 1], Color32::WHITE, Some([1, 2])));
        let t = &p.textures[&TextureId::default()];
        assert_eq!(t.pixels.iter().filter(|c| **c == Color32::WHITE).count(), 2);
        assert_eq!(t.at(1, 2), Color32::WHITE);
    }

    #[test]
    fn quad_fast_path_and_zero_sized_texture_are_safe() {
        // 1:1 textured quad hits `quad()` fast path and copies exact texels.
        let mut p = Painter::default();
        p.textures.insert(
            TextureId::default(),
            Texture {
                size: [2, 2],
                pixels: vec![
                    Color32::from_rgba_premultiplied(255, 0, 0, 255),
                    Color32::from_rgba_premultiplied(0, 255, 0, 255),
                    Color32::from_rgba_premultiplied(0, 0, 255, 255),
                    Color32::TRANSPARENT,
                ],
            },
        );
        let mut m = Mesh::default();
        m.add_rect_with_uv(
            Rect::from_min_max(pos2(1.0, 1.0), pos2(3.0, 3.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let mut px = vec![0; 16];
        let mut c = Canvas {
            width: 4,
            height: 4,
            pixels: &mut px,
        };
        let clip_rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(4.0, 4.0));
        p.paint(
            &mut c,
            1.0,
            &[ClippedPrimitive {
                clip_rect,
                primitive: Primitive::Mesh(m.clone()),
            }],
        );
        assert_eq!(c.pixels[4 + 1], 0xffff_0000);
        assert_eq!(c.pixels[4 + 2], 0xff00_ff00);
        assert_eq!(c.pixels[8 + 1], 0xff00_00ff);
        assert_eq!(c.pixels[8 + 2], 0);

        // Zero-sized texture must be skipped cleanly instead of panicking.
        p.textures.insert(
            TextureId::default(),
            Texture {
                size: [0, 0],
                pixels: vec![],
            },
        );
        p.paint(
            &mut c,
            1.0,
            &[ClippedPrimitive {
                clip_rect,
                primitive: Primitive::Mesh(m),
            }],
        );
        assert!(px.iter().all(|&v| v == 0));
    }
}
