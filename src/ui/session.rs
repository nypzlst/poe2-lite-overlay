use super::*;

// ---------------------------------------------------------------- session

pub(super) const LOG_USE: &str = "Программа берёт из журнала игры (logs\\Client.txt) карты, время, уровни и \
смерти. Чат для этого не нужен и пропускается. Журнал читается, только когда открыта вкладка «Сессия» или «Карты», \
проверяется путевой камень или считается стеш, и никуда не отправляется.";

/// `5:45`, or `1 ч 12 мин` when seconds no longer matter.
pub(super) fn span(s: u64) -> String {
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{} ч {} мин", s / 3600, s % 3600 / 60)
    }
}

/// `58 мин`, `4 ч`, `1 ч 12 мин`.
pub(super) fn roughly(s: u64) -> String {
    match (s / 3600, s % 3600 / 60) {
        (0, m) => format!("{m} мин"),
        (h, 0) => format!("{h} ч"),
        (h, m) => format!("{h} ч {m} мин"),
    }
}

pub(super) fn clock(local: u64) -> String {
    format!("{}:{:02}", local / 3600 % 24, local / 60 % 60)
}

pub(super) fn signed(ex: f64, rates: &Rates, unit: Unit) -> String {
    let sign = if ex > 0.0 { "+" } else { "" };
    sign.to_owned() + &money(ex, rates, unit)
}

pub(super) fn session(ui: &mut Ui, app: &mut App) {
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
