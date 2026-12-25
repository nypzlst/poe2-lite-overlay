//! Renders the panel to a raw image without opening a window:
//! `cargo run --example preview -- <out-dir>`
use std::time::{Duration, Instant};

use egui::{Event, Pos2, RawInput, Rect, ViewportId, vec2};
use poe2_lite_overlay::app::{App, Look, Tab, Update};
use poe2_lite_overlay::raster::{Canvas, Painter};
use poe2_lite_overlay::vision::Picture;
use poe2_lite_overlay::{stash::Day, ui};

struct Shot {
    ctx: egui::Context,
    painter: Painter,
    dir: String,
    t: f64,
}

impl Shot {
    fn frame(&mut self, app: &mut App, events: Vec<Event>, save: Option<&str>) {
        let (w, h, k) = (440usize, 928usize, 1.0f32);
        self.t += 0.1;
        let size = vec2(w as f32, h as f32) / k;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(self.t),
            events,
            focused: true,
            ..RawInput::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(k);
        let out = self.ctx.run(input, |ctx| ui::show(ctx, app, size.y));
        self.painter.set_textures(&out.textures_delta);
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut px = vec![0u32; w * h];
        let start = Instant::now();
        self.painter.paint(
            &mut Canvas {
                width: w,
                height: h,
                pixels: &mut px,
            },
            k,
            &shapes,
        );
        if let Some(name) = save {
            println!("{name}: отрисовка {:?}", start.elapsed());
            let mut raw: Vec<u8> = [w as u32, h as u32]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            raw.extend(px.iter().flat_map(|p| p.to_le_bytes()));
            std::fs::write(format!("{}/{name}.raw", self.dir), raw).unwrap();
        }
    }

    fn save(&mut self, app: &mut App, name: &str) {
        self.frame(app, vec![], None);
        // Icons arrive in the background.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            if app.poll() {
                self.frame(app, vec![], None);
            }
        }
        self.frame(app, vec![], Some(name));
    }
}

fn wait(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        app.poll();
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "не дождались: {what}, {:?}",
            app.db_error
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("output folder");
    let mut app = App::new(|| "2026-12-25".into(), || {});
    let ctx = egui::Context::default();
    ui::style(&ctx);
    let mut s = Shot {
        ctx,
        painter: Painter::default(),
        dir,
        t: 0.0,
    };
    s.save(&mut app, "0-start");
    wait(&mut app, "словари", |a| a.db.is_some());
    app.want_rates();
    wait(&mut app, "курсы", |a| !a.rates_busy);
    let text = std::fs::read_to_string("tests/fixtures/items_ru.txt").unwrap();
    let items: Vec<String> = text
        .split("Класс предмета:")
        .skip(1)
        .map(|t| format!("Класс предмета:{t}"))
        .collect();
    for (n, i) in [("1-staff", 0), ("2-belt", 3), ("3-unique", 5)] {
        app.item_text(&items[i], false);
        wait(&mut app, n, |a| {
            !matches!(a.check.as_ref().unwrap().look, Look::Busy)
        });
        s.save(&mut app, n);
    }
    app.keep_checked();
    app.item_text("Класс предмета: Валюта для размещения\nРедкость: Валюта\nСфера хаоса\n--------\nРазмер стопки: 15/20", false);
    s.save(&mut app, "4-currency");
    if let Ok(raw) = std::fs::read("tests/local/tab.raw") {
        let n = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let pixels = (8..raw.len()).step_by(4).map(n).collect();
        app.tab_picture(&Picture {
            width: n(0) as usize,
            height: n(4) as usize,
            pixels,
        });
    }
    // Made-up past days, only to see the chart.
    let last = app.stash.history.pop();
    for (d, v) in [
        ("2026-12-21", 0.6),
        ("2026-12-22", 0.9),
        ("2026-12-23", 0.8),
        ("2026-12-24", 1.3),
    ] {
        app.stash.history.push(Day {
            date: d.into(),
            exalted: v * 314.0,
            divine: v,
        });
    }
    app.stash.history.extend(last);
    s.save(&mut app, "5-stash");
    app.tab = Tab::Rates;
    s.save(&mut app, "6-rates");
    app.tab = Tab::Settings;
    s.save(&mut app, "7-settings");
    app.note = None;
    app.update = Update::Ready("9.9.9".into());
    s.save(&mut app, "8-update");
    app.update = Update::Failed("нет соединения с сервером".into());
    s.save(&mut app, "9-update-failed");
}
