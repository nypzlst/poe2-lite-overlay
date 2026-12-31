use super::*;

// ---------------------------------------------------------------- deals

pub(super) const DEAL_USE: &str = "Пишешь продавцу, и появляется окошко: что и у кого покупаешь, за \
сколько и сколько уже ждёшь. Когда хотят купить у тебя, оно тоже появится. Для этого программа следит за журналом игры и из чата \
берёт только запросы на обмен. Ничего не хранит и не отправляет. Клики проходят сквозь окошко, пока \
не подержишь мышь на его кнопках 2 секунды.";
/// The rest waits until there is room.
const DEALS: usize = 4;

/// Asked once, where it cannot be missed: the chat is read only after a yes.
pub(super) fn ask_about_deals(ui: &mut Ui, app: &mut App) {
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
pub(super) fn deals_line(ui: &mut Ui, app: &mut App) {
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

pub(super) fn deals(ui: &mut Ui, app: &mut App) {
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
