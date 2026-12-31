use super::*;

// ---------------------------------------------------------------- price

pub(super) fn price(ui: &mut Ui, app: &mut App) {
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
pub(super) fn number<N: egui::emath::Numeric>(v: &mut N) -> DragValue<'_> {
    DragValue::new(v)
        .custom_formatter(|n, _| num(n))
        .custom_parser(|s| {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            s.replace(',', ".").parse().ok()
        })
}

/// One line of fixed height with everything centred vertically.
pub(super) fn row<R>(
    ui: &mut Ui,
    height: f32,
    layout: Layout,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), layout, add)
        .inner
}

/// Moves with the wheel and the bar. Pulling the content moves the window.
pub(super) fn scroll() -> ScrollArea {
    ScrollArea::vertical().scroll_source(ScrollSource {
        drag: false,
        ..ScrollSource::ALL
    })
}

pub(super) fn ltr() -> Layout {
    Layout::left_to_right(Align::Center)
}

pub(super) fn rtl() -> Layout {
    Layout::right_to_left(Align::Center)
}

/// Fixed-width, right-aligned cell.
pub(super) fn cell(ui: &mut Ui, width: f32, text: RichText) {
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

pub(super) fn waiting(l: &Look) -> Option<u64> {
    let Look::Wait(until) = l else { return None };
    let left = until
        .saturating_duration_since(Instant::now())
        .as_secs_f32();
    (left > 0.0).then_some(left.ceil() as u64)
}

/// Common states of a request; true when there is a result to show.
pub(super) fn progress(ui: &mut Ui, l: &Look) -> bool {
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
            if let Some(age) = trade::median_age_secs(&f.listings, now())
                && age >= 3 * 86_400
            {
                let days = age / 86_400;
                ui.label(
                    RichText::new(format!(
                        "Лоты старые (в среднем {days} дн.) — продаётся туго"
                    ))
                    .size(12.0)
                    .color(GOLD),
                );
            }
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
