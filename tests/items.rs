use std::fs;

use poe2_lite_overlay::item::{self, Affix, Item, Rarity};
use poe2_lite_overlay::maps::{self, Danger};
use poe2_lite_overlay::statdb::{Db, Kind};

fn db() -> Db {
    let read = |n: &str| fs::read_to_string(format!("tests/fixtures/{n}.json")).unwrap();
    Db::new(
        serde_json::from_str(&read("stats")).unwrap(),
        serde_json::from_str(&read("items")).unwrap(),
        serde_json::from_str(&read("static")).unwrap(),
    )
}

fn items(db: &Db) -> Vec<Item> {
    let text = fs::read_to_string("tests/fixtures/items_ru.txt").unwrap();
    text.split("Класс предмета:")
        .skip(1)
        .map(|t| item::parse(&format!("Класс предмета:{t}"), db).expect("item"))
        .collect()
}

fn stat<'a>(it: &'a Item, part: &str) -> &'a item::Mod {
    it.mods
        .iter()
        .find(|m| m.text.contains(part))
        .unwrap_or_else(|| panic!("нет «{part}» в {it:#?}"))
}

#[test]
fn every_real_item_is_recognised() {
    let db = db();
    let all = items(&db);
    assert_eq!(all.len(), 14);
    let mut total = 0;
    for it in &all {
        assert!(it.base_known, "база: {}", it.base);
        assert!(it.category.is_some(), "категория: {}", it.class);
        assert!(it.ilvl.is_some());
        for m in &it.mods {
            total += 1;
            assert!(m.stat.is_some(), "{}: не найдено «{}»", it.base, m.text);
        }
    }
    assert_eq!(total, 77);
}

#[test]
fn staff_details() {
    let db = db();
    let it = &items(&db)[0];
    assert_eq!(it.category, Some("weapon.staff"));
    assert_eq!(
        (it.rarity, it.ilvl, it.sockets),
        (Rarity::Rare, Some(79), 2)
    );
    assert_eq!(it.name.as_deref(), Some("Вражеский знак"));
    assert!(it.fractured && !it.corrupted);

    let mana = stat(it, "максимуму маны");
    assert_eq!(
        (mana.kind, mana.affix, mana.tier),
        (Kind::Fractured, Some(Affix::Prefix), Some(2))
    );
    let s = mana.stat.as_ref().unwrap();
    assert!(
        s.ids[0].starts_with("explicit."),
        "расколотое ищем как обычное"
    );
    assert_eq!((s.value, s.range), (Some(290.0), Some((249.0, 298.0))));

    // One header, two separate stats.
    assert_eq!(
        stat(it, "радиуса обзора").tier,
        stat(it, "регенерации маны").tier
    );
    assert_eq!(it.mods.iter().filter(|m| m.kind == Kind::Rune).count(), 2);
}

#[test]
fn local_and_global_stats_differ() {
    let db = db();
    let all = items(&db);
    let id = |it: &Item, part: &str| stat(it, part).stat.as_ref().unwrap().ids.clone();
    let local_es = "explicit.stat_4052037485";
    assert_eq!(id(&all[1], "максимуму энергетического щита"), [local_es]);
    let ring = item::parse(
        "Класс предмета: Кольца\nРедкость: Редкий\nИмя\nКольцо с лазуритом\n--------\nУровень предмета: 80\n--------\n{ Префикс \"X\" (Уровень: 1) }\n+37(36-41) к максимуму энергетического щита",
        &db,
    )
    .unwrap();
    assert_ne!(id(&ring, "максимуму энергетического щита"), [local_es]);
    // Two site stats share the wording, both must be searched.
    assert_eq!(id(&all[7], "к духу").len(), 2);
}

#[test]
fn magic_base_is_found_inside_the_name() {
    let db = db();
    let all = items(&db);
    assert_eq!(all[9].base, "Возвышенный флакон жизни");
    assert_eq!(
        all[9].name.as_deref(),
        Some("Дурманящий Возвышенный флакон жизни медика")
    );
    assert_eq!(all[11].base, "Каменный оберег");
}

#[test]
fn plain_copy_without_headers_works() {
    let db = db();
    let it = item::parse(
        "Класс предмета: Боевые посохи\r\nРедкость: Редкий\r\nИмя\r\nНеизвестная база\r\n--------\r\nКачество: +20% (augmented)\r\nФизический урон: 40-60 (augmented)\r\nУрон от огня: 10-20 (augmented)\r\nШанс крит. попадания: 10.00%\r\nАтак в секунду: 1.50 (augmented)\r\n--------\r\nУровень предмета: 81\r\n--------\r\n+18% к сопротивлению молнии (rune)\r\n--------\r\n+72 к максимуму здоровья\r\nПросто описание, а не свойство\r\n--------\r\nОсквернено\r\n",
        &db,
    )
    .unwrap();
    assert_eq!(it.category, Some("weapon.warstaff"));
    assert_eq!((it.phys_dps, it.ele_dps), (Some(75.0), Some(22.5)));
    assert_eq!((it.quality, it.crit), (Some(20), Some(10.0)));
    assert!(it.corrupted && !it.base_known);
    assert_eq!(it.mods.len(), 2);
}

#[test]
fn currency_stack() {
    let db = db();
    let it = item::parse(
        "Класс предмета: Валюта для размещения\nРедкость: Валюта\nСфера хаоса\n--------\nРазмер стопки: 15/20\n--------\nОписание",
        &db,
    )
    .unwrap();
    assert_eq!((it.currency_id.as_deref(), it.stack), (Some("chaos"), 15));
    assert!(item::parse("просто текст", &db).is_none());
    assert!(!item::looks_like_item("просто текст"));
}

#[test]
fn real_waystones_match_the_danger_list() {
    let db = db();
    let known: Vec<_> = maps::known().collect();
    let text = fs::read_to_string("tests/fixtures/waystones_ru.txt").unwrap();
    let mut seen = 0;
    for t in text.split("\n\n") {
        let it = item::parse(t, &db).unwrap();
        assert!(it.is_waystone() && it.waystone_tier >= Some(9), "{t}");
        assert_eq!(it.unidentified, it.mods.is_empty(), "{t}");
        for m in &it.mods {
            let d = Danger::of(m);
            assert!(known.contains(&d), "{d:?}");
            seen += 1;
        }
    }
    assert!(seen > 100, "{seen}");
}
