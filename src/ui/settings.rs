use super::*;

// ---------------------------------------------------------------- settings

pub(super) fn settings(ui: &mut Ui, app: &mut App) {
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
