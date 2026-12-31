//! Renders the panel to a raw image without opening a window:
//! `cargo run --example preview -- <out-dir>`
use std::time::{Duration, Instant};

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, ViewportId, pos2, vec2};
use poe2_lite_overlay::app::{Action, App, CopyMode, Look, Tab, Update};
use poe2_lite_overlay::guide::{Folders, Shelf};
use poe2_lite_overlay::history::{Earned, Past};
use poe2_lite_overlay::item;
use poe2_lite_overlay::killers::{Diary, Stone};
use poe2_lite_overlay::lang::Lang;
use poe2_lite_overlay::maps::{self, Danger};
use poe2_lite_overlay::raster::{Canvas, Painter};
use poe2_lite_overlay::session::MapRun;
use poe2_lite_overlay::stash::{Counted, Day, Pile};
use poe2_lite_overlay::tabs::Kind;
use poe2_lite_overlay::trade::{Found, Listing};
use poe2_lite_overlay::ui;
use poe2_lite_overlay::vision::Picture;
use poe2_lite_overlay::wear::Wardrobe;

struct Shot {
    ctx: egui::Context,
    painter: Painter,
    dir: String,
    t: f64,
}

impl Shot {
    fn frame(&mut self, app: &mut App, events: Vec<Event>, save: Option<&str>) {
        let (w, h, k) = (440usize, 928usize, 1.0f32);
        self.t += 0.1;
        let size = vec2(w as f32, h as f32) / k;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(self.t),
            events,
            focused: true,
            ..RawInput::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(k);
        let out = self.ctx.run(input, |ctx| ui::show(ctx, app, size.y));
        self.painter.set_textures(&out.textures_delta);
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut px = vec![0u32; w * h];
        let start = Instant::now();
        self.painter.paint(
            &mut Canvas {
                width: w,
                height: h,
                pixels: &mut px,
            },
            k,
            &shapes,
        );
        if let Some(name) = save {
            println!("{name}: отрисовка {:?}", start.elapsed());
            let mut raw: Vec<u8> = [w as u32, h as u32]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            raw.extend(px.iter().flat_map(|p| p.to_le_bytes()));
            std::fs::write(format!("{}/{name}.raw", self.dir), raw).unwrap();
        }
    }

    fn save(&mut self, app: &mut App, name: &str) {
        self.frame(app, vec![], None);
        // Icons arrive in the background.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            if app.poll() {
                self.frame(app, vec![], None);
            }
        }
        self.frame(app, vec![], Some(name));
    }
}

fn wait(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        app.poll();
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "не дождались: {what}, {:?}",
            app.db_error
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A made-up evening in the format of the game's log.
const LOG: &str = r#"2026/12/25 18:02:00 ***** LOG FILE OPENING *****
2026/12/25 18:02:40 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
2026/12/25 18:02:41 1 a [INFO Client 2] [SCENE] Set Source [Снесённое убежище]
2026/12/25 18:09:10 1 a [DEBUG Client 2] Generating level 75 area "MapMesa" with seed 11
2026/12/25 18:09:11 1 a [INFO Client 2] [SCENE] Set Source [Плоскогорье]
2026/12/25 18:13:20 1 a [INFO Client 2] : Герой (Хрономант) достигает 80 уровня
2026/12/25 18:15:02 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
2026/12/25 18:17:30 1 a [DEBUG Client 2] Generating level 76 area "MapHive" with seed 12
2026/12/25 18:17:31 1 a [INFO Client 2] [SCENE] Set Source [Улей]
2026/12/25 18:20:05 1 a [INFO Client 2] : Герой был повержен.
2026/12/25 18:22:41 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
2026/12/25 18:25:00 1 a [DEBUG Client 2] Generating level 72 area "Sanctum_1_Foyer_1" with seed 13
2026/12/25 18:41:00 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
2026/12/25 18:43:10 1 a [DEBUG Client 2] Generating level 75 area "MapRustbowl" with seed 14
2026/12/25 18:43:11 1 a [INFO Client 2] [SCENE] Set Source [Ржавая чаша]
2026/12/25 18:47:04 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
2026/12/25 19:14:30 1 a [INFO Client 2] Closing game gracefully
"#;

fn main() {
    let dir = std::env::args().nth(1).expect("output folder");
    // Made-up data must not get into the real settings.
    unsafe { std::env::set_var(poe2_lite_overlay::store::ELSEWHERE, format!("{dir}/data")) };
    let mut app = App::new(|| "2026-12-25".into(), || {});
    let ctx = egui::Context::default();
    ui::style(&ctx);
    let mut s = Shot {
        ctx,
        painter: Painter::default(),
        dir,
        t: 0.0,
    };
    s.save(&mut app, "0-start");
    app.cfg.tried = true;
    app.cfg.read_log = true;
    s.save(&mut app, "0a-steps");
    app.cfg.read_log = false;
    wait(&mut app, "словари", |a| a.db.is_some());
    app.want_rates();
    wait(&mut app, "курсы", |a| !a.rates_busy);
    let text = std::fs::read_to_string("tests/fixtures/items_ru.txt").unwrap();
    let items: Vec<String> = text
        .split("Класс предмета:")
        .skip(1)
        .map(|t| format!("Класс предмета:{t}"))
        .collect();
    for (n, i) in [("1-staff", 0), ("2-belt", 3), ("3-unique", 5)] {
        app.item_text(&items[i], CopyMode::Price);
        wait(&mut app, n, |a| {
            !matches!(a.check.as_ref().unwrap().look, Look::Busy)
        });
        s.save(&mut app, n);
    }
    app.keep_checked();
    app.item_text(
        "Класс предмета: Валюта для размещения\nРедкость: Валюта\nСфера хаоса\n--------\nРазмер стопки: 15/20",
        CopyMode::Price,
    );
    s.save(&mut app, "4-currency");
    dragging(&mut s, &mut app);
    trades(&mut s, &mut app);
    // For pictures that everybody may see: nothing from a real stash.
    let public = std::env::var("PUBLIC").is_ok();
    if public {
        made_up_tabs(&mut app);
    } else if let Ok(raw) = std::fs::read("tests/local/tab.raw") {
        let n = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let pixels = (8..raw.len()).step_by(4).map(n).collect();
        app.tab_picture(Picture {
            width: n(0) as usize,
            height: n(4) as usize,
            pixels,
        });
        wait(&mut app, "картинки", |a| a.book_busy.is_none());
    }
    // A folder with screenshots of other tabs.
    if let Ok(shots) = std::env::var("SHOTS") {
        for f in shots.split(';') {
            let p = Picture::from_bmp(&std::fs::read(f).unwrap()).unwrap();
            app.tab_picture(p);
            println!("{f}: {:?}", app.note);
        }
    }
    // Made-up past days, only to see the chart.
    let last = app.stash.history.pop();
    let rich = if public { 6.5 } else { 1.0 };
    for (d, v) in [
        ("2026-12-21", 0.6),
        ("2026-12-22", 0.9),
        ("2026-12-23", 0.8),
        ("2026-12-24", 1.3),
    ] {
        let v = v * rich;
        app.stash.history.push(Day {
            date: d.into(),
            exalted: v * 314.0,
            divine: v,
        });
    }
    app.stash.history.extend(last);
    s.save(&mut app, "5-stash");
    guides(&mut s, &mut app);
    verdicts(&mut s, &mut app, &items);
    session(&mut s, &mut app);
    waystones(&mut s, &mut app);
    app.tab = Tab::Rates;
    s.save(&mut app, "6-rates");
    app.tab = Tab::Settings;
    s.save(&mut app, "7-settings");
    app.note = None;
    app.update = Update::Ready("9.9.9".into());
    s.save(&mut app, "8-update");
    app.update = Update::Failed("нет соединения с сервером".into());
    s.save(&mut app, "9-update-failed");
}

/// A made-up guide and its next version. With `GUIDES` set to a folder with
/// `old` and `new` in it, the last pictures use the files from there.
/// Presses the button at `from`, goes `by` down and lets go. Was the window
/// moved or closed by that?
fn pull(s: &mut Shot, app: &mut App, from: Pos2, by: f32) -> (bool, bool) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    app.actions.clear();
    s.frame(app, vec![Event::PointerMoved(from)], None);
    s.frame(app, vec![button(from, true)], None);
    for i in 1..=5 {
        let p = from + vec2(0.0, by * i as f32 / 5.0);
        s.frame(app, vec![Event::PointerMoved(p)], None);
    }
    s.frame(app, vec![button(from + vec2(0.0, by), false)], None);
    s.frame(app, vec![], None);
    let got = std::mem::take(&mut app.actions);
    let has = |f: fn(&Action) -> bool| got.iter().any(f);
    (
        has(|a| matches!(a, Action::Drag)),
        has(|a| matches!(a, Action::Close)),
    )
}

fn pulled(s: &mut Shot, app: &mut App, x: f32, y: f32) -> bool {
    pull(s, app, pos2(x, y), 40.0).0
}

/// Pulling a text or an empty place moves the window; buttons, numbers and
/// the scroll bar keep working.
fn dragging(s: &mut Shot, app: &mut App) {
    let close = pos2(420.0, 22.0);
    for tab in [Tab::Settings, Tab::Stash, Tab::Rates, Tab::Price] {
        app.tab = tab;
        assert_eq!(pull(s, app, pos2(6.0, 300.0), 40.0), (true, false), "край");
        assert_eq!(
            pull(s, app, pos2(6.0, 300.0), 0.0),
            (false, false),
            "щелчок"
        );
        assert_eq!(pull(s, app, close, 0.0), (false, true), "крестик");
    }
    app.tab = Tab::Settings;
    let hits = (60..900).step_by(12).map(|y| pos2(60.0, y as f32));
    let moved = hits.filter(|p| pull(s, app, *p, 40.0).0).count();
    assert_eq!(moved, 70, "за текст и кнопки");
}

/// Local time the way the game's log has it (Howard Hinnant's algorithm).
fn stamp() -> String {
    let now = poe2_lite_overlay::session::local_now();
    let z = now / 86_400 + 719_468;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    let y = yoe + z / 146_097 * 400 + u64::from(m <= 2);
    let s = now % 86_400;
    format!(
        "{y}/{m:02}/{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Requests come from a log written on the spot; all names are made up.
fn trades(s: &mut Shot, app: &mut App) {
    use poe2_lite_overlay::deals::Step;
    use std::io::Write;
    let game = format!("{}/game", s.dir);
    std::fs::create_dir_all(format!("{game}/logs")).unwrap();
    let path = format!("{game}/logs/Client.txt");
    std::fs::write(&path, "").unwrap();
    let say = |lines: &[&str]| {
        let mut f = std::fs::File::options().append(true).open(&path).unwrap();
        for l in lines {
            writeln!(f, "{} 1 a [INFO Client 1] {l}\r", stamp()).unwrap();
        }
    };
    let kept = app.cfg.clone();
    (app.cfg.tried, app.cfg.game_dir) = (true, game.clone());
    app.tab = Tab::Stash;
    s.save(app, "3e-deals-question");
    (app.cfg.deals, app.cfg.game_dir) = (true, game);
    app.note = None;
    app.small = true;
    app.follow_deals();
    say(&[
        "@От Morozko_Frost: Здравствуйте, хочу купить у вас Чёрное сердце, Железное кольцо за 40 \
         exalted в лиге Conquerors of Wraeclast (секция \"премка\"; позиция: 5 столбец, 3 ряд)",
    ]);
    assert!(app.follow_deals());
    s.save(app, "3a-deal");
    say(&[
        ": Morozko_Frost присоединился.",
        "@Кому RingSmith: Hi, I would like to buy your Doom Loop, Amethyst Ring of the Very Long \
         Name listed for 1.5 divine in Conquerors of Wraeclast (stash tab \"b\"; position: left \
         3, top 7)",
        "@От Ded_Pihto: Здравствуйте, хочу купить у вас Фокус из слоновой кости за 3 chaos в лиге \
         Conquerors of Wraeclast (секция \"продажа всякого барахла\"; позиция: 11 столбец, 12 \
         ряд) а за 2 отдашь? очень надо, играю этим билдом первый раз",
        "@От Ded_Pihto: Здравствуйте, хочу купить у вас Фокус из слоновой кости за 3 chaos в лиге \
         Conquerors of Wraeclast (секция \"продажа всякого барахла\"; позиция: 11 столбец, 12 ряд)",
    ]);
    for i in 0..3 {
        let l = format!("@От Kto_{i}: Здравствуйте, хочу купить у вас Кольцо в лиге Standard");
        say(&[&l]);
    }
    assert!(app.follow_deals());
    let id = app.deals.list[0].id;
    app.deal_step(id, Step::Trade);
    assert!(matches!(&app.actions[..], [Action::Say(l)] if l == "/tradewith Morozko_Frost"));
    app.actions.clear();
    say(&[": Сделка совершена."]);
    app.follow_deals();
    s.save(app, "3b-deals");
    app.deals.stop();
    std::fs::write(&path, "").unwrap();
    say(&[
        "@Кому RingSmith: Hi, I would like to buy your Doom Loop, Amethyst Ring listed for 1.5 \
         divine in Conquerors of Wraeclast (stash tab \"b\"; position: left 3, top 7)",
        ": Сделка совершена.",
    ]);
    app.follow_deals();
    s.save(app, "3d-deal-maybe");
    let button = app.nap.spots[1].center();
    let t = Instant::now();
    for ms in [0, 1300] {
        app.nap.mouse(button, false, t + Duration::from_millis(ms));
    }
    s.save(app, "3f-deal-waking");
    app.nap.mouse(button, false, t + Duration::from_secs(2));
    assert!(app.nap.awake);
    s.save(app, "3g-deal-awake");
    app.small = false;
    app.tab = Tab::Price;
    s.save(app, "3c-deals-panel");
    app.deals.stop();
    app.cfg = kept;
}

fn guides(s: &mut Shot, app: &mut App) {
    let day = |d: u64| std::time::SystemTime::now() - Duration::from_secs(d * 86_400);
    let write = |path: &str, text: &[u8], d: u64| {
        std::fs::write(path, text).unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(day(d)).unwrap();
    };
    let root = format!("{}/guides", s.dir);
    let _ = std::fs::remove_dir_all(&root);
    let (game, new) = (format!("{root}/game"), format!("{root}/downloads"));
    std::fs::create_dir_all(format!("{game}/BuildPlanner")).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    app.guide = Shelf::default();
    app.guide.folders = Folders {
        game: Some(game.clone().into()),
        downloads: Some(new.clone().into()),
    };
    app.tab = Tab::Guide;
    app.note = None;
    s.save(app, "4a-guide-none");
    let old = include_str!("../tests/fixtures/guide_old.build");
    write(
        &format!("{game}/BuildPlanner/Bolt.build"),
        old.as_bytes(),
        14,
    );
    let again = || std::thread::sleep(Duration::from_millis(2100));
    again();
    s.save(app, "4b-guide-choose");
    app.guide.take(0);
    app.guide_chosen();
    s.save(app, "4c-guide-old");
    // Another variant from the same page, downloaded together with it.
    let mut twin: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/guide_new.build")).unwrap();
    twin["name"] = "Bolt for bosses".into();
    let file = format!("{game}/BuildPlanner/Bosses.build");
    write(&file, twin.to_string().as_bytes(), 14);
    again();
    app.refresh_guide();
    app.guide.picked = Some(file.into());
    app.guide_chosen();
    wait(app, "названия", |a| a.names_ready());
    s.save(app, "4c2-guide-variant");
    // A guide from some other folder.
    twin["name"] = "Fire Wall Witch".into();
    twin["link"] = "https://example.com/witch".into();
    let file = format!("{root}/Witch.build");
    write(&file, twin.to_string().as_bytes(), 1);
    app.add_guide(file.as_ref());
    s.save(app, "4c3-guide-added");
    app.add_guide(format!("{root}/nothing.build").as_ref());
    s.save(app, "4c4-guide-bad-file");
    std::fs::remove_file(format!("{game}/BuildPlanner/Witch.build")).unwrap();
    app.note = None;
    app.guide.picked = None;
    app.guide_chosen();
    let fresh = include_str!("../tests/fixtures/guide_new.build");
    write(&format!("{new}/Bolt.build"), fresh.as_bytes(), 0);
    again();
    app.refresh_guide();
    wait(app, "названия", |a| a.names_ready());
    s.save(app, "4d-guide-changes");
    let bar: Vec<i32> = (400..440)
        .filter(|x| !pulled(s, app, *x as f32, 450.0))
        .collect();
    println!("полоса прокрутки: {bar:?}");
    assert!(!bar.is_empty() && bar.len() < 20);
    let keys: Vec<String> = app
        .changes
        .iter()
        .flat_map(|c| c.steps())
        .map(|s| s.key.clone())
        .collect();
    app.guide.done.extend(keys.into_iter().take(3));
    app.guide.install(0).unwrap();
    s.save(app, "4e-guide-done");
    if let Ok(dir) = std::env::var("GUIDES") {
        app.guide = Shelf::default();
        app.guide.folders = Folders {
            game: Some(format!("{dir}/old").into()),
            downloads: Some(format!("{dir}/new").into()),
        };
        app.guide_chosen();
        s.save(app, "4f-guide-real");
        if let Some(c) = &app.changes {
            println!("{c:#?}");
        }
    }
}

fn made_up_tabs(app: &mut App) {
    let tab = |kind, list: &[(&str, u32)]| Counted {
        id: 0,
        kind,
        label: None,
        name: None,
        time: poe2_lite_overlay::trade::now() - 240,
        piles: list
            .iter()
            .map(|(id, n)| Pile {
                ids: vec![(*id).to_owned()],
                count: *n,
                check: false,
                cells: 1,
            })
            .collect(),
    };
    app.stash.tabs.clear();
    app.stash.put(tab(
        Kind::Grid,
        &[("exalted", 31), ("chaos", 12), ("vaal", 25), ("regal", 14)],
    ));
    app.stash.put(tab(
        Kind::Special,
        &[
            ("greater-essence-of-the-mind", 6),
            ("greater-essence-of-the-body", 4),
        ],
    ));
    let i = app.stash.put(tab(
        Kind::Currency,
        &[
            ("divine", 3),
            ("exalted", 164),
            ("chaos", 41),
            ("annul", 5),
            ("vaal", 37),
            ("regal", 58),
            ("alch", 112),
            ("gcp", 9),
            ("transmute", 240),
            ("aug", 195),
        ],
    ));
    app.open = Some(app.stash.tabs[i].id);
    app.tab = Tab::Stash;
    let exalted = app.stash.total(&app.rates);
    app.stash.history = vec![Day {
        date: "2026-12-25".into(),
        exalted,
        divine: exalted / app.rates.exalted_per_divine,
    }];
}

/// "Wear, sell or throw away" with made-up prices, without asking the site.
fn verdicts(s: &mut Shot, app: &mut App, items: &[String]) {
    let (search, guide) = (app.cfg.auto_search, std::mem::take(&mut app.guide));
    app.cfg.auto_search = false;
    app.wardrobe = Wardrobe::default();
    let price = |ex: f64| {
        let lot = |i: usize| Listing {
            amount: ex + i as f64,
            currency: "exalted".into(),
            seller: format!("seller {i}"),
            listed: poe2_lite_overlay::trade::now() - 5000 * (i as u64 + 1),
            ..Listing::default()
        };
        Look::Done(Found {
            id: "x".into(),
            total: 5,
            listings: (0..5).map(lot).collect(),
            ..Found::default()
        })
    };
    let show = |s: &mut Shot, app: &mut App, i: usize, look: Look, name: &str| {
        app.item_text(&items[i], CopyMode::Price);
        wait(app, "названия", |a| {
            a.guide.mine.is_none() || a.names_ready()
        });
        app.check.as_mut().unwrap().look = look;
        s.save(app, name);
    };
    show(s, app, 3, price(1.0), "4h-verdict-no-guide");
    let root = format!("{}/guides/wear", s.dir);
    std::fs::create_dir_all(format!("{root}/BuildPlanner")).unwrap();
    std::fs::write(format!("{root}/BuildPlanner/Wear.build"), WEAR).unwrap();
    app.guide.folders.game = Some(root.into());
    app.refresh_guide();
    app.guide.take(0);
    show(s, app, 3, price(40.0), "4i-verdict-maybe");
    app.put_on("Belt1");
    s.save(app, "4j-verdict-on");
    show(s, app, 6, price(1.0), "4k-verdict-ring");
    app.put_on("Ring2");
    show(s, app, 5, price(700.0), "4l-verdict-unique");
    show(s, app, 4, price(60.0), "4m-verdict-sell");
    show(s, app, 1, price(1.0), "4n-verdict-junk");
    show(s, app, 0, Look::Idle, "4o-verdict-idle");
    let mut many = price(38.0);
    if let Look::Done(f) = &mut many {
        (f.total, f.fresh) = (5452, Some("за 3 часа"));
    }
    show(s, app, 9, many, "4q-verdict-flask");
    app.put_on("Flask1");
    show(s, app, 11, price(1.0), "4r-verdict-charm");
    app.put_on("Charm1");
    s.save(app, "4s-verdict-charm-on");
    show(s, app, 13, price(1.0), "4t-verdict-charm-wear");
    app.tab = Tab::Guide;
    s.save(app, "4p-guide-worn");
    app.guide = guide;
    app.cfg.auto_search = search;
}

const WEAR: &str = r#"{"name": "Bolt", "skills": [], "passives": [], "inventory_slots": [
{"inventory_id": "Belt1", "additional_text": "Rawhide Belt\n1. +90 to maximum Life\n2. +31% to Fire Resistance\n3. +26% to Cold Resistance\n4. +36% to Lightning Resistance\n5. +90 to maximum Mana"},
{"inventory_id": "Ring1", "unique_name": "Snakepit"},
{"inventory_id": "Ring2", "additional_text": "Ruby Ring\n1. +150 to maximum Mana\n2. +31% to Fire Resistance\n3. 35% increased Cold Damage"},
{"inventory_id": "BodyArmour1", "additional_text": "Vile Robe\n1. +38 to Spirit\n2. +31% to Fire Resistance\n3. +100 to maximum Life"},
{"inventory_id": "Helm1", "unique_name": "Scold's Bridle"},
{"inventory_id": "Flask1", "slot_x": 0, "additional_text": "Transcendent Life Flask\n1. 56% increased Amount Recovered\n2. 21% Chance to gain a charge when you kill an enemy"},
{"inventory_id": "Charm1", "slot_x": 0, "additional_text": "Thawing Charm\n1. 31% increased maximum Charges"},
{"inventory_id": "Charm1", "slot_x": 1, "unique_name": "Sanguis Heroum"},
{"inventory_id": "Weapon1", "additional_text": "Siphoning Wand\n1. +5 to Level of all Spell Skills"}]}"#;

/// With `GAME_DIR` set the last picture uses the real log.
fn session(s: &mut Shot, app: &mut App) {
    app.tab = Tab::Session;
    app.cfg.read_log = false;
    s.save(app, "5a-session-off");
    app.cfg.read_log = true;
    let game = format!("{}/game", s.dir);
    std::fs::create_dir_all(format!("{game}/logs")).unwrap();
    std::fs::write(format!("{game}/logs/Client.txt"), LOG).unwrap();
    app.cfg.game_dir = game;
    for t in &app.stash.tabs {
        app.session.counted(t.id, &t.shot(), None);
    }
    s.save(app, "5b-session-first");
    for (_, b) in &mut app.session.bases {
        b.time -= 72 * 60;
        for (i, (_, n)) in b.counts.iter_mut().enumerate() {
            *n = if i % 5 == 2 {
                *n + 2
            } else {
                *n - (*n).min(i as u32 % 4)
            };
        }
    }
    s.save(app, "5c-session");
    for (_, b) in &mut app.session.bases {
        b.time -= 40 * 86_400;
    }
    app.session.bases[0].1.time += 5000;
    s.save(app, "5c2-session-since");
    let start = app.session.start();
    let rates = &app.rates;
    let old = |(i, played, maps, deaths, ex): (u64, u64, usize, usize, Option<f64>)| Past {
        start: start - i * 86_400 - i * 1234,
        played: played * 60,
        maps,
        in_maps: maps as u64 * 290,
        deaths,
        earned: ex.and_then(|ex| Earned::new(ex, rates)),
    };
    let some = [
        (9, 45, 4, 1, None),
        (7, 190, 21, 2, Some(812.0)),
        (6, 95, 11, 0, Some(64.0)),
        (5, 12, 1, 0, None),
        (4, 130, 14, 6, Some(-71.0)),
        (3, 77, 9, 3, Some(9.0)),
        (2, 240, 32, 4, Some(420.0)),
        (1, 58, 5, 1, Some(151.0)),
    ];
    app.history.sessions = some.into_iter().map(old).collect();
    // The list is below the fold.
    app.cfg.deals_asked = true;
    app.stash.tabs.iter_mut().for_each(|t| t.time = 0);
    s.save(app, "5c3-session-history");
    if let Ok(dir) = std::env::var("GAME_DIR") {
        app.cfg.game_dir = dir;
        // The log is read at most once in five seconds.
        std::thread::sleep(Duration::from_secs(5));
        let start = Instant::now();
        app.refresh_session();
        println!("журнал прочитан за {:?}", start.elapsed());
        s.save(app, "5d-session-real");
    }
}

fn waystones(s: &mut Shot, app: &mut App) {
    let text = std::fs::read_to_string("tests/fixtures/waystones_ru.txt").unwrap();
    let stones: Vec<&str> = text.split("\n\n").collect();
    app.cfg.dangers.clear();
    app.item_text(stones[0], CopyMode::Price);
    s.save(app, "5e-stone-first");
    let hard = [
        "молнии",
        "Игроки имеют",
        "критического",
        "Слабостью",
        "максимум",
    ];
    for d in maps::known(Lang::Ru).filter(|d| hard.iter().any(|h| d.text.contains(h))) {
        maps::toggle(&mut app.cfg.dangers, d);
    }
    app.item_text(stones[0], CopyMode::Price);
    s.save(app, "5f-stone-bad");
    let closed = stones.iter().find(|t| t.contains("Неопознано")).unwrap();
    app.item_text(closed, CopyMode::Price);
    s.save(app, "5g-stone-closed");
    app.tab = Tab::Maps;
    app.note = None;
    s.save(app, "5h-maps");
    app.cfg.dangers.clear();
    s.save(app, "5i-maps-empty");
    killers(s, app, &stones);
}

/// Made-up maps on real waystones: the player cannot stand one modifier.
fn killers(s: &mut Shot, app: &mut App, stones: &[&str]) {
    app.cfg.read_log = false;
    s.save(app, "5j-killers-off");
    app.cfg.read_log = true;
    app.diary = Diary::default();
    s.save(app, "5k-killers-none");
    let db = app.db.clone().unwrap();
    let day = app.session.stats().unwrap().start + 100_000;
    let names = ["Плоскогорье", "Улей", "Ржавая чаша", "Ущелье"];
    let mut runs = vec![];
    for (i, text) in stones.iter().cycle().take(60).enumerate() {
        let it = item::parse(text, &db).unwrap();
        let mods: Vec<_> = it.mods.iter().map(Danger::of).collect();
        let bad = mods.iter().any(|m| m.text.contains("подожженной"));
        let from = day + i as u64 * 600;
        app.diary.check(Stone {
            time: from - 40,
            title: it.name.clone().unwrap_or(it.base),
            level: 79,
            mods: (!it.unidentified).then_some(mods),
        });
        runs.push((from, u32::from(if bad { i % 5 != 0 } else { i % 9 == 0 })));
        if i == 9 || i == 59 {
            let run = |(n, (from, deaths)): (usize, &(u64, u32))| MapRun {
                id: "MapMesa".into(),
                seed: n.to_string(),
                name: names[n % 4].into(),
                level: 79,
                from: *from,
                home: from - 90,
                time: 400,
                deaths: *deaths,
                now: false,
            };
            app.diary.follow(runs.iter().enumerate().map(run).collect());
            app.tab = Tab::Maps;
            s.save(
                app,
                if i == 9 {
                    "5l-killers-few"
                } else {
                    "5m-killers"
                },
            );
        }
    }
    // Opens the list of maps, then the choice of a waystone for the first one.
    for (at, name) in [
        ((80.0, 512.0), "5m2-recorded"),
        ((200.0, 563.0), "5m3-choice"),
    ] {
        let pos = Pos2::from(at);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        s.frame(app, vec![Event::PointerMoved(pos)], None);
        s.frame(app, vec![button(true)], None);
        s.frame(app, vec![button(false)], None);
        for _ in 0..8 {
            s.frame(app, vec![], None);
        }
        s.save(app, name);
    }
    let cursed = stones.iter().find(|t| t.contains("подожженной")).unwrap();
    app.item_text(cursed, CopyMode::Price);
    s.save(app, "5n-stone-suspect");
}
