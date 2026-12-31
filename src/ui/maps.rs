use super::*;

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
pub(super) fn waystone(ui: &mut Ui, app: &mut App, it: &Item) {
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
pub(super) fn tablet_card(ui: &mut Ui, app: &mut App, it: &Item) {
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

pub(super) fn maps_tab(ui: &mut Ui, app: &mut App) {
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
