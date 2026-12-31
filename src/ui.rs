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

// ---------------------------------------------------------------- deals

const DEAL_USE: &str = "Пишешь продавцу, и появляется окошко: что и у кого покупаешь, за \
сколько и сколько уже ждёшь. Когда хотят купить у тебя, оно тоже появится. Для этого программа следит за журналом игры и из чата \
берёт только запросы на обмен. Ничего не хранит и не отправляет. Клики проходят сквозь окошко, пока \
не подержишь мышь на его кнопках 2 секунды.";
/// The rest waits until there is room.
const DEALS: usize = 4;

/// Asked once, where it cannot be missed: the chat is read only after a yes.
fn ask_about_deals(ui: &mut Ui, app: &mut App) {
    let c = &mut app.cfg;
    // The very first minutes have questions enough of their own.
    if c.deals || c.deals_asked || !c.tried || c.game_dir.is_empty() {
        return;
    }
    ui.label(strong("Показывать окошко личного обмена?", 15.0).color(GOLD));
    ui.label(small(DEAL_USE));
    ui.horizontal(|ui| {
        let (yes, no) = (ui.button("Показывать"), ui.button("Не нужно"));
        if yes.clicked() || no.clicked() {
            c.deals = yes.clicked();
            c.deals_asked = true;
            app.actions.push(Action::Apply);
        }
    });
    ui.separator();
}

/// The panel hides the small window; this line leads back to it.
fn deals_line(ui: &mut Ui, app: &mut App) {
    let n = app.deals.list.iter().filter(|d| d.done.is_none()).count();
    if n == 0 {
        return;
    }
    ui.horizontal(|ui| {
        ui.colored_label(GOLD, format!("Запросов на обмен: {n}"));
        if ui.button(RichText::new("Показать").size(13.0)).clicked() {
            app.actions.push(Action::Close);
        }
    });
}

fn deals(ui: &mut Ui, app: &mut App) {
    let now = crate::session::local_now();
    let (mut pressed, mut closed) = (None, None);
    let mut spots = vec![];
    let awake = app.nap.awake;
    ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
    ui.spacing_mut().button_padding = vec2(7.0, 1.0);
    ui.spacing_mut().interact_size.y = 18.0;
    if !awake {
        let w = &mut ui.visuals_mut().widgets.inactive;
        w.weak_bg_fill = w.weak_bg_fill.gamma_multiply(0.5);
    }
    for (n, d) in app.deals.list.iter().take(DEALS).enumerate() {
        if n > 0 {
            ui.separator();
        }
        ui.push_id(d.id, |ui| {
            row(ui, 18.0, rtl(), |ui| {
                let x = egui::Button::new(strong("×", 16.0)).frame(false);
                let x = ui.add(x).on_hover_text("Убрать");
                spots.push(x.rect);
                if x.clicked() {
                    closed = Some(d.id);
                }
                let time = span(d.done.unwrap_or(now).saturating_sub(d.since));
                if d.ask.incoming {
                    ui.label(small(time));
                } else {
                    let what = if d.done.is_some() {
                        "за"
                    } else {
                        "ждёшь"
                    };
                    ui.label(strong(format!("{what} {time}"), 13.0));
                }
                ui.with_layout(ltr(), |ui| {
                    let who = &d.ask.who;
                    let t = if d.ask.incoming {
                        format!("{who} покупает")
                    } else {
                        format!("У {who}")
                    };
                    let t = RichText::new(t).size(13.0).color(GOLD);
                    ui.add(Label::new(t).truncate());
                });
            });
            deal(ui, app, d);
            ui.horizontal(|ui| {
                for &step in d.steps() {
                    let name = match step {
                        Step::Invite => "Пригласить",
                        Step::Trade => "Обмен",
                        Step::Thank => "Спасибо",
                    };
                    let Some(line) = d.command(step) else {
                        continue;
                    };
                    let name = RichText::new(name).size(12.0);
                    let b = egui::Button::new(name).selected(d.step == Some(step));
                    let b = ui.add(b);
                    // The gaps between them count as well.
                    spots.push(b.rect.expand(4.0));
                    if b.on_hover_text(format!("Напишет в чат: {line}")).clicked() {
                        pressed = Some((d.id, step));
                    }
                }
                let (color, t) = if d.done.is_some() {
                    (GOOD, "Готово")
                } else if d.here {
                    (GOOD, "Уже здесь")
                } else if d.maybe {
                    (GOLD, "Уже куплено? Закрой ×")
                } else {
                    return;
                };
                ui.add(Label::new(RichText::new(t).size(12.0).color(color)).truncate());
            });
        });
    }
    let more = app.deals.list.len().saturating_sub(DEALS);
    if more > 0 {
        ui.separator();
        ui.label(small(format!("Ещё запросов: {more}")));
    }
    // Shows that something is going to happen if the mouse stays.
    if !awake && app.nap.rest > 0.0 {
        let r = ui.min_rect();
        let to = r.left() + r.width() * app.nap.rest;
        let line = Stroke::new(2.0_f32, GOLD);
        ui.painter().hline(r.left()..=to, r.bottom() + 4.0, line);
    }
    app.nap.spots = spots;
    if let Some((id, step)) = pressed {
        app.deal_step(id, step);
    }
    if let Some(id) = closed {
        app.deals.close(id);
    }
}

fn deal(ui: &mut Ui, app: &App, d: &Deal) {
    let ask = &d.ask;
    row(ui, 18.0, rtl(), |ui| {
        if let Some((n, id)) = &ask.price {
            let name = currency(id, app.db.as_deref());
            ui.label(strong(format!("{} {name}", num(*n)), 13.0).color(GOLD));
            icon(ui, app.art(), id, 16.0);
        }
        ui.with_layout(ltr(), |ui| {
            let name = ui.add(Label::new(strong(&ask.item, 13.0)).truncate());
            name.on_hover_text(&ask.item);
        });
    });
    if ask.incoming
        && let Some((tab, column, row)) = &ask.place
    {
        let t = format!("«{tab}», {column} столбец, {row} ряд");
        ui.add(Label::new(RichText::new(t).size(12.0)).truncate());
    }
    if !ask.extra.is_empty() {
        ui.add(Label::new(small(&ask.extra)).truncate())
            .on_hover_text(&ask.extra);
    }
}

// ---------------------------------------------------------------- price

fn price(ui: &mut Ui, app: &mut App) {
    let Some(mut c) = app.check.take() else {
        ui.add_space(6.0);
        ui.label("Наведи курсор на предмет в игре и нажми");
        ui.label(strong(app.cfg.price.label(), 20.0).color(GOLD));
        ui.add_space(6.0);
        first_steps(ui, app);
        return;
    };
    item_card(ui, app, &c.item);
    let stone = c.item.is_waystone();
    let compact = stone || c.inspect_only;
    if stone {
        waystone(ui, app, &c.item);
    } else if c.item.is_tablet() {
        tablet_card(ui, app, &c.item);
    }
    let put_on = verdict(ui, app, &mut c);
    let mut search = false;
    let mut keep = false;
    if let Some(id) = &c.rate_id {
        rate_card(ui, app, &c.item, id);
        keep = add_button(ui, c.added);
    } else {
        ui.add_space(2.0);
        let half = (ui.available_height() * 0.5).max(150.0);
        scroll().id_salt("filters").max_height(half).show(ui, |ui| {
            if compact {
                ui.collapsing(
                    small("Искать цену по свойствам"),
                    |ui| {
                        filters(ui, &mut c.search);
                    },
                );
            } else {
                filters(ui, &mut c.search);
            }
        });
        let limit = crate::query::budget(app.logged_in());
        if c.search.complexity() > limit {
            ui.horizontal(|ui| {
                let msg = if app.logged_in() {
                    format!("Выбрано слишком много фильтров (лимит — {limit})")
                } else {
                    format!("Слишком много фильтров (лимит без входа — {limit})")
                };
                ui.label(RichText::new(msg).size(12.0).color(GOLD));
                if !app.logged_in() {
                    let label = if app.auth == Auth::LoggingIn {
                        "Окно входа"
                    } else {
                        "Войти"
                    };
                    if ui.button(RichText::new(label).size(12.0)).clicked() {
                        app.start_login();
                    }
                }
            });
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let busy = matches!(c.look, Look::Busy) || waiting(&c.look).is_some();
            let b = egui::Button::new(strong(
                if compact {
                    "Узнать цену"
                } else {
                    "Искать"
                },
                14.0,
            ))
            .fill(Color32::from_rgb(92, 72, 36));
            search = ui.add_enabled(!busy, b).clicked();
            if !app.cfg.league.is_empty() && ui.button("Открыть в браузере").clicked()
            {
                let url = match &c.look {
                    Look::Done(f) => trade::page_url(app.cfg.lang, &app.cfg.league, &f.id),
                    _ => trade::query_url(
                        app.cfg.lang,
                        &app.cfg.league,
                        &c.search.body(app.cfg.status()),
                    ),
                };
                app.actions.push(Action::Open(url));
            }
            if let Look::Done(f) = &c.look
                && trade::typical(&f.listings, |x| app.rates.exalted(x)).is_some()
            {
                keep = add_button(ui, c.added);
            }
        });
        results(ui, app, &c.look);
        if app.auth == Auth::Expired
            && matches!(c.look, Look::Failed(_))
            && ui.button("Войти снова").clicked()
        {
            app.start_login();
        }
    }
    app.check = Some(c);
    if search {
        app.run_search();
    }
    if keep {
        app.keep_checked();
    }
    if let Some(place) = put_on {
        app.put_on(place);
    }
}

/// Where "this is on me" can put a thing, and how to call it. The order of
/// charms means nothing, so it is asked only which one has made way.
fn choices(places: &[&'static str], w: &Wardrobe) -> Vec<(&'static str, String)> {
    if places != wear::CHARMS {
        let name = |p: &&'static str| (*p, crate::guide::slot_name(p).to_owned());
        return places.iter().map(name).collect();
    }
    let free = places.iter().find(|p| !w.worn.contains_key(**p));
    let more = free.map(|p| (*p, "Ещё один".to_owned()));
    let known = places
        .iter()
        .filter_map(|p| Some((*p, format!("Вместо «{}»", w.worn.get(*p)?.title))));
    more.into_iter().chain(known).collect()
}

/// Wear, sell or throw away. Returns the place if the player says that the
/// item is worn there.
fn verdict(ui: &mut Ui, app: &App, c: &mut Check) -> Option<&'static str> {
    if !wear::is_gear(&c.item) || c.rate_id.is_some() {
        return None;
    }
    let price = match &c.look {
        Look::Done(f) => Some(trade::typical(&f.listings, |x| app.rates.exalted(x)).map(|p| p.0)),
        _ => None,
    };
    let a = c.advice.as_ref();
    let answer = a.map(|a| a.answer).unwrap_or_else(|| {
        if app.wardrobe.is_worn(&c.item) {
            Answer::On
        } else {
            Answer::Silent
        }
    });
    let (title, color) = match (answer, price) {
        _ if c.item.unidentified => ("Сначала опознай".into(), GOLD),
        (Answer::Wear, _) => ("Надеть".into(), GOOD),
        (Answer::Maybe, _) => ("Похоже на вещь из гайда".into(), GOOD),
        (Answer::On, _) => ("Это на тебе".into(), TEXT),
        (_, Some(Some(p))) if p >= app.cfg.junk => (
            format!(
                "Продать, похожие около {}",
                money(p, &app.rates, app.cfg.unit)
            ),
            GOLD,
        ),
        (_, Some(Some(p))) => (
            format!(
                "Можно выкинуть, похожие около {}",
                money(p, &app.rates, app.cfg.unit)
            ),
            DIM,
        ),
        (_, Some(None)) => ("Похожих не продают, цену не знаю".into(), DIM),
        (_, None) => match c.look {
            Look::Busy => ("Смотрю цену…".into(), DIM),
            _ if waiting(&c.look).is_some() => ("Цена чуть позже".into(), DIM),
            Look::Idle => ("Цену покажет кнопка «Искать»".into(), DIM),
            _ => ("Цену узнать не вышло".into(), DIM),
        },
    };
    let mut place = None;
    let places = wear::places(&c.item);
    let choices = choices(places, &app.wardrobe);
    row(ui, 26.0, rtl(), |ui| {
        let ask = |ui: &mut Ui, text: &str| {
            let r = ui.add(egui::Button::new(RichText::new(text).size(13.0)));
            r.on_hover_text("Запомню и буду сравнивать с этой вещью остальные.")
                .clicked()
        };
        match &choices[..] {
            _ if answer == Answer::On || c.item.unidentified => {}
            [] => {}
            [(one, _)] => {
                if ask(ui, "Это на мне") {
                    place = Some(*one);
                }
            }
            more => {
                ui.menu_button(RichText::new("Это на мне").size(13.0), |ui| {
                    for (p, name) in more {
                        if ask(ui, name) {
                            place = Some(*p);
                            ui.close();
                        }
                    }
                });
            }
        }
        ui.with_layout(ltr(), |ui| {
            ui.add(Label::new(strong(title, 16.0).color(color)).truncate());
        });
    });
    if c.item.unidentified {
        return place;
    }
    let mut why = vec![];
    match a {
        None if app.guide.mine.is_none() => {
            why.push("Выбери гайд во вкладке «Гайд», скажу, надевать ли".to_owned());
        }
        None if app.names_error.is_some() => why.push("Названия для гайда не загрузились".into()),
        None if places.is_empty() => {
            why.push("Такие вещи сверяю с гайдом только по имени".into());
        }
        None => why.push("Загружаю названия, чтобы сравнить с гайдом…".into()),
        // The one thing worth knowing: the rest can be unfolded.
        Some(Advice {
            instead: Some(x), ..
        }) => why.push(format!("Вместо «{x}», его нет в гайде")),
        Some(a) => {
            let of = a.have.len() + a.miss.len();
            match &a.unique {
                _ if !a.wanted.is_empty() => why.push(format!("По гайду: {}", a.wanted.join(", "))),
                Some(u)
                    if a.answer != Answer::No
                        && c.item.name.as_deref().is_some_and(|name| {
                            crate::text::name_key(name) == crate::text::name_key(u)
                        }) =>
                {
                    why.push("Эта вещь есть в гайде".into());
                }
                Some(u)
                    if a.worn.as_ref().is_some_and(|w| {
                        crate::text::name_key(&w.0) == crate::text::name_key(u)
                    }) && c.item.name.as_deref().is_some_and(|name| {
                        crate::text::name_key(name) == crate::text::name_key(u)
                    }) =>
                {
                    why.push("Такая же уже на тебе, сравни числа".into());
                }
                Some(u) => why.push(format!("В гайде здесь «{u}»")),
                None if a.other_kind => why.push("По гайду здесь другой вид оружия".into()),
                None if of == 0 && a.answer != Answer::Silent && places == wear::CHARMS => {
                    why.push("Такой оберег есть в гайде".into());
                }
                None if of == 0 => why.push("Гайд про это место ничего не говорит".into()),
                None => {
                    let mut t = format!("По гайду свойств: {} из {of}", a.have.len());
                    if let Some((_, n)) = &a.worn {
                        t += &format!(", на тебе {n} из {of}");
                    } else if !matches!(a.answer, Answer::On | Answer::Wear) {
                        t += ". Что на тебе, пока не знаю";
                    }
                    why.push(t);
                }
            }
            match a.base {
                Some(Ordering::Greater) => why.push("флакон лучше, чем на тебе".into()),
                Some(_) => why.push("флакон слабее, чем на тебе".into()),
                None => {}
            }
        }
    }
    if !why.is_empty() {
        ui.add(Label::new(small(why.join("  ·  "))).truncate());
    }
    let worn_slots = app.wardrobe.worn_places(&c.item);
    let preferred = c
        .compare_place
        .as_deref()
        .or_else(|| a.map(|a| a.place.as_str()));
    if let Some(cmp) = app.wardrobe.compare(&c.item, preferred) {
        gear_delta(ui, &cmp, &worn_slots, &mut c.compare_place);
    }
    if let Some(a) = a.filter(|a| !a.other_kind && !(a.have.is_empty() && a.miss.is_empty())) {
        ui.collapsing(
            small("Что с гайдом (числа из гайда)"),
            |ui| {
                if places.len() > 1 {
                    ui.label(small(crate::guide::slot_name(&a.place)));
                }
                for (name, list, color) in [
                    ("Есть", &a.have, GOOD),
                    ("Не хватает", &a.miss, DIM),
                    ("Потеряешь", &a.lose, BAD),
                ] {
                    if !list.is_empty() {
                        let t = format!("{name}: {}", list.join(", "));
                        ui.label(RichText::new(t).size(12.0).color(color));
                    }
                }
            },
        );
    }
    place
}

fn gear_delta(
    ui: &mut Ui,
    cmp: &Comparison,
    worn_slots: &[&'static str],
    picked: &mut Option<String>,
) {
    match cmp {
        Comparison::NeedsResave { worn_title } => {
            ui.label(small(format!(
                "Обнови «Это на мне» на «{worn_title}», чтобы видеть разницу в числах."
            )));
        }
        Comparison::Ready {
            worn_title,
            place,
            deltas,
        } => {
            ui.add_space(2.0);
            Frame::new()
                .fill(PANEL)
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(small(format!("Сравнение с «{worn_title}»")));
                        if worn_slots.len() > 1 {
                            for &slot in worn_slots {
                                let on = place == slot;
                                let name = crate::guide::slot_name(slot);
                                if ui
                                    .selectable_label(on, RichText::new(name).size(11.5))
                                    .clicked()
                                {
                                    *picked = Some(slot.to_owned());
                                }
                            }
                        }
                    });
                    if deltas.is_empty() {
                        ui.label(small("Основные числа совпадают"));
                        return;
                    }
                    let mut warned = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 2.0);
                        for d in deltas {
                            warned |= d.warn;
                            let sign = if d.diff > 0.0 { "+" } else { "" };
                            let text =
                                format!("{} {sign}{}{}", d.label, num(d.diff.round()), d.suffix);
                            let color = if d.diff > 0.0 {
                                GOOD
                            } else if d.warn {
                                BAD
                            } else {
                                GOLD
                            };
                            ui.label(RichText::new(text).size(12.5).color(color));
                        }
                    });
                    if warned {
                        ui.label(
                            RichText::new("Проверь, хватит ли характеристик и сопротивлений")
                                .size(11.5)
                                .color(GOLD),
                        );
                    }
                });
        }
    }
}

/// What there is to try, for somebody who has just started. Goes away when
/// everything is done or when told to.
fn first_steps(ui: &mut Ui, app: &mut App) {
    if app.cfg.no_hints {
        return;
    }
    let (price, count) = (app.cfg.price.label(), app.cfg.snapshot.label());
    let steps = [
        (
            app.cfg.tried,
            format!("Узнай цену: {price} на любой вещи"),
            None,
        ),
        (
            !app.stash.tabs.is_empty(),
            format!("Посчитай стеш: открой вкладку с валютой и нажми {count}"),
            None,
        ),
        (
            app.guide.mine.is_some(),
            "Выбери гайд, по которому играешь".into(),
            Some(Tab::Guide),
        ),
        (
            !app.wardrobe.worn.is_empty(),
            format!("Покажи, что на тебе: {price} на надетой вещи и «Это на мне»"),
            None,
        ),
        (
            !app.cfg.dangers.is_empty(),
            "Отметь свойства карт, которые не тянешь".into(),
            Some(Tab::Maps),
        ),
        (
            app.cfg.read_log,
            "Включи статистику сессии".into(),
            Some(Tab::Session),
        ),
    ];
    if steps.iter().all(|s| s.0) {
        return;
    }
    ui.separator();
    ui.label(strong("Первые шаги", 16.0));
    if !app.cfg.tried {
        ui.label(small(
            "Игра должна идти в окне без рамки: поверх полного экрана программу не видно.",
        ));
    }
    for (mut done, text, tab) in steps {
        ui.horizontal(|ui| {
            ui.add_enabled(false, egui::Checkbox::without_text(&mut done));
            ui.with_layout(rtl(), |ui| {
                if let Some(t) = tab.filter(|_| !done)
                    && ui.button(RichText::new("Открыть").size(13.0)).clicked()
                {
                    app.tab = t;
                }
                ui.with_layout(ltr(), |ui| {
                    let color = if done { DIM } else { TEXT };
                    let text = RichText::new(text).size(13.0).color(color);
                    ui.add(Label::new(text).wrap());
                });
            });
        });
    }
    ui.add_space(2.0);
    if ui.button(small("Больше не показывать")).clicked() {
        app.cfg.no_hints = true;
        app.actions.push(Action::Apply);
    }
}

fn add_button(ui: &mut Ui, added: bool) -> bool {
    let t = if added {
        "Уже в стеше"
    } else {
        "Добавить к стешу"
    };
    ui.add_enabled(!added, egui::Button::new(t)).clicked()
}

fn item_card(ui: &mut Ui, app: &App, it: &Item) {
    let color = rarity_color(it.rarity);
    let title = it.name.as_deref().unwrap_or(&it.base);
    ui.horizontal(|ui| {
        if let Some(id) = &it.currency_id {
            icon(ui, app.art(), id, 26.0);
        }
        ui.add(Label::new(strong(title, 17.0).color(color)).truncate());
    });
    let mut facts = vec![];
    if it.name.is_some() {
        facts.push(it.base.clone());
    }
    facts.extend(it.ilvl.map(|l| format!("ур. {l}")));
    for (on, t) in [
        (it.twice_corrupted, "дважды осквернён"),
        (it.corrupted && !it.twice_corrupted, "осквернён"),
        (it.sanctified, "освящён"),
        (it.mirrored, "отражён"),
        (it.unidentified, "не опознан"),
        (it.fractured, "расколот"),
    ] {
        if on {
            facts.push(t.into());
        }
    }
    if it.stack > 1 {
        facts.push(format!("{} шт.", it.stack));
    }
    ui.horizontal_wrapped(|ui| {
        if !facts.is_empty() {
            ui.add(Label::new(small(facts.join("  ·  "))).truncate());
        }
        if let Some(max) = it.max_affixes() {
            let open = it.prefixes < max || it.suffixes < max;
            let color = if open { GOOD } else { DIM };
            let txt = format!("П: {}/{max} · С: {}/{max}", it.prefixes, it.suffixes);
            ui.label(RichText::new(txt).size(12.0).color(color))
                .on_hover_text(if open {
                    "Есть свободный слот под префикс или суффикс (крафт)"
                } else {
                    "Все слоты префиксов и суффиксов заняты"
                });
        }
    });
    if it.is_exceptional() {
        let mut details = vec![];
        if let Some(q) = it.quality.filter(|&q| q > 20) {
            details.push(format!("качество {q}%"));
        }
        let max_s = it.normal_max_sockets();
        if max_s > 0 && it.sockets > max_s {
            details.push(format!("{} гнёзд", it.sockets));
        }
        let msg = if details.is_empty() {
            "★ Исключительная база — ценная, не выкидывай!".to_owned()
        } else {
            format!(
                "★ Исключительная база ({}) — не выкидывай!",
                details.join(", ")
            )
        };
        ui.label(strong(msg, 12.5).color(GOLD));
    } else if it.is_chance_base() {
        ui.label(strong("★ База под Сферу удачи — ценится на трейде!", 12.5).color(GOLD));
    }
}

fn rate_card(ui: &mut Ui, app: &App, it: &Item, id: &str) {
    let Some(ex) = app.rates.exalted(id) else {
        return;
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        icon(ui, app.art(), unit(ex, app), 28.0);
        ui.label(strong(money(ex, &app.rates, app.cfg.unit), 24.0).color(GOLD));
    });
    let other = also(ex, &app.rates, app.cfg.unit);
    if !other.is_empty() {
        ui.label(small(other + " за штуку"));
    }
    if it.stack > 1 {
        ui.label(format!(
            "Вся стопка, {} шт.: {}",
            it.stack,
            money(ex * f64::from(it.stack), &app.rates, app.cfg.unit)
        ));
    }
    ui.label(small(format!(
        "Курс poe.ninja, обновлён: {}",
        ago(app.rates.updated)
    )));
    ui.add_space(4.0);
}

fn filters(ui: &mut Ui, s: &mut crate::query::Search) {
    if s.category.is_some()
        && s.waystone_tier.is_none()
        && s.name.is_none()
        && let Some(b) = s.base.clone()
    {
        ui.checkbox(
            &mut s.same_base,
            RichText::new(format!("Только «{b}»")).size(13.0),
        );
    }
    let extra = |f: &Filter| match f.tag {
        Tag::Property => {
            !f.on
                && !matches!(&f.target, crate::query::Target::Property("equipment_filters", id) if *id != "rune_sockets" && *id != "crit" && *id != "aps")
        }
        Tag::Mod(k) => k == Kind::Rune,
        Tag::Total => false,
    };
    // Decide once per item so rows do not jump when a box is ticked.
    let id = ui.id().with("extra");
    let key: String = s.filters.iter().map(|f| f.label.as_str()).collect();
    let hidden: Vec<bool> = match ui.data(|d| d.get_temp::<(String, Vec<bool>)>(id)) {
        Some((k, v)) if k == key => v,
        _ => {
            let v: Vec<bool> = s.filters.iter().map(extra).collect();
            ui.data_mut(|d| d.insert_temp(id, (key, v.clone())));
            v
        }
    };
    for (f, _) in s.filters.iter_mut().zip(&hidden).filter(|(_, h)| !**h) {
        filter_row(ui, f);
    }
    ui.collapsing(small("Дополнительно"), |ui| {
        ui.checkbox(
            &mut s.hide_corrupted,
            RichText::new("Без осквернённых").size(13.0),
        );
        for (f, _) in s.filters.iter_mut().zip(&hidden).filter(|(_, h)| **h) {
            filter_row(ui, f);
        }
    });
}

/// Best possible roll is 100 %, the worst is 0 %.
fn roll_percent(f: &Filter) -> Option<u32> {
    let ((a, b), v) = (f.range?, f.value?);
    (b > a).then(|| ((v - a) / (b - a) * 100.0).round().clamp(0.0, 100.0) as u32)
}

/// A number field that speaks the same decimal comma as the rest.
fn number<N: egui::emath::Numeric>(v: &mut N) -> DragValue<'_> {
    DragValue::new(v)
        .custom_formatter(|n, _| num(n))
        .custom_parser(|s| {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            s.replace(',', ".").parse().ok()
        })
}

/// One line of fixed height with everything centred vertically.
fn row<R>(ui: &mut Ui, height: f32, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), layout, add)
        .inner
}

/// Moves with the wheel and the bar. Pulling the content moves the window.
fn scroll() -> ScrollArea {
    ScrollArea::vertical().scroll_source(ScrollSource {
        drag: false,
        ..ScrollSource::ALL
    })
}

fn ltr() -> Layout {
    Layout::left_to_right(Align::Center)
}

fn rtl() -> Layout {
    Layout::right_to_left(Align::Center)
}

/// Fixed-width, right-aligned cell.
fn cell(ui: &mut Ui, width: f32, text: RichText) {
    ui.allocate_ui_with_layout(vec2(width, ui.available_height()), rtl(), |ui| {
        ui.set_min_width(width);
        ui.label(text);
    });
}

fn filter_row(ui: &mut Ui, f: &mut Filter) {
    row(ui, 24.0, ltr(), |ui| {
        ui.spacing_mut().button_padding.y = 1.0;
        ui.checkbox(&mut f.on, "");
        ui.with_layout(rtl(), |ui| {
            if let Some(m) = &mut f.min {
                let speed = (m.abs() / 100.0).max(0.1);
                let prefix = if f.inverted { "до " } else { "от " };
                let w = number(m).speed(speed).max_decimals(1).prefix(prefix);
                if ui.add_sized(vec2(66.0, 22.0), w).changed() {
                    f.on = true;
                }
            } else {
                ui.add_space(74.0);
            }
            if let Some(t) = f.tier {
                let c = match t {
                    1 => GOOD,
                    2 => GOLD,
                    _ => DIM,
                };
                let r = ui.label(strong(format!("T{t}"), 12.0).color(c));
                r.on_hover_text("Тир свойства: T1 — лучший");
            }
            if let Some(p) = roll_percent(f) {
                let c = if p >= 80 { GOOD } else { DIM };
                let r = ui.label(RichText::new(format!("{p}%")).size(12.0).color(c));
                r.on_hover_text("Насколько удачно выпало число внутри своего уровня");
            }
            ui.with_layout(ltr(), |ui| {
                let color = match f.tag {
                    Tag::Total | Tag::Property => GOLD,
                    Tag::Mod(Kind::Rune) => Color32::from_rgb(140, 180, 220),
                    Tag::Mod(Kind::Implicit | Kind::Enchant) => DIM,
                    Tag::Mod(Kind::Desecrated) => Color32::from_rgb(150, 190, 130),
                    Tag::Mod(Kind::Fractured) => Color32::from_rgb(200, 176, 120),
                    _ => TEXT,
                };
                let label = match (f.tag, f.value) {
                    (Tag::Property, Some(v)) => format!("{}: {}", f.label, num(v)),
                    _ => f.label.clone(),
                };
                let color = if f.on {
                    color
                } else {
                    color.gamma_multiply(0.75)
                };
                let text = RichText::new(label).size(13.0).color(color);
                let label = Label::new(text)
                    .truncate()
                    .selectable(false)
                    .sense(Sense::click());
                let mut r = ui.add(label);
                if !f.hint.is_empty() {
                    r = r.on_hover_text(&f.hint);
                }
                if r.clicked() {
                    f.on = !f.on;
                }
            });
        });
    });
}

fn waiting(l: &Look) -> Option<u64> {
    let Look::Wait(until) = l else { return None };
    let left = until
        .saturating_duration_since(Instant::now())
        .as_secs_f32();
    (left > 0.0).then_some(left.ceil() as u64)
}

/// Common states of a request; true when there is a result to show.
fn progress(ui: &mut Ui, l: &Look) -> bool {
    match l {
        Look::Idle => {}
        Look::Busy => {
            ui.label(small("Ищу на сайте торговли…"));
        }
        Look::Failed(e) => {
            ui.add(Label::new(RichText::new(e).color(BAD)).wrap());
        }
        Look::Wait(_) => match waiting(l) {
            Some(s) => {
                ui.colored_label(
                    GOLD,
                    format!("Сайт ограничил частоту запросов, подожди {s} с"),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
            }
            None => {
                ui.label(small("Можно искать снова"));
            }
        },
        Look::Done(_) => return true,
    }
    false
}

fn results(ui: &mut Ui, app: &App, look: &Look) {
    if !progress(ui, look) {
        return;
    }
    let Look::Done(f) = look else { return };
    if f.listings.is_empty() {
        ui.label("Похожих предметов нет. Сними часть галочек или уменьши числа.");
        return;
    }
    Frame::new()
        .fill(PANEL)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            match trade::typical(&f.listings, |c| app.rates.exalted(c)) {
                Some((ex, n)) => {
                    ui.horizontal(|ui| {
                        ui.label(strong("≈", 20.0).color(GOLD));
                        icon(ui, app.art(), unit(ex, app), 24.0);
                        ui.label(strong(money(ex, &app.rates, app.cfg.unit), 20.0).color(GOLD));
                        ui.label(small(format!("середина {n} дешёвых лотов")));
                    });
                    let other = also(ex, &app.rates, app.cfg.unit);
                    if !other.is_empty() {
                        ui.label(small(other));
                    }
                }
                None if app.rates_busy => {
                    ui.label(small("Загружаю курсы…"));
                }
                None => {
                    ui.label(small("Нет курсов, чтобы сравнить цены"));
                }
            }
            let total = if f.total >= 10_000 {
                "больше 10 000".into()
            } else {
                num(f.total as f64)
            };
            let fresh = f.fresh.map(|t| format!(" {t}, всего лотов слишком много"));
            let fresh = fresh.unwrap_or_default();
            ui.label(small(format!("Найдено: {total}{fresh}")));
        });
    let typical = trade::typical(&f.listings, |c| app.rates.exalted(c)).map_or(0.0, |t| t.0);
    scroll()
        .id_salt("listings")
        .max_height(ui.available_height().max(120.0))
        .show(ui, |ui| {
            for l in &f.listings {
                row(ui, 20.0, rtl(), |ui| {
                    cell(ui, 62.0, small(ago(l.listed)));
                    // All in one unit, to compare them at a glance.
                    let (id, price) = app.cfg.unit.of(typical, &app.rates);
                    let rate = app.rates.exalted(&l.currency);
                    let same = rate.filter(|_| l.currency != id);
                    let same = same.map(|r| in_unit(l.amount * r / price, id));
                    cell(ui, 90.0, small(same.unwrap_or_default()));
                    ui.with_layout(ltr(), |ui| {
                        icon(ui, app.art(), &l.currency, 18.0);
                        let name = currency(&l.currency, app.db.as_deref());
                        ui.add(Label::new(format!("{} {name}", num(l.amount))).truncate())
                            .on_hover_text(&l.title);
                    });
                });
            }
        });
}

// ---------------------------------------------------------------- stash

fn stash(ui: &mut Ui, app: &mut App) {
    let r = &app.rates;
    let total = app.stash.total(r);
    ui.horizontal(|ui| {
        let u = total_unit(total, app);
        icon(ui, app.art(), u.of(total, r).0, 32.0);
        ui.label(strong(money(total, r, u), 28.0).color(GOLD));
    });
    let line = also(total, r, total_unit(total, app));
    if !line.is_empty() {
        ui.label(small(line));
    }
    if let Some((d, since)) = app.stash.change() {
        let d = d * r.exalted_per_divine;
        let d = signed(d, r, total_unit(d, app));
        ui.label(small(format!("{d} с {}", short_date(since))));
    }
    if app.rates_busy {
        ui.label(small("Обновляю курсы…"));
    } else if let Some(e) = &app.rates_error {
        ui.label(RichText::new(format!("Курсы: {e}")).size(12.0).color(BAD));
    }
    sparkline(ui, &app.stash.history);

    let mut changed = false;
    scroll()
        .id_salt("stash")
        .max_height(ui.available_height())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            changed |= counted_tabs(ui, app);
            ui.add_space(6.0);
            changed |= kept_items(ui, app);
            ui.add_space(6.0);
            lots(ui, app);
        });
    if changed {
        app.stash_changed();
    }
}

fn short_date(d: &str) -> String {
    let mut p = d.split('-').skip(1);
    match (p.next(), p.next()) {
        (Some(m), Some(d)) => format!("{d}.{m}"),
        _ => d.to_owned(),
    }
}

/// `в 4:37`, with the date unless it was today.
fn moment(unix: u64) -> String {
    let (t, now) = (local(unix), local(trade::now()));
    let time = format!("в {}", clock(t));
    if t / 86_400 == now / 86_400 {
        return time;
    }
    format!("{} {time}", day_of(t))
}

/// Year, month and day, counted in days from 1970-01-01.
fn date(days: u64) -> (u64, u64, u64) {
    // Years that begin in March have their odd day at the end.
    let days = days + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let (month, next) = if m < 10 { (m + 3, 0) } else { (m - 9, 1) };
    let day = of_year - (153 * m + 2) / 5 + 1;
    (era * 400 + year + next, month, day)
}

/// `25.12`, and `25.12.25` if that was not this year.
fn day_of(local_time: u64) -> String {
    let (year, month, day) = date(local_time / 86_400);
    if year == date(local(trade::now()) / 86_400).0 {
        format!("{day}.{month:02}")
    } else {
        format!("{day}.{month:02}.{:02}", year % 100)
    }
}

fn day_readout(d: &crate::stash::Day) -> String {
    let date = short_date(&d.date);
    if d.divine >= 1.0 {
        format!("{date}: {} бож. ({} возв.)", num(d.divine), num(d.exalted))
    } else if d.divine > 0.0 {
        format!("{date}: {} возв. ({} бож.)", num(d.exalted), num(d.divine))
    } else {
        format!("{date}: {} возв.", num(d.exalted))
    }
}

fn sparkline(ui: &mut Ui, days: &[crate::stash::Day]) {
    if days.len() < 2 {
        return;
    }
    let days = &days[days.len().saturating_sub(30)..];
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let top = days.iter().map(|d| d.divine).fold(0.0, f64::max).max(1e-9);
    let at = |i: usize| {
        let x = rect.left() + 3.0 + (rect.width() - 6.0) * i as f32 / (days.len() - 1) as f32;
        egui::pos2(
            x,
            rect.bottom() - 3.0 - (days[i].divine / top) as f32 * (rect.height() - 6.0),
        )
    };
    let points: Vec<_> = (0..days.len()).map(at).collect();
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, LINE));
    let last = points[points.len() - 1];
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(2.0_f32, GOLD)));
    ui.painter().circle_filled(last, 3.0, GOLD);
    if let Some(p) = r.hover_pos() {
        let step = (rect.width() - 6.0) / (days.len() - 1) as f32;
        let i = (((p.x - rect.left() - 3.0) / step).round().max(0.0) as usize).min(days.len() - 1);
        let pt = at(i);
        ui.painter()
            .vline(pt.x, rect.y_range(), Stroke::new(1.0_f32, DIM));
        ui.painter().circle_filled(pt, 5.0, GOLD);
        ui.painter().circle_filled(pt, 3.0, TEXT);
        let tip = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            ui.id().with("spark_tip"),
        ));
        let galley = tip.layout_no_wrap(day_readout(&days[i]), FontId::proportional(12.0), TEXT);
        let pad = vec2(6.0, 3.0);
        let size = galley.size() + pad * 2.0;
        let x = (pt.x - size.x / 2.0).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
        let y = (rect.top() - size.y - 4.0).max(4.0);
        let box_rect = egui::Rect::from_min_size(egui::pos2(x, y), size);
        tip.rect(
            box_rect,
            CornerRadius::same(4),
            Color32::from_rgb(24, 21, 18),
            Stroke::new(1.0_f32, GOLD),
            egui::StrokeKind::Outside,
        );
        tip.galley(box_rect.min + pad, galley, TEXT);
    }
}

fn section(ui: &mut Ui, title: &str, sum: Option<String>) {
    ui.horizontal(|ui| {
        ui.label(strong(title, 15.0));
        if let Some(s) = sum {
            ui.with_layout(rtl(), |ui| ui.label(strong(s, 14.0).color(GOLD)));
        }
    });
}

/// The name of a tab, cut out of the screenshot.
fn tab_name(ui: &mut Ui, t: &Counted) {
    let plain = |ui: &mut Ui| {
        ui.label(strong(
            match t.kind {
                tabs::Kind::Currency => "Валютная вкладка",
                _ => "Вкладка",
            },
            13.0,
        ));
    };
    let Some(l) = &t.label else {
        return plain(ui);
    };
    let key = egui::Id::new(("tab name", t.id));
    let known = ui
        .data(|d| d.get_temp::<(u64, TextureHandle)>(key))
        .filter(|(saved_time, _)| *saved_time == t.time)
        .map(|(_, tex)| tex);
    let texture = known.or_else(|| {
        let px: Vec<Color32> = l
            .colors()
            .into_iter()
            .map(|[r, g, b]| Color32::from_rgb(r, g, b))
            .collect();
        if px.is_empty() {
            return None;
        }
        let image = ColorImage::new([l.w, px.len() / l.w], px);
        let new =
            ui.ctx()
                .load_texture(format!("tab-name-{}", t.id), image, TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(key, (t.time, new.clone())));
        Some(new)
    });
    let Some(x) = texture else {
        return plain(ui);
    };
    let size = x.size_vec2() * (20.0 / x.size_vec2().y);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter().image(x.id(), rect, all, Color32::WHITE);
}

/// The system font has no such sign.
fn arrow(ui: &mut Ui, open: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
    let points = if open {
        [(0.0, 0.2), (1.0, 0.2), (0.5, 0.8)]
    } else {
        [(0.2, 0.0), (0.8, 0.5), (0.2, 1.0)]
    };
    let at = |(x, y)| rect.lerp_inside(vec2(x, y));
    let shape = egui::Shape::convex_polygon(points.map(at).to_vec(), color, egui::Stroke::NONE);
    ui.painter().add(shape);
}

fn counted_tabs(ui: &mut Ui, app: &mut App) -> bool {
    let some = !app.stash.tabs.is_empty();
    let sum = some.then(|| {
        let ex = app.stash.tabs_total(&app.rates);
        money(ex, &app.rates, total_unit(ex, app))
    });
    section(ui, "Валюта по вкладкам", sum);
    let hint = app.cfg.snapshot.label();
    ui.label(small(if some {
        format!("Открой вкладку в игре и нажми {hint}: она добавится или обновится.")
    } else {
        format!("Открой любую вкладку тайника и нажми {hint}. Так по очереди все вкладки.")
    }));
    if let Some((n, of)) = app.book_busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(small(format!(
                "Загружаю картинки валюты, это один раз: {n} из {of}"
            )));
        });
    }
    let mut changed = false;
    let mut forget = None;
    let mut tabs = std::mem::take(&mut app.stash.tabs);
    for t in &mut tabs {
        let open = app.open == Some(t.id);
        let full = row(ui, 26.0, rtl(), |ui| {
            let x = ui.add(egui::Button::new("×").frame(false));
            if x.on_hover_text("Убрать вкладку из подсчёта").clicked() {
                forget = Some(t.id);
            }
            let total = t.total(&app.rates);
            ui.label(strong(
                money(total, &app.rates, total_unit(total, app)),
                13.0,
            ));
            ui.with_layout(ltr(), |ui| {
                let rest = ui.available_rect_before_wrap();
                let r = ui.interact(rest, ui.id().with(("tab", t.id)), Sense::click());
                let color = if r.hovered() { TEXT } else { DIM };
                arrow(ui, open, color);
                tab_name(ui, t);
                ui.add(Label::new(small(ago(t.time))).truncate());
                r.on_hover_cursor(egui::CursorIcon::PointingHand)
            })
            .inner
        });
        if full.clicked() {
            app.open = (!open).then_some(t.id);
        }
        if open {
            changed |= piles(ui, app, t);
            ui.add_space(4.0);
        }
    }
    app.stash.tabs = tabs;
    if let Some(id) = forget {
        app.forget_tab(id);
    }
    changed
}

fn piles(ui: &mut Ui, app: &mut App, t: &mut Counted) -> bool {
    if t.piles.is_empty() {
        ui.label(small("Валюты нет. Вещи программа здесь не считает."));
        return false;
    }
    let mut changed = false;
    let mut fixed = None;
    let mut order: Vec<usize> = (0..t.piles.len()).collect();
    let worth = |p: &Pile| app.rates.exalted(p.id()).unwrap_or(0.0) * f64::from(p.count);
    order.sort_by(|a, b| worth(&t.piles[*b]).total_cmp(&worth(&t.piles[*a])));
    // Sorting while a number is being typed would move the row away.
    let id = ui.id().with(("order", t.id));
    let editing = ui.ctx().memory(|m| m.focused().is_some()) || ui.input(|i| i.pointer.any_down());
    if editing
        && let Some(o) = ui
            .data(|d| d.get_temp::<Vec<usize>>(id))
            .filter(|o| o.len() == order.len())
    {
        order = o;
    }
    ui.data_mut(|d| d.insert_temp(id, order.clone()));
    for i in order {
        let p = &mut t.piles[i];
        let dirty_id = ui.id().with(("pile_dirty", t.id, i));
        ui.horizontal(|ui| {
            let w = number(&mut p.count).speed(0.1).range(0..=9_999_999);
            let r = ui.add_sized(vec2(56.0, 22.0), w);
            if r.changed() {
                changed = true;
                ui.data_mut(|d| d.insert_temp(dirty_id, true));
            }
            // Learn only after an actual edit finishes, never on bare focus loss.
            if (r.lost_focus() || r.drag_stopped())
                && ui.data(|d| d.get_temp::<bool>(dirty_id).unwrap_or(false))
            {
                ui.data_mut(|d| d.insert_temp(dirty_id, false));
                fixed = Some((i, p.count));
            }
            if p.check {
                ui.label(RichText::new("проверь").size(12.0).color(BAD));
            }
            let name = |id: &str| {
                let n = app.db.as_deref().and_then(|d| d.currency_name(id));
                n.unwrap_or(id).to_owned()
            };
            ui.with_layout(rtl(), |ui| {
                let price = app.rates.exalted(p.id());
                ui.label(small(price.map_or("нет цены".into(), |r| {
                    money(r * f64::from(p.count), &app.rates, app.cfg.unit)
                })));
                ui.with_layout(ltr(), |ui| {
                    icon(ui, app.art(), p.id(), 20.0);
                    let text = RichText::new(name(p.id())).size(13.0);
                    if p.ids.len() < 2 {
                        ui.add(Label::new(text).truncate());
                        return;
                    }
                    let mut pick = 0;
                    let b = ui.menu_button(text.color(GOLD), |ui| {
                        ui.label(small("Выглядят одинаково. Что здесь лежит?"));
                        for (n, id) in p.ids.iter().enumerate() {
                            if ui.button(name(id)).clicked() {
                                pick = n;
                                ui.close();
                            }
                        }
                    });
                    b.response.on_hover_text(
                        "На картинке не отличить. Взята самая дешёвая, нажми, чтобы выбрать.",
                    );
                    if pick > 0 {
                        p.ids[..=pick].rotate_right(1);
                        changed = true;
                    }
                });
            });
        });
    }
    if let Some((i, n)) = fixed {
        t.piles[i].check = false;
        app.corrected(t.id, i, n);
    }
    changed
}

fn kept_items(ui: &mut Ui, app: &mut App) -> bool {
    let some = !app.stash.items.is_empty();
    section(
        ui,
        "Отдельные вещи",
        some.then(|| {
            let ex = app.stash.items_total(&app.rates);
            money(ex, &app.rates, total_unit(ex, app))
        }),
    );
    ui.label(small(format!(
        "Навести на предмет и нажать {}",
        app.cfg.add.label()
    )));
    let mut changed = false;
    let mut remove = None;
    let art = Art(&app.icons, app.db.as_deref());
    for (i, k) in app.stash.items.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            changed |= ui
                .add_sized(
                    vec2(56.0, 22.0),
                    number(&mut k.count).speed(0.1).range(1..=99_999),
                )
                .changed();
            ui.with_layout(rtl(), |ui| {
                if ui
                    .add(egui::Button::new("×").frame(false))
                    .on_hover_text("Убрать")
                    .clicked()
                {
                    remove = Some(i);
                }
                match &mut k.price {
                    Price::Rate(id) => {
                        let t = app.rates.exalted(id).map_or("нет цены".into(), |r| {
                            money(r * f64::from(k.count), &app.rates, app.cfg.unit)
                        });
                        ui.label(small(t));
                    }
                    Price::Fixed {
                        amount,
                        currency: c,
                    } => {
                        ui.label(small(currency(c, app.db.as_deref())));
                        icon(ui, art, c, 18.0);
                        let w = number(amount).speed(0.1).range(0.0..=1e7).max_decimals(2);
                        changed |= ui.add_sized(vec2(60.0, 22.0), w).changed();
                    }
                }
                ui.with_layout(ltr(), |ui| {
                    if let Price::Rate(id) = &k.price {
                        icon(ui, art, id, 20.0);
                    }
                    let r = ui.add(Label::new(RichText::new(&k.title).size(13.0)).truncate());
                    r.on_hover_text(format!("Добавлено: {}", ago(k.added)));
                });
            });
        });
    }
    if let Some(i) = remove {
        app.stash.items.remove(i);
        changed = true;
    }
    changed
}

fn lots(ui: &mut Ui, app: &mut App) {
    section(ui, "Мои лоты на сайте", None);
    ui.label(small("Сумма твоих же цен, в общий итог не входит."));
    ui.horizontal(|ui| {
        let w = egui::TextEdit::singleline(&mut app.cfg.account)
            .hint_text(RichText::new("Имя#1234").color(DIM))
            .desired_width(220.0);
        if ui.add(w).lost_focus() {
            app.actions.push(Action::Apply);
        }
        let ready = app.cfg.account.contains('#')
            && !matches!(app.lots, Look::Busy)
            && waiting(&app.lots).is_none();
        if ui
            .add_enabled(ready, egui::Button::new("Посчитать"))
            .clicked()
        {
            app.load_lots();
        }
    });
    if progress(ui, &app.lots) {
        let Look::Done(f) = &app.lots else { return };
        let sum: f64 = f
            .listings
            .iter()
            .filter_map(|l| Some(app.rates.exalted(&l.currency)? * l.amount))
            .sum();
        ui.label(strong(money(sum, &app.rates, total_unit(sum, app)), 16.0).color(GOLD));
        let mut t = format!("Вещей с ценой: {}", f.listings.len());
        if f.total as usize > f.listings.len() {
            t += &format!(" (сайт показал не все {})", f.total);
        }
        ui.label(small(t));
    }
}

// ---------------------------------------------------------------- maps

/// A modifier with a tick meaning "dangerous"; the whole line can be clicked.
fn danger_row(ui: &mut Ui, app: &mut App, d: Danger, text: &str) {
    let mut on = maps::is_marked(&app.cfg.dangers, &d);
    let text = RichText::new(text)
        .size(13.0)
        .color(if on { BAD } else { TEXT });
    if ui.checkbox(&mut on, text).changed() {
        maps::toggle(&mut app.cfg.dangers, d);
        app.actions.push(Action::Apply);
    }
}

/// The answer to "can I run this one?".
fn waystone(ui: &mut Ui, app: &mut App, it: &Item) {
    let of: Vec<Danger> = it.mods.iter().map(Danger::of).collect();
    let bad = of
        .iter()
        .filter(|d| maps::is_marked(&app.cfg.dangers, d))
        .count();
    let (title, color) = if it.unidentified {
        ("Не опознан: свойства неизвестны".into(), GOLD)
    } else if bad > 0 {
        (format!("Опасных свойств: {bad}"), BAD)
    } else if app.cfg.dangers.is_empty() {
        ("Отметь, что для тебя опасно".into(), GOLD)
    } else {
        ("Опасных свойств нет".into(), GOOD)
    };
    ui.add_space(4.0);
    ui.label(strong(title, 18.0).color(color));
    if app.cfg.read_log {
        for (f, _) in &app.diary.verdict().suspects {
            let here = of.iter().any(|d| d.id == f.danger.id);
            if here && !maps::is_marked(&app.cfg.dangers, &f.danger) {
                let t = format!("Под подозрением: {}", f.danger.text);
                ui.label(RichText::new(t).size(13.0).color(GOLD));
            }
        }
    }
    for (m, d) in it.mods.iter().zip(of) {
        let text = crate::text::without_ranges(&m.text).replace('\n', " ");
        danger_row(ui, app, d, &text);
    }
    if !it.waystone_facts.is_empty() {
        let facts = it.waystone_facts.iter();
        let facts: Vec<String> = facts.map(|(n, v)| format!("{n}: {v}")).collect();
        ui.label(small(facts.join("  ·  ")));
    }
    if app.cfg.read_log {
        ui.label(small(
            "Если ты сейчас в убежище, следующая карта запишется с этим камнем.",
        ));
    }
    ui.add_space(4.0);
}

/// Deaths next to modifiers. It says "suspicion", never "guilty": a dozen
/// maps prove nothing, and the player should see the numbers behind it.
fn killers(ui: &mut Ui, app: &mut App) {
    section(ui, "Что меня убивает", None);
    if !app.cfg.read_log {
        ui.label("Программа сопоставит смерти на картах со свойствами камней.");
        ui.label(small(LOG_USE));
        if ui.button("Включить").clicked() {
            app.cfg.read_log = true;
            app.actions.push(Action::Apply);
        }
        return;
    }
    app.refresh_session();
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(10));
    if app.diary.runs.is_empty() {
        ui.label(small(format!(
            "Нажми {} на камне в убежище перед тем, как открыть им карту. Программа запомнит \
             его свойства и твои смерти на этой карте.",
            app.cfg.price.label()
        )));
        return;
    }
    let v = app.diary.verdict();
    ui.label(format!(
        "Карт с известным камнем: {}, со смертью: {}",
        v.maps, v.died
    ));
    for (f, chance) in &v.suspects {
        ui.label(strong("Под подозрением", 14.0).color(GOLD));
        danger_row(ui, app, f.danger.clone(), &f.danger.text);
        let luck = (1.0 / chance).round();
        let luck = if luck < 100.0 {
            format!("в 1 случае из {luck}")
        } else {
            "реже чем в 1 случае из 100".into()
        };
        ui.label(small(format!(
            "С ним умер на {} из {} карт, без него на {} из {}. Случайно так совпало бы {luck}.",
            f.died, f.maps, f.other_died, f.other_maps
        )));
    }
    if v.suspects.is_empty() {
        ui.label(small(if v.maps < 50 {
            "Рано судить: явного виновника видно карт за 50, неявного к 100."
        } else {
            "Явного виновника нет: разница пока похожа на случайность."
        }));
    }
    let facts: Vec<_> = v.facts.iter().filter(|f| f.maps >= 3).take(4).collect();
    if !facts.is_empty() {
        ui.add_space(2.0);
        ui.label(small(
            "Чаще других были на картах, где ты умер (не доказательство):",
        ));
        for f in facts {
            // Never cut short: "from fire" stands at the very end.
            let t = format!("{} из {}  ·  {}", f.died, f.maps, f.danger.text);
            ui.label(RichText::new(t).size(13.0));
        }
    }
    egui::CollapsingHeader::new(RichText::new("Записанные карты").size(13.0))
        .id_salt("recorded")
        .show(ui, |ui| recorded(ui, app));
}

/// The log does not name the waystone, so the player can set it right.
fn recorded(ui: &mut Ui, app: &mut App) {
    const SHOW: usize = 20;
    let name = |s: Option<&Stone>| match s {
        None => "камень неизвестен".into(),
        Some(s) => match &s.mods {
            None => format!("{} · не опознан", s.title),
            Some(m) => format!("{} · свойств: {}", s.title, m.len()),
        },
    };
    let mut set = None;
    for i in (0..app.diary.runs.len()).rev().take(SHOW) {
        let r = &app.diary.runs[i];
        row(ui, 20.0, rtl(), |ui| {
            let deaths = match r.deaths {
                0 if r.now => small("идёт").color(GOLD),
                0 => small("без смертей"),
                n => small(format!("смертей: {n}")).color(BAD),
            };
            cell(ui, 84.0, deaths);
            cell(ui, 44.0, small(format!("ур. {}", r.level)));
            ui.with_layout(ltr(), |ui| {
                ui.add_sized(vec2(36.0, 18.0), Label::new(small(clock(r.from))));
                ui.add(Label::new(RichText::new(&r.name).size(13.0)).truncate());
            });
        });
        egui::ComboBox::from_id_salt(("stone", r.from))
            .width(ui.available_width() - 8.0)
            .selected_text(small(name(r.stone.as_ref())))
            .show_ui(ui, |ui| {
                let all = app.diary.choices(i).into_iter().map(Some);
                for s in all.chain([None]) {
                    let t = match &s {
                        Some(s) => format!("{}  {}", clock(s.time), name(Some(s))),
                        None => name(None),
                    };
                    if ui.selectable_label(r.stone == s, t).clicked() {
                        set = Some((i, s));
                    }
                }
            });
    }
    if let Some((i, s)) = set {
        app.diary.assign(i, s);
        app.save_diary();
    }
    if ui.button("Стереть и начать заново").clicked() {
        app.diary.clear();
        app.save_diary();
    }
}

/// Search strings are worth keeping: the list changes far less often than
/// the window is drawn.
fn searches(ui: &Ui, list: &[Danger], lang: Lang) -> Option<(String, String)> {
    type Kept = (Lang, Vec<Danger>, Option<(String, String)>);
    let id = ui.id().with("searches");
    if let Some((k, l, s)) = ui.data(|d| d.get_temp::<Kept>(id))
        && k == lang
        && l == list
    {
        return s;
    }
    let s = maps::search(list, true, lang).zip(maps::search(list, false, lang));
    ui.data_mut(|d| d.insert_temp::<Kept>(id, (lang, list.to_vec(), s.clone())));
    s
}

fn mark_color(m: Mark) -> Color32 {
    match m {
        Mark::Keep => GOOD,
        Mark::Sell => GOLD,
        Mark::Junk => BAD,
    }
}

fn mark_fill(m: Mark) -> Color32 {
    match m {
        Mark::Keep => Color32::from_rgb(36, 56, 30),
        Mark::Sell => Color32::from_rgb(76, 60, 30),
        Mark::Junk => Color32::from_rgb(72, 34, 28),
    }
}

/// Three compact toggle buttons for Keep / Sell / Junk. Returns the clicked mark.
fn mark_buttons(ui: &mut Ui, current: Option<Mark>) -> Option<Mark> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.spacing_mut().button_padding = vec2(6.0, 2.0);
    for m in Mark::ALL {
        let on = current == Some(m);
        let text = if on {
            strong(m.title(), 12.0).color(mark_color(m))
        } else {
            RichText::new(m.title()).size(12.0).color(DIM)
        };
        let mut b = egui::Button::new(text);
        if on {
            b = b
                .fill(mark_fill(m))
                .stroke(Stroke::new(1.0_f32, mark_color(m)));
        }
        if ui.add(b).clicked() {
            picked = Some(m);
        }
    }
    picked
}

/// Verdict and quick marks shown right on the Price tab for a Precursor Tablet.
fn tablet_card(ui: &mut Ui, app: &mut App, it: &Item) {
    let v = tablets::verdict(&app.cfg.tablets, it, app.cfg.lang);
    let (title, color, note) = match v {
        Verdict::Mark(m, n) => (m.title(), mark_color(m), n),
        Verdict::Mixed(n) => ("Смешанные метки", GOLD, n),
        Verdict::None => (
            "Метка плитки не задана",
            DIM,
            "Отметь вид плитки или её свойства ниже".into(),
        ),
    };
    ui.add_space(4.0);
    ui.label(strong(title, 18.0).color(color));
    ui.label(small(note));
    ui.add_space(4.0);

    let (kid, ktext) = tablets::kind_of(it, app.cfg.lang);
    let kmark = app.cfg.tablets.kind_mark(&kid);
    let mut clicked_kind = None;
    row(ui, 24.0, rtl(), |ui| {
        ui.horizontal(|ui| {
            clicked_kind = mark_buttons(ui, kmark);
        });
        ui.with_layout(ltr(), |ui| {
            let color = kmark.map_or(TEXT, mark_color);
            ui.add(Label::new(strong(&ktext, 13.0).color(color)).truncate());
        });
    });
    if let Some(m) = clicked_kind {
        app.cfg.tablets.toggle_kind(kid, ktext, m);
        app.actions.push(Action::Apply);
    }

    let mods: Vec<_> = it
        .mods
        .iter()
        .filter(|m| tablets::markable_mod(m))
        .collect();
    if !mods.is_empty() {
        ui.add_space(2.0);
        for m in mods {
            let (mid, masked) = tablets::mod_key(m);
            let cur = app.cfg.tablets.mod_mark(&mid, &masked);
            let display = crate::text::without_ranges(&m.text).replace('\n', " ");
            let color = cur.map_or(TEXT, mark_color);
            ui.label(RichText::new(display).size(13.0).color(color));
            let mut clicked = None;
            ui.horizontal(|ui| {
                clicked = mark_buttons(ui, cur);
            });
            if let Some(mark) = clicked {
                app.cfg.tablets.toggle_mod(mid, masked, mark);
                app.actions.push(Action::Apply);
            }
            ui.add_space(2.0);
        }
    }
    ui.add_space(4.0);
}

fn maps_tab(ui: &mut Ui, app: &mut App) {
    let sub_id = ui.id().with("maps_sub");
    let mut show_tablets = ui.data(|d| d.get_temp::<bool>(sub_id)).unwrap_or(false);
    let tablet_marks = app.cfg.tablets.kinds.len() + app.cfg.tablets.mods.len();
    let tablet_label = if tablet_marks > 0 {
        format!("Плитки ({tablet_marks})")
    } else {
        "Плитки".into()
    };
    ui.horizontal(|ui| {
        for (is_tablets, name) in [(false, "Путевые камни".to_owned()), (true, tablet_label)]
        {
            let on = show_tablets == is_tablets;
            let text = if on {
                strong(name, 13.0).color(GOLD)
            } else {
                RichText::new(name).size(13.0).color(DIM)
            };
            let mut b = egui::Button::new(text);
            if on {
                b = b.fill(Color32::from_rgb(76, 60, 30));
            }
            if ui.add(b).clicked() {
                show_tablets = is_tablets;
                ui.data_mut(|d| d.insert_temp(sub_id, show_tablets));
            }
        }
    });
    ui.add_space(4.0);
    if show_tablets {
        tablets_tab(ui, app);
    } else {
        dangers(ui, app);
    }
}

fn tablets_tab(ui: &mut Ui, app: &mut App) {
    let key = app.cfg.inspect.label();
    ui.label("Отметь, какие плитки оставлять себе, какие сливать на продажу, а какие не нужны.");
    ui.label(small(format!(
        "{key} на плитке покажет метку без запроса на сайт. Ставить и менять метки можно и там."
    )));
    let copy_id = ui.id().with("tablet_copied");
    let copied: Option<Mark> = ui.data(|d| d.get_temp(copy_id));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(small("Поиск в стеше:"));
        for m in Mark::ALL {
            let query = tablets::stash_search(&app.cfg.tablets, m, app.cfg.lang);
            let label = if copied == Some(m) && query.is_some() {
                format!("{} ✓", m.title())
            } else {
                m.title().to_owned()
            };
            let b = ui.add_enabled(
                query.is_some(),
                egui::Button::new(RichText::new(label).size(12.0).color(if query.is_some() {
                    mark_color(m)
                } else {
                    DIM
                })),
            );
            if let Some(q) = &query
                && b.on_hover_text(format!("Скопировать в буфер: {q}"))
                    .clicked()
            {
                ui.ctx().copy_text(q.clone());
                ui.data_mut(|d| d.insert_temp(copy_id, m));
            }
        }
    });
    ui.add_space(4.0);
    scroll()
        .id_salt("tablets")
        .max_height(ui.available_height())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, "Виды плиток", None);
            let known = tablets::known_kinds(app.cfg.lang);
            let mut all_kinds = known.clone();
            for k in &app.cfg.tablets.kinds {
                if !all_kinds.iter().any(|(id, _)| *id == k.id) {
                    all_kinds.push((k.id.clone(), k.text.clone()));
                }
            }
            for (id, label) in all_kinds {
                let cur = app.cfg.tablets.kind_mark(&id);
                let mut clicked = None;
                row(ui, 24.0, rtl(), |ui| {
                    ui.horizontal(|ui| {
                        clicked = mark_buttons(ui, cur);
                    });
                    ui.with_layout(ltr(), |ui| {
                        let color = cur.map_or(TEXT, mark_color);
                        ui.add(
                            Label::new(RichText::new(&label).size(13.0).color(color)).truncate(),
                        );
                    });
                });
                if let Some(m) = clicked {
                    app.cfg.tablets.toggle_kind(id, label, m);
                    app.actions.push(Action::Apply);
                }
            }

            ui.add_space(8.0);
            section(ui, "Свойства плиток", None);
            if app.cfg.tablets.mods.is_empty() {
                ui.label(small(format!(
                    "Нажми {key} на любой плитке в игре, чтобы отметить нужные или лишние свойства."
                )));
            } else {
                let mut mods = app.cfg.tablets.mods.clone();
                mods.sort_by_key(|m| match m.mark {
                    Mark::Keep => 0,
                    Mark::Sell => 1,
                    Mark::Junk => 2,
                });
                for m in mods {
                    let color = mark_color(m.mark);
                    ui.label(RichText::new(&m.text).size(13.0).color(color));
                    let mut clicked = None;
                    let mut min_val = m.min.unwrap_or(0.0);
                    let mut min_changed = false;
                    ui.horizontal(|ui| {
                        clicked = mark_buttons(ui, Some(m.mark));
                        ui.add_space(6.0);
                        let w = number(&mut min_val)
                            .speed(0.5)
                            .range(0.0..=1000.0)
                            .max_decimals(1)
                            .prefix("от ");
                        if ui
                            .add_sized(vec2(62.0, 20.0), w)
                            .on_hover_text("Минимальное значение свойства (0 — любое)")
                            .changed()
                        {
                            min_changed = true;
                        }
                    });
                    if let Some(mark) = clicked {
                        app.cfg
                            .tablets
                            .toggle_mod(m.id.clone(), m.text.clone(), mark);
                        app.actions.push(Action::Apply);
                    } else if min_changed {
                        app.cfg.tablets.set_mod_min(
                            &m.id,
                            &m.text,
                            (min_val > 0.0).then_some(min_val),
                        );
                        app.actions.push(Action::Apply);
                    }
                    ui.add_space(2.0);
                }
            }

            if !app.cfg.tablets.is_empty() {
                ui.add_space(6.0);
                if ui.button("Снять все отметки").clicked() {
                    app.cfg.tablets.clear();
                    app.actions.push(Action::Apply);
                }
            }
        });
}

fn dangers(ui: &mut Ui, app: &mut App) {
    let key = app.cfg.price.label();
    ui.label("Отметь свойства, с которыми твоему билду не справиться.");
    ui.label(small(format!(
        "{key} на путевом камне покажет их красным. Отмечать можно и там."
    )));
    ui.add_space(4.0);
    let found = searches(ui, &app.cfg.dangers, app.cfg.lang);
    // Remembers what was copied, so an edited list asks for a new copy.
    let id = ui.id().with("copied");
    ui.horizontal(|ui| {
        for (name, dangerous) in [
            ("Скопировать: опасные", true),
            ("Скопировать: безопасные", false),
        ] {
            let b = ui.add_enabled(found.is_some(), egui::Button::new(name));
            if let (true, Some((bad, good))) = (b.clicked(), &found) {
                ui.ctx()
                    .copy_text(if dangerous { bad } else { good }.clone());
                ui.data_mut(|d| d.insert_temp(id, bad.clone()));
            }
        }
    });
    if let Some((bad, good)) = &found {
        let long = bad.chars().count().max(good.chars().count());
        // One line whatever happens: the buttons must not jump.
        let line = if long > maps::MAX_SEARCH {
            RichText::new(format!("Вышло {long} знаков, игра может обрезать строку"))
                .size(12.0)
                .color(BAD)
        } else if ui.data(|d| d.get_temp::<String>(id)).as_ref() == Some(bad) {
            RichText::new("Скопировано. Вставь в поиск тайника: Ctrl+V")
                .size(12.0)
                .color(GOOD)
        } else {
            small(bad)
        };
        ui.add(Label::new(line).truncate());
    } else {
        ui.label(small("Строка подсветит камни в тайнике по твоему списку."));
    }
    ui.add_space(4.0);
    scroll()
        .id_salt("dangers")
        .max_height(ui.available_height())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            killers(ui, app);
            ui.add_space(8.0);
            let known: Vec<Danger> = maps::known(app.cfg.lang).collect();
            let mut rest = known.iter();
            for (title, mods) in maps::GROUPS {
                section(ui, title, None);
                for d in rest.by_ref().take(mods.len()) {
                    danger_row(ui, app, d.clone(), &d.text);
                }
                ui.add_space(4.0);
            }
            let own = app.cfg.dangers.iter();
            let own: Vec<Danger> = own
                .filter(|d| !maps::is_marked(&known, d))
                .cloned()
                .collect();
            if !own.is_empty() {
                section(ui, "Отмечено на камнях", None);
                for d in own {
                    let text = d.text.clone();
                    danger_row(ui, app, d, &text);
                }
            }
            if !app.cfg.dangers.is_empty() && ui.button("Снять все отметки").clicked()
            {
                app.cfg.dangers.clear();
                app.actions.push(Action::Apply);
            }
        });
}

// ---------------------------------------------------------------- guide

const GUIDES: &str = "https://mobalytics.gg/poe-2/builds";
const GET_FILE: &str = "Скачай свежий файл гайда. На Mobalytics это кнопка Download Build File \
внизу страницы. Программа сама найдёт его в Загрузках, другие файлы там она не смотрит.";

/// `25.12` for local seconds since 1970 (Howard Hinnant's algorithm).
fn day(local: u64) -> String {
    let z = local / 86_400 + 719_468;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:02}.{month:02}", doy - (153 * mp + 2) / 5 + 1)
}

fn file_line(f: &File) -> String {
    let t = local(f.time);
    let place = match f.place {
        Place::Game => "",
        Place::Downloads => ", в Загрузках",
    };
    format!("{}  ({} {}{place})", f.title(), day(t), clock(t))
}

/// A list of guide files; returns the chosen one.
fn choose_file(ui: &mut Ui, app: &App, id: &str, shown: &str, of: &[usize]) -> Option<usize> {
    let mut got = None;
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width() - 8.0)
        .selected_text(RichText::new(shown).size(13.0))
        .truncate()
        .show_ui(ui, |ui| {
            for &i in of {
                let line = file_line(&app.guide.files[i]);
                if ui.selectable_label(line == shown, line).clicked() {
                    got = Some(i);
                }
            }
        });
    got
}

fn guide(ui: &mut Ui, app: &mut App) {
    let state = app.refresh_guide();
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(2));
    let all: Vec<usize> = (0..app.guide.files.len()).collect();
    let Some(mine) = app.guide.mine.clone() else {
        ui.label("Покажет, что автор поменял в гайде: какой камень вынуть и какой поставить.");
        if all.is_empty() {
            ui.label(small(GET_FILE));
            ui.add_space(4.0);
            ui.horizontal(|ui| new_guide(ui, app));
        } else {
            ui.horizontal(|ui| new_guide(ui, app));
            ui.label("Выбери файл, по которому собран твой персонаж:");
            if let Some(i) = choose_file(ui, app, "mine", "Выбрать…", &all) {
                app.guide.take(i);
                app.guide_chosen();
            }
        }
        return;
    };
    ui.horizontal(|ui| {
        ui.label(small("Персонаж собран по файлу"));
        ui.with_layout(rtl(), |ui| new_guide(ui, app));
    });
    let shown = format!("{}  ({})", mine.title, day(local(mine.time)));
    if let Some(i) = choose_file(ui, app, "mine", &shown, &all) {
        app.guide.take(i);
        app.guide_chosen();
        return;
    }
    let worn = app.wardrobe.worn.len();
    ui.horizontal(|ui| {
        if worn == 0 {
            let key = app.cfg.price.label();
            ui.label(small(format!(
                "Покажи, что на тебе: {key} на надетой вещи и кнопка «Это на мне»."
            )));
        } else {
            ui.label(small(format!("Знаю надетых вещей: {worn}")));
            let b = egui::Button::new(small("Забыть")).frame(false);
            if ui
                .add(b)
                .on_hover_text("Например, если играешь другим персонажем.")
                .clicked()
            {
                app.undress();
            }
        }
    });
    if let Some(i) = app.guide.elsewhere() {
        let title = app.guide.files[i].title();
        ui.horizontal(|ui| {
            if ui.button("Перейти").clicked() {
                app.guide.take(i);
                app.guide_chosen();
            }
            let t = format!("В игре включён другой гайд: {title}");
            ui.add(Label::new(RichText::new(t).size(13.0).color(GOLD)).truncate());
        });
    }
    let others = app.guide.others();
    let compared = match state {
        State::Newer(i) => Some(i),
        _ => None,
    };
    if !others.is_empty() {
        ui.label(small("Сравнить с файлом"));
        let shown = compared.map_or("Выбрать…".into(), |i| {
            file_line(&app.guide.files[i])
        });
        if let Some(i) = choose_file(ui, app, "new", &shown, &others) {
            app.guide.picked = Some(app.guide.files[i].path.clone());
            app.guide_chosen();
            return;
        }
    }
    ui.add_space(2.0);
    let Some(i) = compared else {
        scroll()
            .id_salt("guide-idle")
            .max_height(ui.available_height())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                no_news(ui, app, state, mine.time);
                ui.add_space(8.0);
                guide_trade(ui, app);
            });
        return;
    };
    let update = app.guide.is_update(i);
    if !update {
        ui.label(
            RichText::new(if app.guide.is_variant(i) {
                "Это не обновление, а другой вариант этого гайда."
            } else {
                "Это не обновление, а другой гайд."
            })
            .color(GOLD),
        );
        ui.label(small(
            "Ниже то, что пришлось бы поменять, чтобы перейти на него.",
        ));
    }
    let mut taken = false;
    ui.horizontal(|ui| {
        let b = ui.button(if update {
            "Я всё поменял"
        } else {
            "Я перешёл на него"
        });
        let b = b.on_hover_text("Дальше сравнивать буду уже с этим файлом.");
        taken = b.clicked();
        guide_page(ui, app);
        // Goes away once pressed, so nothing may stand to the right of it.
        if app.guide.files[i].place == Place::Downloads && !app.guide.installed(i) {
            let b = ui.button("Поставить в игру");
            let b = b.on_hover_text("Скопирует файл в папку планировщика. Старый останется.");
            if b.clicked() {
                app.note = Some(match app.guide.install(i) {
                    Ok(()) => "Готово. В игре открой дерево умений, кнопка планировщика вверху \
                               слева, и выбери новый файл."
                        .into(),
                    Err(e) => format!("Файл не скопировался: {e}"),
                });
            }
        }
    });
    if app.guide.picked.is_some() && ui.button("Убрать сравнение").clicked() {
        app.guide.picked = None;
        app.guide_chosen();
        return;
    }
    if taken {
        app.guide.finish(i);
        app.guide_chosen();
        app.note = None;
        return;
    }
    let Some(c) = app.changes.take() else {
        match app.names_error.clone() {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Загружаю названия…");
                });
            }
            Some(e) => {
                let t = format!("Названия не загрузились: {e}");
                ui.label(RichText::new(t).color(BAD));
                if ui.button("Повторить").clicked() {
                    app.retry_names();
                }
            }
        }
        return;
    };
    let count = c.steps().count();
    let done = c
        .steps()
        .filter(|s| app.guide.done.contains(&s.key))
        .count();
    ui.label(if count == 0 {
        strong("Менять ничего не нужно", 16.0).color(GOOD)
    } else if done == count {
        strong("Всё сделано", 16.0).color(GOOD)
    } else {
        let what = if update {
            "Изменений"
        } else {
            "Отличий"
        };
        strong(format!("{what}: {count}, сделано: {done}"), 16.0)
    });
    scroll()
        .id_salt("guide")
        .max_height(ui.available_height())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (title, blocks) in [
                ("Умения", &c.skills),
                ("Вещи", &c.gear),
                ("Пассивные умения", &c.tree),
            ] {
                if !blocks.is_empty() {
                    ui.label(strong(title, 16.0));
                    for b in blocks {
                        guide_block(ui, app, b);
                    }
                    ui.add_space(4.0);
                }
            }
            if !c.tree.is_empty() {
                ui.label(small(
                    "Какие именно, игра подсветит на дереве, когда выберешь там новый файл.",
                ));
            }
            if !c.numbers.is_empty() {
                let t = format!("Только числа поменялись: {}.", c.numbers.join(", "));
                ui.label(small(t));
            }
            ui.add_space(8.0);
            guide_trade(ui, app);
        });
    app.changes = Some(c);
}

fn guide_trade(ui: &mut Ui, app: &mut App) {
    section(ui, "Найти вещи гайда на трейде", None);
    if app.db.is_none() {
        ui.label(small("Загружаю базу свойств…"));
        return;
    }
    if app.guide_offers().is_none() {
        match app.names_error.clone() {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(small("Загружаю названия для поиска…"));
                });
            }
            Some(e) => {
                ui.label(
                    RichText::new(format!("Названия не загрузились: {e}"))
                        .size(12.0)
                        .color(BAD),
                );
                if ui.button("Повторить").clicked() {
                    app.retry_names();
                }
            }
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.label(small("Бюджет до"));
        let w = number(&mut app.guide_max_price)
            .speed(0.5)
            .range(0.0..=10_000.0)
            .max_decimals(1);
        ui.add_sized(vec2(58.0, 22.0), w)
            .on_hover_text("0 — без ограничения по цене");
        for (id, name) in [("divine", "бож."), ("chaos", "хаос."), ("exalted", "возв.")]
        {
            if ui
                .selectable_label(app.guide_price_cur == id, RichText::new(name).size(12.0))
                .clicked()
            {
                app.guide_price_cur = id;
            }
        }
    });
    ui.add_space(2.0);
    let lang = app.cfg.lang;
    let league = app.cfg.league.clone();
    let mut open_url = None;
    if let Some(offers) = app.guide_offers() {
        if offers.is_empty() {
            ui.label(small("В этом файле гайда не указаны свойства вещей."));
            return;
        }
        for o in offers {
            row(ui, 24.0, rtl(), |ui| {
                let b = egui::Button::new(RichText::new("Найти").size(12.0));
                if ui
                    .add_enabled(!league.is_empty(), b)
                    .on_hover_text(&o.subtitle)
                    .clicked()
                {
                    open_url = Some(trade::query_url(lang, &league, &o.body));
                }
                ui.with_layout(ltr(), |ui| {
                    let slot = crate::guide::slot_name(&o.slot);
                    let line = format!("{slot}: {}", o.title);
                    ui.add(Label::new(RichText::new(line).size(13.0)).truncate())
                        .on_hover_text(&o.subtitle);
                });
            });
        }
    }
    if let Some(url) = open_url {
        app.actions.push(Action::Open(url));
    }
}

fn guide_block(ui: &mut Ui, app: &mut App, b: &Block) {
    if !b.title.is_empty() {
        ui.horizontal(|ui| {
            ui.label(strong(&b.title, 14.0).color(GOLD));
            if b.hint != b.title {
                ui.add(Label::new(small(&b.hint)).truncate());
            }
        });
    }
    for s in &b.steps {
        let mut on = app.guide.done.contains(&s.key);
        let color = if on { DIM } else { TEXT };
        let r = ui.checkbox(&mut on, RichText::new(&s.text).size(13.0).color(color));
        if r.changed() {
            if on {
                app.guide.done.insert(s.key.clone());
            } else {
                app.guide.done.remove(&s.key);
            }
            app.guide.save();
        }
        if !s.hint.is_empty() {
            r.on_hover_text(&s.hint);
        }
    }
    ui.add_space(3.0);
}

/// Where another guide comes from: a file, or the site to look for one.
fn new_guide(ui: &mut Ui, app: &mut App) {
    let b = ui.button(RichText::new("Загрузить гайд").size(13.0));
    let b = b.on_hover_text("Файл .build из любой папки. В Загрузках программа найдёт его сама.");
    if b.clicked() {
        app.actions.push(Action::PickGuide);
    }
    let b = ui.button(RichText::new("Найти на Mobalytics").size(13.0));
    if b.on_hover_text(GUIDES).clicked() {
        app.actions.push(Action::Open(GUIDES.into()));
    }
}

fn guide_page(ui: &mut Ui, app: &mut App) {
    let page = app.guide.own().and_then(|g| g.page()).map(str::to_owned);
    if let Some(p) = page
        && ui.button("Страница гайда").on_hover_text(&p).clicked()
    {
        app.actions.push(Action::Open(p));
    }
}

fn no_news(ui: &mut Ui, app: &mut App, state: State, time: u64) {
    const OLD: u64 = 7 * 86_400;
    let age = now().saturating_sub(time);
    if state == State::Unchanged {
        ui.label(strong("Скачанный файл такой же", 16.0).color(GOOD));
        ui.label("Автор ничего не менял.");
    } else if age > OLD {
        ui.label(strong(format!("Твоему файлу {}", ago(time)), 16.0).color(GOLD));
        ui.label("За это время автор мог обновить гайд.");
        ui.label(small(GET_FILE));
    } else {
        ui.label(strong("Файла новее пока нет", 16.0));
        ui.label(small(GET_FILE));
    }
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        guide_page(ui, app);
        if app.guide.can_reopen() && ui.button("Вернуть сравнение").clicked() {
            app.guide.reopen();
            app.guide_chosen();
        }
    });
}

// ---------------------------------------------------------------- session

const LOG_USE: &str = "Программа берёт из журнала игры (logs\\Client.txt) карты, время, уровни и \
смерти. Чат для этого не нужен и пропускается. Журнал читается, только когда открыта вкладка «Сессия» или «Карты», \
проверяется путевой камень или считается стеш, и никуда не отправляется.";

/// `5:45`, or `1 ч 12 мин` when seconds no longer matter.
fn span(s: u64) -> String {
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{} ч {} мин", s / 3600, s % 3600 / 60)
    }
}

/// `58 мин`, `4 ч`, `1 ч 12 мин`.
fn roughly(s: u64) -> String {
    match (s / 3600, s % 3600 / 60) {
        (0, m) => format!("{m} мин"),
        (h, 0) => format!("{h} ч"),
        (h, m) => format!("{h} ч {m} мин"),
    }
}

fn clock(local: u64) -> String {
    format!("{}:{:02}", local / 3600 % 24, local / 60 % 60)
}

fn signed(ex: f64, rates: &Rates, unit: Unit) -> String {
    let sign = if ex > 0.0 { "+" } else { "" };
    sign.to_owned() + &money(ex, rates, unit)
}

fn session(ui: &mut Ui, app: &mut App) {
    if !app.cfg.read_log {
        ui.label("Карты, время, уровни и доход за сегодняшнюю игру.");
        ui.label(small(LOG_USE));
        if ui.button("Включить").clicked() {
            app.cfg.read_log = true;
            app.actions.push(Action::Apply);
        }
        return;
    }
    app.refresh_session();
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(10));
    let stats = app.session.stats();
    scroll()
        .id_salt("session")
        .max_height(ui.available_height())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            income(ui, app);
            expenses_box(ui, app);
            ui.add_space(4.0);
            match &stats {
                Some(s) => session_stats(ui, s),
                None if app.cfg.game_dir.is_empty() => {
                    ui.label("Переключись в игру, чтобы программа нашла её папку.");
                }
                None => {
                    ui.label("В журнале игры пока пусто.");
                }
            }
            if let Some(e) = &app.session.error {
                let t = format!("Журнал игры не читается: {e}");
                ui.label(RichText::new(t).size(12.0).color(BAD));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Начать заново").clicked() {
                    app.start_over();
                }
                if let Some(s) = &stats {
                    ui.label(small(format!("Сессия с {}", clock(s.start))));
                }
            });
            past_sessions(ui, app);
        });
}

fn past_sessions(ui: &mut Ui, app: &App) {
    const SHOW: usize = 7;
    let now = app.session.start();
    let past = app.history.sessions.iter().rev();
    let past: Vec<&Past> = past.filter(|p| p.start != now).collect();
    if past.is_empty() {
        return;
    }
    ui.add_space(6.0);
    section(ui, "Прошлые сессии", None);
    let id = ui.id().with("all sessions");
    let mut all = ui.data(|d| d.get_temp(id).unwrap_or(false));
    let shown = if all { past.len() } else { SHOW };
    for p in past.iter().take(shown) {
        past_session(ui, app, p);
    }
    if past.len() > SHOW {
        let t = if all {
            "Свернуть".to_owned()
        } else {
            format!("Показать все: {}", past.len())
        };
        if ui.button(RichText::new(t).size(13.0)).clicked() {
            all = !all;
            ui.data_mut(|d| d.insert_temp(id, all));
        }
    }
}

fn past_session(ui: &mut Ui, app: &App, p: &Past) {
    // With the rates of that day.
    let sum = p.earned.as_ref().map(|e| {
        let (ex, r) = (e.exalted, e.rates());
        (ex, signed(ex, &r, app.cfg.unit.for_total(ex, &r)))
    });
    let mut more = vec![];
    if p.maps > 0 {
        more.push(format!("В картах {}", roughly(p.in_maps)));
    }
    if p.deaths > 0 {
        more.push(format!("Смертей: {}", p.deaths));
    }
    match &p.earned {
        Some(e) => {
            let r = e.rates();
            more.extend(Some(also(
                e.exalted,
                &r,
                app.cfg.unit.for_total(e.exalted, &r),
            )));
        }
        None => more.push("Валюту в эту сессию не считали".into()),
    }
    more.retain(|t| !t.is_empty());
    let r = ui.scope(|ui| {
        row(ui, 20.0, rtl(), |ui| {
            let t = match &sum {
                Some((ex, t)) if *ex < 0.0 => RichText::new(t).color(BAD),
                Some((_, t)) => RichText::new(t).color(GOLD),
                None => RichText::new("—").color(DIM),
            };
            cell(ui, 104.0, t.size(13.0));
            let n = p.maps.to_string();
            let maps = format!("{n} {}", plural(&n, ["карта", "карты", "карт"]));
            cell(ui, 64.0, small(maps));
            cell(ui, 92.0, RichText::new(roughly(p.played)).size(13.0));
            ui.with_layout(ltr(), |ui| {
                let t = format!("{} в {}", day_of(p.start), clock(p.start));
                ui.add(Label::new(small(t)).truncate());
            });
        });
    });
    if !more.is_empty() {
        r.response.on_hover_text(more.join("\n"));
    }
}

fn income(ui: &mut Ui, app: &App) {
    let key = app.cfg.snapshot.label();
    let Some(i) = app.session.income(&app.stash.tabs, &app.rates) else {
        section(ui, "Доход", None);
        let first = app.session.bases.iter().map(|(_, b)| b.time).min();
        ui.label(small(match first {
            Some(t) => format!(
                "Первый подсчёт в {}. Нажми {key} на той же вкладке ещё раз, когда поиграешь.",
                clock(local(t))
            ),
            None if app.stash.tabs.is_empty() => {
                format!("Нажми {key} на вкладке с валютой сейчас и ещё раз, когда поиграешь.")
            }
            None => format!("Нажми {key} на вкладке с валютой, сравню с прошлым подсчётом."),
        }));
        return;
    };
    let color = if i.exalted < 0.0 { BAD } else { GOLD };
    ui.horizontal_wrapped(|ui| {
        let u = total_unit(i.exalted, app);
        icon(ui, app.art(), u.of(i.exalted, &app.rates).0, 32.0);
        ui.label(strong(signed(i.exalted, &app.rates, u), 28.0).color(color));
        if let Some(h) = i.per_hour() {
            let h = signed(h, &app.rates, total_unit(h, app));
            ui.label(strong(format!("{h} в час"), 14.0));
        }
        if let Some(m) = i.per_map() {
            let m = signed(m, &app.rates, total_unit(m, app));
            ui.label(
                RichText::new(format!("· {m} за карту"))
                    .size(13.0)
                    .color(TEXT),
            );
        }
    });
    let other = also(i.exalted, &app.rates, total_unit(i.exalted, app));
    if !other.is_empty() {
        ui.label(small(other));
    }
    // Spending is not a bad session.
    let (came, went) = i.both_ways();
    let mut flow = vec![];
    let sum = |ex: f64| money(ex, &app.rates, total_unit(ex, app));
    if came > 0.0 && went > 0.0 {
        flow.push(format!("Пришло {}, ушло {}", sum(came), sum(went)));
    }
    if i.expenses > 0.0 {
        flow.push(format!("учтено затрат: -{}", sum(i.expenses)));
    }
    if !flow.is_empty() {
        ui.label(flow.join(" · "));
    }
    ui.label(small(match i.since {
        Some((a, b)) if b.saturating_sub(a) < 600 => {
            format!("С прошлого подсчёта, {}. Обновить: {key}.", moment(a))
        }
        Some((a, _)) => format!(
            "Каждая вкладка сравнивается со своим прошлым подсчётом, самый ранний {}. Обновить: {key}.",
            moment(a)
        ),
        None => format!(
            "По вкладкам, посчитанным дважды, за {}. Обновить: {key}.",
            span(i.seconds)
        ),
    }));
    changes(ui, app, &i);
}

fn changes(ui: &mut Ui, app: &App, i: &Income) {
    const SHOW: usize = 6;
    for (id, n, worth) in i.parts.iter().take(SHOW) {
        row(ui, 20.0, rtl(), |ui| {
            cell(
                ui,
                84.0,
                small(signed(*worth, &app.rates, total_unit(*worth, app))),
            );
            let color = if *n > 0 { GOOD } else { BAD };
            let count = RichText::new(format!("{n:+}")).size(13.0).color(color);
            cell(ui, 44.0, count);
            ui.with_layout(ltr(), |ui| {
                icon(ui, app.art(), id, 18.0);
                let name = app.db.as_deref().and_then(|d| d.currency_name(id));
                ui.add(Label::new(RichText::new(name.unwrap_or(id)).size(13.0)).truncate());
            });
        });
    }
    if i.parts.len() > SHOW {
        ui.label(small(format!("и ещё {}", i.parts.len() - SHOW)));
    }
}

fn expenses_box(ui: &mut Ui, app: &mut App) {
    let active_count = app.session.active_expenses().len();
    let total = app.session.expenses_exalted(&app.rates);
    let label = if total > 0.0 {
        format!(
            "Затраты за сессию (-{})",
            money(total, &app.rates, total_unit(total, app))
        )
    } else if active_count > 0 {
        format!("Затраты за сессию ({active_count})")
    } else {
        "Учесть затраты (проходки, плитки…)".into()
    };
    egui::CollapsingHeader::new(small(label))
        .id_salt("expenses")
        .show(ui, |ui| {
            let mut add = false;
            ui.horizontal(|ui| {
                let w = number(&mut app.expense_amount)
                    .speed(0.5)
                    .range(0.0..=100_000.0)
                    .max_decimals(1);
                ui.add_sized(vec2(54.0, 22.0), w);
                for (id, name) in [("chaos", "хаос."), ("divine", "бож."), ("exalted", "возв.")]
                {
                    if ui
                        .selectable_label(
                            app.expense_currency == id,
                            RichText::new(name).size(12.0),
                        )
                        .clicked()
                    {
                        app.expense_currency = id;
                    }
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut app.expense_note)
                        .hint_text(RichText::new("За что (необязательно)").color(DIM))
                        .desired_width(220.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui
                    .add_enabled(app.expense_amount > 0.0, egui::Button::new("Добавить"))
                    .clicked()
                    || enter)
                    && app.expense_amount > 0.0
                {
                    add = true;
                }
            });
            if add {
                app.add_expense();
            }
            let mut remove = None;
            for (idx, e) in app.session.active_expenses() {
                row(ui, 20.0, rtl(), |ui| {
                    if ui
                        .add(egui::Button::new("×").frame(false))
                        .on_hover_text("Убрать")
                        .clicked()
                    {
                        remove = Some(idx);
                    }
                    let amt = format!(
                        "-{} {}",
                        num(e.amount),
                        currency(&e.currency, app.db.as_deref())
                    );
                    ui.label(RichText::new(amt).size(12.5).color(BAD));
                    ui.with_layout(ltr(), |ui| {
                        let note = if e.note.is_empty() {
                            "Затрата"
                        } else {
                            &e.note
                        };
                        ui.add(Label::new(small(note)).truncate());
                    });
                });
            }
            if let Some(idx) = remove {
                app.remove_expense(idx);
            }
        });
}

fn session_stats(ui: &mut Ui, s: &Stats) {
    let time = |t: Option<u64>| t.map_or("—".into(), span);
    Frame::new()
        .fill(PANEL)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.columns(4, |c| {
                for (ui, (name, value)) in c.iter_mut().zip([
                    ("В игре", span(s.total)),
                    ("Карт", s.finished().to_string()),
                    ("В среднем", time(s.average())),
                    ("Быстрейшая", time(s.fastest())),
                ]) {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(small(name));
                    ui.add(Label::new(strong(value, 15.0)).truncate());
                }
            });
            time_bar(ui, s);
        });
    for l in &s.levels {
        ui.horizontal(|ui| {
            ui.label(strong(format!("Уровень {} → {}", l.from, l.to), 14.0).color(GOOD));
            ui.label(small(format!("{}, последний в {}", l.name, clock(l.at))));
        });
    }
    if s.deaths > 0 {
        ui.label(format!("Смертей: {}", s.deaths));
    }
    if s.runs.is_empty() {
        return;
    }
    ui.add_space(4.0);
    section(ui, "Карты", None);
    for r in s.runs.iter().rev() {
        row(ui, 20.0, rtl(), |ui| {
            let color = if r.now { GOLD } else { TEXT };
            cell(
                ui,
                84.0,
                RichText::new(span(r.time)).size(13.0).color(color),
            );
            cell(ui, 44.0, small(format!("ур. {}", r.level)));
            if r.deaths > 0 {
                let t = format!("смертей: {}", r.deaths);
                cell(ui, 72.0, small(t).color(BAD));
            }
            ui.with_layout(ltr(), |ui| {
                ui.add_sized(vec2(36.0, 18.0), Label::new(small(clock(r.from))));
                let name = RichText::new(&r.name).size(13.0).color(color);
                ui.add(Label::new(name).truncate());
            });
        });
    }
}

/// Where the time went: maps, town, everything else.
fn time_bar(ui: &mut Ui, s: &Stats) {
    let blue = Color32::from_rgb(110, 140, 170);
    let grey = Color32::from_rgb(92, 84, 72);
    let parts = [
        ("карты", s.maps, GOLD),
        ("убежище и города", s.safe, grey),
        ("другое", s.other, blue),
    ];
    let all = (s.maps + s.safe + s.other).max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let mut x = rect.left();
    for (_, t, color) in parts {
        let w = rect.width() * t as f32 / all;
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w, rect.height()));
        ui.painter().rect_filled(r, CornerRadius::ZERO, color);
        x += w;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (name, t, color) in parts.into_iter().filter(|p| p.1 > 0) {
            let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
            ui.painter().rect_filled(dot, CornerRadius::same(2), color);
            ui.label(small(format!("{name} {}", span(t))));
            ui.add_space(5.0);
        }
    });
}

// ---------------------------------------------------------------- rates

fn rates(ui: &mut Ui, app: &mut App) {
    rates_overview(ui, app);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.rate_filter)
                .hint_text(RichText::new("Найти валюту, руну, сущность…").color(DIM))
                .desired_width(240.0),
        );
        if app.rates_busy {
            ui.label(small("Обновляю…"));
        } else if app.rates.updated > 0 {
            ui.label(small(format!("poe.ninja: {}", ago(app.rates.updated))));
        }
    });
    if let Some(e) = &app.rates_error {
        ui.colored_label(BAD, e);
    }
    let Some(db) = app.db.clone() else { return };
    let want = app.rate_filter.to_lowercase().replace('ё', "е");
    let mut rows: Vec<(&str, f64, &str)> = app
        .rates
        .divine
        .iter()
        .filter_map(|(id, d)| Some((db.currency_name(id)?, *d, id.as_str())))
        .filter(|(n, ..)| want.is_empty() || n.to_lowercase().replace('ё', "е").contains(&want))
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    if rows.is_empty() && !app.rates_busy {
        ui.label("Ничего не нашлось");
    }
    let h = ui.available_height().max(200.0);
    scroll()
        .max_height(h)
        .show_rows(ui, 20.0, rows.len(), |ui, range| {
            ui.set_width(ui.available_width());
            for (name, d, id) in &rows[range] {
                ui.horizontal(|ui| {
                    ui.set_height(20.0);
                    ui.with_layout(rtl(), |ui| {
                        ui.label(
                            RichText::new(money(
                                d * app.rates.exalted_per_divine,
                                &app.rates,
                                app.cfg.unit,
                            ))
                            .size(13.0)
                            .color(GOLD),
                        );
                        ui.with_layout(ltr(), |ui| {
                            icon(ui, app.art(), id, 20.0);
                            ui.add(Label::new(RichText::new(*name).size(13.0)).truncate());
                        });
                    });
                });
            }
        });
}

fn rate_day_readout(d: &RateDay) -> String {
    let mut parts = d.date.split('-');
    let (_, m, day) = (parts.next(), parts.next(), parts.next());
    let short = match (day, m) {
        (Some(d), Some(m)) => format!("{d}.{m}"),
        _ => d.date.clone(),
    };
    format!(
        "{short}: 1 бож. = {} · {} возв.",
        in_unit(d.chaos_per_divine, "chaos"),
        num(d.exalted_per_divine.round())
    )
}

fn rates_sparkline(ui: &mut Ui, days: &[RateDay]) {
    if days.len() < 2 {
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let vals: Vec<f64> = days.iter().map(|d| d.chaos_per_divine).collect();
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (hi - lo).max(0.1);
    let n = (days.len() - 1) as f32;
    let at = |i: usize| {
        let x = rect.left() + 4.0 + (rect.width() - 8.0) * (i as f32 / n);
        let y = rect.bottom() - 4.0 - (rect.height() - 8.0) * ((vals[i] - lo) / span) as f32;
        egui::pos2(x, y)
    };
    let pts: Vec<egui::Pos2> = (0..days.len()).map(at).collect();
    ui.painter()
        .add(egui::Shape::line(pts.clone(), Stroke::new(1.5_f32, GOLD)));
    let hovered = resp.hover_pos().map(|pos| {
        let t = ((pos.x - rect.left() - 4.0) / (rect.width() - 8.0).max(1.0)).clamp(0.0, 1.0);
        (t * n).round() as usize
    });
    if let Some(idx) = hovered {
        let p = pts[idx];
        ui.painter().vline(
            p.x,
            rect.y_range(),
            Stroke::new(1.0_f32, GOLD.gamma_multiply(0.45)),
        );
        ui.painter().circle_filled(p, 3.5, GOLD);
        let tip = rate_day_readout(&days[idx]);
        let font = egui::FontId::proportional(12.0);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            ui.id().with("rate-tip"),
        ));
        let galley = painter.layout_no_wrap(tip, font, TEXT);
        let pad = vec2(7.0, 4.0);
        let box_size = galley.size() + pad * 2.0;
        let x = (p.x - box_size.x / 2.0)
            .clamp(rect.left(), (rect.right() - box_size.x).max(rect.left()));
        let y = (rect.top() - box_size.y - 4.0).max(4.0);
        let bg = egui::Rect::from_min_size(egui::pos2(x, y), box_size);
        painter.rect_filled(bg, CornerRadius::same(4), BG);
        painter.rect_stroke(
            bg,
            CornerRadius::same(4),
            Stroke::new(1.0_f32, GOLD.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        painter.galley(bg.min + pad, galley, TEXT);
    } else if let Some(&last) = pts.last() {
        ui.painter().circle_filled(last, 2.5, GOLD);
    }
}

fn rates_overview(ui: &mut Ui, app: &mut App) {
    let Some(c_per_d) = app.rates.chaos_per_divine() else {
        return;
    };
    let ex_per_d = app.rates.exalted_per_divine;
    let ex_per_c = app.rates.exalted_per_chaos().unwrap_or(0.0);
    Frame::new()
        .fill(PANEL)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                icon(ui, app.art(), "divine", 20.0);
                ui.label(
                    strong(
                        format!(
                            "1 бож. = {} · {} возв.",
                            in_unit(c_per_d, "chaos"),
                            num(ex_per_d.round())
                        ),
                        14.0,
                    )
                    .color(GOLD),
                );
                if app.rate_history.league == app.rates.league
                    && let Some((pct, days)) = app.rate_history.change_pct(|d| d.chaos_per_divine)
                    && pct.abs() >= 0.5
                {
                    let sign = if pct > 0.0 { "+" } else { "" };
                    let color = if pct > 0.0 { GOOD } else { BAD };
                    ui.label(
                        RichText::new(format!("{sign}{:.0}% за {days} дн", pct))
                            .size(12.0)
                            .color(color),
                    );
                }
            });
            if ex_per_c > 0.0 {
                ui.label(small(format!("1 хаос = {} возв.", num(ex_per_c))));
            }
            if app.rate_history.league == app.rates.league && app.rate_history.days.len() >= 2 {
                rates_sparkline(ui, &app.rate_history.days);
            }
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                let w = number(&mut app.conv_amount)
                    .speed(0.5)
                    .range(0.0..=1_000_000.0)
                    .max_decimals(2);
                ui.add_sized(vec2(56.0, 22.0), w);
                for (id, name) in [("divine", "бож."), ("chaos", "хаос."), ("exalted", "возв.")]
                {
                    if ui
                        .selectable_label(app.conv_currency == id, RichText::new(name).size(12.0))
                        .clicked()
                    {
                        app.conv_currency = id;
                    }
                }
                let in_ex = app.conv_amount * app.rates.exalted(app.conv_currency).unwrap_or(0.0);
                let mut parts = vec![];
                if app.conv_currency != "divine" && ex_per_d > 0.0 {
                    parts.push(format!("{} бож.", num(in_ex / ex_per_d)));
                }
                if app.conv_currency != "chaos" && ex_per_c > 0.0 {
                    parts.push(format!("{} хаос.", num(in_ex / ex_per_c)));
                }
                if app.conv_currency != "exalted" {
                    let shown_ex = if in_ex >= 10.0 { in_ex.round() } else { in_ex };
                    parts.push(format!("{} возв.", num(shown_ex)));
                }
                if !parts.is_empty() {
                    ui.label(
                        RichText::new(format!("= {}", parts.join(" · ")))
                            .size(12.5)
                            .color(TEXT),
                    );
                }
            });
        });
}

// ---------------------------------------------------------------- settings

fn settings(ui: &mut Ui, app: &mut App) {
    let mut apply = false;
    scroll().max_height(ui.available_height()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label("Лига");
            let mut pick = app.cfg.league.clone();
            egui::ComboBox::from_id_salt("league")
                .width(260.0)
                .selected_text(&pick)
                .show_ui(ui, |ui| {
                    for l in &app.leagues {
                        ui.selectable_value(&mut pick, l.clone(), l);
                    }
                });
            if pick != app.cfg.league {
                app.set_league(pick);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Язык игры")
                .on_hover_text("Меняется и сам, когда проверяешь вещь на другом языке.");
            for l in [Lang::Ru, Lang::En] {
                if ui.selectable_label(app.cfg.lang == l, l.title()).clicked() {
                    app.set_language(l);
                }
            }
        });
        apply |= ui
            .checkbox(&mut app.cfg.instant_only, "Только мгновенный выкуп")
            .changed();
        apply |= ui
            .checkbox(
                &mut app.cfg.auto_search,
                "Искать сразу после нажатия клавиши",
            )
            .changed();
        ui.horizontal(|ui| {
            ui.label("Искать от");
            let r = ui.add(
                DragValue::new(&mut app.cfg.min_percent)
                    .range(50..=100)
                    .suffix("%"),
            );
            apply |= r.drag_stopped() || r.lost_focus();
            ui.label("значения свойства");
        });
        ui.horizontal(|ui| {
            ui.label("Выкидывать вещи дешевле");
            let r = ui.add(number(&mut app.cfg.junk).speed(0.1).range(0.0..=1e6));
            apply |= r.drag_stopped() || r.lost_focus();
            ui.label("возв.");
        });
        ui.horizontal(|ui| {
            ui.label("Суммы");
            for u in Unit::ALL {
                let t = match u {
                    Unit::Auto => "как удобнее",
                    Unit::Exalted => "в возв.",
                    Unit::Chaos => "в хаосах",
                    Unit::Divine => "в бож.",
                };
                if ui.selectable_label(app.cfg.unit == u, t).clicked() {
                    app.cfg.unit = u;
                    apply = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Размер окна");
            for (s, t) in [(0.85, "меньше"), (1.0, "обычный"), (1.2, "больше")] {
                if ui
                    .selectable_label((app.cfg.scale - s).abs() < 0.01, t)
                    .clicked()
                {
                    app.cfg.scale = s;
                    apply = true;
                }
            }
        });
        ui.horizontal(|ui| {
            if app.cfg.place.is_some() {
                ui.label("Окно открывается там, где ты его оставил");
                if ui.button(RichText::new("Сбросить").size(13.0)).clicked() {
                    app.cfg.place = None;
                    apply = true;
                }
            } else {
                ui.label(small(
                    "Окно можно перетащить за любое пустое место, оно запомнит, где стоит.",
                ));
            }
        });
        let mut auto = app.autostart;
        if ui
            .checkbox(&mut auto, "Запускать вместе с Windows")
            .changed()
        {
            app.actions.push(Action::Autostart(auto));
        }
        apply |= ui
            .checkbox(&mut app.cfg.auto_update, "Обновлять автоматически")
            .changed();
        apply |= ui
            .checkbox(&mut app.cfg.read_log, "Читать журнал игры для статистики")
            .on_hover_text(LOG_USE)
            .changed();
        apply |= ui
            .checkbox(&mut app.cfg.deals, "Окошко личного обмена")
            .on_hover_text(DEAL_USE)
            .changed();
        app.cfg.deals_asked |= app.cfg.deals;
        ui.add_space(6.0);
        section(ui, "Аккаунт торговли", None);
        match &app.auth {
            Auth::SignedOut => {
                ui.label(small(
                    "Без входа сайт ограничивает поиск 4 фильтрами. Вход через официальный pathofexile.com снимает лимит.",
                ));
                if ui.button("Войти в аккаунт").clicked() {
                    app.start_login();
                }
            }
            Auth::LoggingIn => {
                ui.label(
                    RichText::new("Открыто окно входа pathofexile.com…")
                        .size(13.0)
                        .color(GOLD),
                );
                ui.horizontal(|ui| {
                    if ui.button("Показать окно").clicked() {
                        crate::auth::focus_open_login();
                    }
                    if ui.button("Отмена").clicked() {
                        crate::auth::cancel_open_login();
                    }
                });
            }
            Auth::SignedIn { saved } => {
                ui.label(
                    RichText::new("Вход выполнен · лимит фильтров снят")
                        .size(13.0)
                        .color(GOOD),
                );
                let note = if *saved {
                    "Сессия зашифрована Windows и хранится только на этом ПК."
                } else {
                    "Сессия хранится только в памяти до закрытия программы."
                };
                ui.label(small(note));
                if ui.button("Выйти из аккаунта").clicked() {
                    app.logout();
                }
            }
            Auth::Expired => {
                ui.label(
                    RichText::new("Сессия истекла — войди снова, чтобы снять лимит фильтров.")
                        .size(13.0)
                        .color(GOLD),
                );
                if ui.button("Войти снова").clicked() {
                    app.start_login();
                }
            }
            Auth::NoRuntime => {
                ui.label(
                    RichText::new("Не найден компонент Windows Edge WebView2 Runtime.")
                        .size(13.0)
                        .color(BAD),
                );
                ui.horizontal(|ui| {
                    if ui.button("Скачать WebView2").clicked() {
                        app.actions
                            .push(Action::Open(crate::auth::RUNTIME_URL.into()));
                    }
                    if ui.button("Повторить").clicked() {
                        app.start_login();
                    }
                });
            }
            Auth::Failed(e) => {
                ui.label(RichText::new(e).size(13.0).color(BAD));
                if ui.button("Повторить вход").clicked() {
                    app.start_login();
                }
            }
        }
        ui.add_space(6.0);
        section(ui, "Клавиши", None);
        for s in Slot::ALL {
            ui.horizontal(|ui| {
                ui.label(RichText::new(s.title()).size(13.0));
                ui.with_layout(rtl(), |ui| {
                    let on = app.rebinding == Some(s);
                    let t = if on {
                        "нажми сочетание…".into()
                    } else {
                        app.cfg.key(s).label()
                    };
                    if ui
                        .add_sized(vec2(150.0, 24.0), egui::Button::new(t).selected(on))
                        .clicked()
                    {
                        app.rebinding = if on { None } else { Some(s) };
                    }
                });
            });
        }
        ui.label(small(
            "Нужны Ctrl или Alt, либо клавиша F1–F24. Esc закрывает окно.",
        ));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Папка с данными").clicked() {
                app.actions
                    .push(Action::Open(crate::store::dir().display().to_string()));
            }
            if ui.button("Выйти из программы").clicked() {
                app.actions.push(Action::Quit);
            }
        });
        ui.horizontal(|ui| {
            ui.label(small(format!("Версия {}", update::VERSION)));
            let idle = !matches!(app.update, Update::Busy | Update::Ready(_));
            let b = egui::Button::new(RichText::new("Проверить обновления").size(12.0));
            if ui.add_enabled(idle, b).clicked() {
                app.check_updates(true);
            }
            match &app.update {
                Update::Busy => _ = ui.label(small("Проверяю…")),
                Update::Current => _ = ui.label(small("Новее пока нет")),
                _ => {}
            }
        });
        if let Update::Failed(e) = &app.update {
            let text = format!("Обновление не удалось: {e}");
            ui.label(RichText::new(text).size(12.0).color(BAD));
        }
        // Wording required by the GGG developer policy.
        ui.label(small(
            "This product isn't affiliated with or endorsed by Grinding Gear Games in any way.",
        ));
    });
    if apply {
        app.actions.push(Action::Apply);
    }
}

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
