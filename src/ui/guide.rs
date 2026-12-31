use super::*;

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

pub(super) fn guide(ui: &mut Ui, app: &mut App) {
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
