//! The panel. Pure egui: draws `App` and records what the user asked for.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Instant;

use egui::scroll_area::ScrollSource;
use egui::{
    Align, Color32, ColorImage, CornerRadius, DragValue, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Label, Layout, Margin, RichText, ScrollArea, Sense, Stroke, TextStyle,
    TextureHandle, TextureOptions, Ui, vec2,
};

use crate::app::{Action, App, Auth, Check, Look, Tab, Update};
use crate::config::Slot;
use crate::deals::{Deal, Step};
use crate::guide::{Block, File, Place, State};
use crate::history::Past;
use crate::icons::Icons;
use crate::item::{Item, Rarity};
use crate::killers::Stone;
use crate::lang::Lang;
use crate::maps::{self, Danger};
use crate::ninja::{RateDay, Rates, Unit};
use crate::query::{Filter, Tag};
use crate::session::{Income, Stats, local};
use crate::stash::{Counted, Pile, Price};
use crate::statdb::{Db, Kind};
use crate::tablets::{self, Mark, Verdict};
use crate::tabs;
use crate::trade::{self, now};
use crate::update;
use crate::wear::{self, Advice, Answer, Comparison, Wardrobe};

/// Panel width in points; the height follows the content up to a limit.
pub const WIDTH: f32 = 440.0;
/// The window with trade requests lies over the game all the time.
pub const NARROW: f32 = 300.0;

const BG: Color32 = Color32::from_rgb(17, 16, 14);
const PANEL: Color32 = Color32::from_rgb(28, 26, 23);
const LINE: Color32 = Color32::from_rgb(58, 51, 40);
const TEXT: Color32 = Color32::from_rgb(222, 214, 200);
const DIM: Color32 = Color32::from_rgb(150, 140, 124);
const GOLD: Color32 = Color32::from_rgb(214, 176, 104);
const GOOD: Color32 = Color32::from_rgb(132, 190, 110);
const BAD: Color32 = Color32::from_rgb(222, 120, 96);

/// Uses the fonts Windows already has instead of bundling them.
pub fn style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut add = |name: &str, family: FontFamily, files: &[&str]| {
        for f in files {
            if let Ok(b) = std::fs::read(format!("{dir}{f}")) {
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(FontData::from_owned(b)));
                fonts.families.entry(family).or_default().push(name.into());
                return;
            }
        }
    };
    add(
        "text",
        FontFamily::Proportional,
        &["segoeui.ttf", "tahoma.ttf", "arial.ttf"],
    );
    add(
        "bold",
        bold(),
        &["seguisb.ttf", "tahomabd.ttf", "arialbd.ttf"],
    );
    let text = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(FontFamily::Monospace, text.clone());
    fonts.families.entry(bold()).or_insert(text);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        s.animation_time = 0.0;
        // Dragging a text moves the window instead of selecting letters.
        s.interaction.selectable_labels = false;
        s.text_styles = [
            (TextStyle::Body, 14.0),
            (TextStyle::Button, 14.0),
            (TextStyle::Small, 12.0),
            (TextStyle::Monospace, 14.0),
            (TextStyle::Heading, 18.0),
        ]
        .map(|(k, v)| (k, FontId::proportional(v)))
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.interact_size = vec2(24.0, 24.0);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 6.0;
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = BG;
        v.extreme_bg_color = Color32::from_rgb(10, 9, 8);
        v.selection.bg_fill = Color32::from_rgb(92, 72, 36);
        v.selection.stroke = Stroke::new(1.0_f32, TEXT);
        v.hyperlink_color = GOLD;
        v.text_cursor.blink = false;
        for (w, fill, line) in [
            (&mut v.widgets.inactive, Color32::from_rgb(44, 40, 34), LINE),
            (&mut v.widgets.hovered, Color32::from_rgb(62, 55, 44), GOLD),
            (&mut v.widgets.active, Color32::from_rgb(78, 66, 44), GOLD),
            (&mut v.widgets.open, Color32::from_rgb(52, 46, 38), GOLD),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, line);
            w.corner_radius = CornerRadius::same(4);
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    });
}

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn strong(t: impl Into<String>, size: f32) -> RichText {
    RichText::new(t).font(FontId::new(size, bold()))
}

fn small(t: impl Into<String>) -> RichText {
    RichText::new(t).size(12.0).color(DIM)
}

/// `12.5` -> `12,5`; thousands are grouped.
pub fn num(v: f64) -> String {
    // An empty sum is -0.0, and tiny losses would round to it.
    let v = if v.abs() < 0.000_05 { 0.0 } else { v };
    let digits =
        if v.abs() >= 100.0 || v == 0.0 || (v.abs() >= 1.0 && (v - v.round()).abs() < 0.005) {
            0
        } else if v.abs() >= 10.0 {
            1
        } else if v.abs() >= 0.1 {
            2
        } else {
            4
        };
    let s = format!("{v:.digits$}");
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    let (sign, whole) = whole.strip_prefix('-').map_or(("", whole), |w| ("-", w));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        out.push(',');
        out += frac;
    }
    out
}

/// A sum in the unit the player has chosen.
pub fn money(ex: f64, rates: &Rates, unit: Unit) -> String {
    let (id, price) = unit.of(ex, rates);
    in_unit(ex / price, id)
}

fn in_unit(n: f64, id: &str) -> String {
    let n = num(n);
    let word = match id {
        "divine" => "бож.",
        "chaos" => plural(&n, ["хаос", "хаоса", "хаосов"]),
        _ => "возв.",
    };
    format!("{n} {word}")
}

/// 1 хаос, 3 хаоса, 18,5 хаоса, 20 хаосов.
fn plural(n: &str, [one, few, many]: [&'static str; 3]) -> &'static str {
    let digits: Vec<char> = n.chars().filter(char::is_ascii_digit).collect();
    match digits.as_slice() {
        _ if n.contains(',') => few,
        [.., '1', _] => many,
        [.., '1'] => one,
        [.., '2'..='4'] => few,
        _ => many,
    }
}

/// The same sum in the other units, as far as it makes sense there.
fn also(ex: f64, rates: &Rates, unit: Unit) -> String {
    let (shown, _) = unit.of(ex, rates);
    let others = [Unit::Exalted, Unit::Chaos, Unit::Divine];
    let others = others.iter().map(|u| u.of(ex, rates));
    let mut out: Vec<String> = vec![];
    for (id, price) in others {
        let t = in_unit(ex / price, id);
        if id != shown && (ex / price).abs() >= 0.1 && !out.contains(&t) {
            out.push(t);
        }
    }
    out.join("  ·  ")
}

/// Trade id of the unit `money` picks.
fn unit(ex: f64, app: &App) -> &'static str {
    app.cfg.unit.of(ex, &app.rates).0
}

/// For sums of what the player has, see `Unit::for_total`.
fn total_unit(ex: f64, app: &App) -> Unit {
    app.cfg.unit.for_total(ex, &app.rates)
}

/// Where icons come from: the paths and the pictures themselves.
#[derive(Clone, Copy)]
struct Art<'a>(&'a Icons, Option<&'a Db>);

impl App {
    fn art(&self) -> Art<'_> {
        Art(&self.icons, self.db.as_deref())
    }
}

/// Takes its space at once, so nothing jumps when the picture arrives.
fn icon(ui: &mut Ui, art: Art<'_>, id: &str, size: f32) {
    let Some(path) = art.1.and_then(|d| d.icon(id)) else {
        return;
    };
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let k = ui.ctx().pixels_per_point();
    let px = (size * k).round().max(1.0);
    if let Some(t) = art.0.get(ui.ctx(), id, path, px as usize) {
        // Whole pixels, or the picture gets blurry.
        let at = egui::pos2((rect.min.x * k).round() / k, (rect.min.y * k).round() / k);
        let to = egui::Rect::from_min_size(at, vec2(px / k, px / k));
        let all = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter().image(t, to, all, Color32::WHITE);
    }
}

fn currency<'a>(id: &'a str, db: Option<&'a Db>) -> &'a str {
    match id {
        "exalted" => "возв.",
        "divine" => "бож.",
        "chaos" => "хаос",
        _ => db.and_then(|d| d.currency_name(id)).unwrap_or(id),
    }
}

fn ago(t: u64) -> String {
    match now().saturating_sub(t) {
        _ if t == 0 => "—".into(),
        s if s < 60 => "только что".into(),
        s if s < 3600 => format!("{} мин", s / 60),
        s if s < 86_400 => format!("{} ч", s / 3600),
        s => format!("{} дн", s / 86_400),
    }
}

fn rarity_color(r: Rarity) -> Color32 {
    match r {
        Rarity::Normal | Rarity::Other => Color32::from_rgb(214, 210, 204),
        Rarity::Magic => Color32::from_rgb(140, 150, 255),
        Rarity::Rare => Color32::from_rgb(246, 226, 120),
        Rarity::Unique => Color32::from_rgb(220, 128, 64),
        Rarity::Currency => Color32::from_rgb(200, 184, 146),
        Rarity::Gem => Color32::from_rgb(70, 190, 176),
    }
}

/// Draws one frame; `max_height` is the space available on screen.
pub fn show(ctx: &egui::Context, app: &mut App, max_height: f32) {
    let outer = Frame::new()
        .fill(BG)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12));
    let see_through = |c: Color32| c.gamma_multiply(if app.nap.awake { 0.85 } else { 0.4 });
    let narrow = Frame::new()
        .fill(see_through(BG))
        .stroke(Stroke::new(1.0_f32, see_through(LINE)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8));
    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            // Whatever is not a button moves the window. It comes first, so
            // that everything else lies on top of it.
            let all = ui.interact(ui.max_rect(), ui.id().with("move"), Sense::click_and_drag());
            if all.drag_started_by(egui::PointerButton::Primary) {
                app.actions.push(Action::Drag);
            }
            if app.small {
                let r = narrow.show(ui, |ui| {
                    ui.set_width(NARROW - 18.0);
                    deals(ui, app);
                });
                app.nap.area = r.response.rect;
                return;
            }
            outer.show(ui, |ui| {
                ui.set_width(WIDTH - 26.0);
                ui.set_max_height(max_height - 26.0);
                header(ui, app);
                ui.add_space(2.0);
                deals_line(ui, app);
                ask_about_deals(ui, app);
                new_version(ui, app);
                if let Some(n) = &app.note {
                    ui.colored_label(GOLD, n);
                }
                if let Some(e) = app.db_error.clone() {
                    ui.horizontal(|ui| {
                        ui.add(Label::new(RichText::new(e).color(BAD)).wrap());
                        if ui.button("Повторить").clicked() {
                            app.retry_dictionaries();
                        }
                    });
                }
                match app.tab {
                    Tab::Price => price(ui, app),
                    Tab::Stash => stash(ui, app),
                    Tab::Guide => guide(ui, app),
                    Tab::Session => session(ui, app),
                    Tab::Maps => maps_tab(ui, app),
                    Tab::Rates => rates(ui, app),
                    Tab::Settings => settings(ui, app),
                }
            });
        });
}

/// Never restarts on its own: the user may be in the middle of a fight.
fn new_version(ui: &mut Ui, app: &mut App) {
    let Update::Ready(v) = &app.update else {
        return;
    };
    let text = format!("Версия {v} установлена");
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).color(GOOD));
        if ui.button("Перезапустить").clicked() {
            app.actions.push(Action::Restart);
        }
        if ui.button("Что нового").clicked() {
            app.actions.push(Action::Open(update::PAGE.into()));
        }
    });
}

fn header(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        for (t, name) in [
            (Tab::Price, "Цена"),
            (Tab::Stash, "Стеш"),
            (Tab::Guide, "Гайд"),
            (Tab::Session, "Сессия"),
            (Tab::Maps, "Карты"),
            (Tab::Rates, "Курсы"),
            (Tab::Settings, "Настройки"),
        ] {
            let on = app.tab == t;
            let text = strong(name, 15.0).color(if on { GOLD } else { DIM });
            let r = ui.add(Label::new(text).selectable(false).sense(Sense::click()));
            if on {
                ui.painter().hline(
                    r.rect.x_range(),
                    r.rect.bottom() + 1.0,
                    Stroke::new(2.0_f32, GOLD),
                );
            }
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                app.tab = t;
                app.note = None;
                app.rebinding = None;
                if matches!(t, Tab::Stash | Tab::Session | Tab::Rates) {
                    app.want_rates();
                }
            }
            ui.add_space(4.0);
        }
        ui.with_layout(rtl(), |ui| {
            if ui
                .add(egui::Button::new(strong("×", 18.0)).frame(false))
                .clicked()
            {
                app.actions.push(Action::Close);
            }
            // Shows that the window can be moved.
            let (_, r) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            r.on_hover_cursor(egui::CursorIcon::Move);
        });
    });
    ui.separator();
}

mod deals;
mod guide;
#[path = "maps.rs"]
mod maps_view;
mod price;
mod rates;
mod session;
mod settings;
mod stash;

use deals::*;
use guide::*;
use maps_view::*;
use price::*;
use rates::*;
use session::*;
use settings::*;
use stash::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_are_shown_in_a_fitting_unit() {
        let r = Rates {
            exalted_per_divine: 350.0,
            divine: [("chaos".to_owned(), 0.04)].into(),
            ..Rates::default()
        };
        let auto = |ex| money(ex, &r, Unit::Auto);
        assert_eq!(auto(38.0), "38 возв.");
        assert_eq!(auto(-42.0), "-3 хаоса");
        assert_eq!(auto(259.0), "18,5 хаоса");
        assert_eq!(auto(294.0), "21 хаос");
        assert_eq!(auto(700.0), "2 бож.");
        assert_eq!(money(700.0, &r, Unit::Chaos), "50 хаосов");
        assert_eq!(money(154.0, &r, Unit::Chaos), "11 хаосов");
        assert_eq!(money(700.0, &r, Unit::Exalted), "700 возв.");
        assert_eq!(also(700.0, &r, Unit::Auto), "700 возв.  ·  50 хаосов");
        assert_eq!(also(1.0, &r, Unit::Auto), "");
        let total = |ex: f64| money(ex, &r, Unit::Auto.for_total(ex, &r));
        assert_eq!(total(-17.5), "-1,25 хаоса");
        assert_eq!(total(700.0), "2 бож.");
        assert_eq!(Unit::Exalted.for_total(700.0, &r), Unit::Exalted);
        // Not loaded yet.
        let none = Rates::default();
        assert_eq!(money(700.0, &none, Unit::Divine), "700 возв.");
        assert_eq!(also(700.0, &none, Unit::Chaos), "");
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), (1970, 1, 1));
        assert_eq!(date(19_782), (2024, 2, 29));
        assert_eq!(date(20_423), (2025, 12, 1));
        assert_eq!(date(20_813), (2026, 12, 26));
        assert_eq!(date(20_819), (2027, 1, 1));
        assert_eq!(date(20_878), (2027, 3, 1));
        assert_eq!(
            [0, 3480, 14_400, 4320].map(roughly).join(", "),
            "0 мин, 58 мин, 4 ч, 1 ч 12 мин"
        );
    }

    #[test]
    fn numbers_read_naturally() {
        assert_eq!(num(1.559), "1,56");
        assert_eq!(num(12.75), "12,8");
        assert_eq!(num(3.0), "3");
        assert_eq!(num(158_726.0), "158\u{a0}726");
        assert_eq!(num(-1234.0), "-1\u{a0}234");
        assert_eq!(num(0.0032), "0,0032");
    }

    #[test]
    fn sparkline_day_readout_shows_both_currencies() {
        let d = crate::stash::Day {
            date: "2026-12-28".into(),
            exalted: 2560.0,
            divine: 6.87,
        };
        assert_eq!(day_readout(&d), "28.12: 6,87 бож. (2\u{a0}560 возв.)");
        let small = crate::stash::Day {
            date: "2026-12-26".into(),
            exalted: 180.0,
            divine: 0.51,
        };
        assert_eq!(day_readout(&small), "26.12: 180 возв. (0,51 бож.)");
    }
}
