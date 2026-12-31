use super::*;

// ---------------------------------------------------------------- rates

pub(super) fn rates(ui: &mut Ui, app: &mut App) {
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
                        if let Some(pct) = app.rates.change_7d(id)
                            && pct.abs() >= 1.0
                        {
                            let sign = if pct > 0.0 { "+" } else { "" };
                            let color = if pct > 0.0 { GOOD } else { BAD };
                            cell(
                                ui,
                                42.0,
                                RichText::new(format!("{sign}{pct:.0}%"))
                                    .size(11.5)
                                    .color(color),
                            );
                        }
                        ui.with_layout(ltr(), |ui| {
                            icon(ui, app.art(), id, 20.0);
                            ui.add(Label::new(RichText::new(*name).size(13.0)).truncate());
                        });
                    });
                });
            }
        });
}

pub(super) fn rate_day_readout(d: &RateDay) -> String {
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
