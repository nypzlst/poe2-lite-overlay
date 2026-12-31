use super::*;

// ---------------------------------------------------------------- stash

pub(super) fn stash(ui: &mut Ui, app: &mut App) {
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

pub(super) fn short_date(d: &str) -> String {
    let mut p = d.split('-').skip(1);
    match (p.next(), p.next()) {
        (Some(m), Some(d)) => format!("{d}.{m}"),
        _ => d.to_owned(),
    }
}

/// `в 4:37`, with the date unless it was today.
pub(super) fn moment(unix: u64) -> String {
    let (t, now) = (local(unix), local(trade::now()));
    let time = format!("в {}", clock(t));
    if t / 86_400 == now / 86_400 {
        return time;
    }
    format!("{} {time}", day_of(t))
}

/// Year, month and day, counted in days from 1970-01-01.
pub(super) fn date(days: u64) -> (u64, u64, u64) {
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
pub(super) fn day_of(local_time: u64) -> String {
    let (year, month, day) = date(local_time / 86_400);
    if year == date(local(trade::now()) / 86_400).0 {
        format!("{day}.{month:02}")
    } else {
        format!("{day}.{month:02}.{:02}", year % 100)
    }
}

pub(super) fn day_readout(d: &crate::stash::Day) -> String {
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

pub(super) fn section(ui: &mut Ui, title: &str, sum: Option<String>) {
    ui.horizontal(|ui| {
        ui.label(strong(title, 15.0));
        if let Some(s) = sum {
            ui.with_layout(rtl(), |ui| ui.label(strong(s, 14.0).color(GOLD)));
        }
    });
}

/// The name of a tab: custom player name if set, otherwise cut out of the screenshot.
fn tab_name(ui: &mut Ui, t: &Counted) {
    if let Some(custom) = t.display_name() {
        ui.add(Label::new(strong(custom, 13.0)).truncate());
        return;
    }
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
            ui.horizontal(|ui| {
                ui.label(small("Имя:"));
                let mut name = t.name.clone().unwrap_or_default();
                let r = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text(RichText::new("Авто (со скриншота)").color(DIM))
                        .desired_width(170.0),
                );
                if r.changed() {
                    let trimmed = name.trim();
                    t.name = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                    changed = true;
                }
            });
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
                if let Some(pct) = app.rates.change_7d(p.id())
                    && pct.abs() >= 5.0
                {
                    let sign = if pct > 0.0 { "+" } else { "" };
                    let color = if pct > 0.0 { GOOD } else { BAD };
                    ui.label(
                        RichText::new(format!("{sign}{pct:.0}%"))
                            .size(11.0)
                            .color(color),
                    )
                    .on_hover_text("Изменение цены за 7 дней (poe.ninja)");
                }
                if p.count >= 3
                    && let Some((next_id, gain)) = app.rates.reforge_gain(p.id())
                {
                    let crafts = p.count / 3;
                    let total_gain = gain * f64::from(crafts);
                    let next_name = name(&next_id);
                    ui.label(
                        RichText::new(format!(
                            "3→1 +{}",
                            money(total_gain, &app.rates, app.cfg.unit)
                        ))
                        .size(11.0)
                        .color(GOOD),
                    )
                    .on_hover_text(format!(
                        "Перековка {crafts}×3 → {crafts} «{next_name}»: выгода +{} (+{} за крафт)",
                        money(total_gain, &app.rates, app.cfg.unit),
                        money(gain, &app.rates, app.cfg.unit)
                    ));
                }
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
