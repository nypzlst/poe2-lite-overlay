use std::fs;

use poe2_lite_overlay::item::{self, Affix, Item, Rarity};
use poe2_lite_overlay::lang::Lang;
use poe2_lite_overlay::maps::{self, Danger};
use poe2_lite_overlay::query::Search;
use poe2_lite_overlay::statdb::{Db, Kind};

fn db() -> Db {
    dictionaries(Lang::Ru)
}

fn dictionaries(lang: Lang) -> Db {
    let read = |n: &str| fs::read_to_string(format!("tests/fixtures/{}", lang.file(n))).unwrap();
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
    let known: Vec<_> = maps::known(Lang::Ru).collect();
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

#[test]
fn the_english_game_is_read_too() {
    let db = dictionaries(Lang::En);
    let text = fs::read_to_string("tests/fixtures/items_en.txt").unwrap();
    let all: Vec<Item> = text
        .split("\n\n")
        .map(|t| {
            assert_eq!(Lang::of(t), Some(Lang::En));
            item::parse(t, &db).expect("item")
        })
        .collect();
    let [bow, armour, belt, magic, targe, ring, stone, orb] = &all[..] else {
        panic!("{}", all.len());
    };
    for it in &all {
        assert!(it.base_known || it.currency_id.is_some(), "{}", it.base);
        for m in &it.mods {
            assert!(m.stat.is_some(), "{}: {}", it.base, m.text);
        }
    }
    assert_eq!((bow.rarity, bow.sockets), (Rarity::Rare, 2));
    assert_eq!((bow.phys_dps, bow.quality), (Some(360.0), Some(20)));
    assert!(bow.fractured && !bow.corrupted);
    let phys = stat(bow, "171");
    assert_eq!((phys.kind, phys.tier), (Kind::Fractured, Some(1)));
    // A name such as "of the Crafted Ranger" says nothing about the kind.
    assert_eq!(stat(bow, "Accuracy").kind, Kind::Explicit);
    assert_eq!(stat(bow, "Projectile").affix, Some(Affix::Suffix));
    assert_eq!(stat(bow, "bolts").stat.as_ref().unwrap().value, Some(2.0));

    assert_eq!(armour.category, Some("armour.chest"));
    assert_eq!((armour.armour, armour.corrupted), (Some(2215.0), true));
    let local = &stat(armour, "increased Armour").stat;
    assert_eq!(local.as_ref().unwrap().ids, ["explicit.stat_1062208444"]);
    let search = Search::new(armour, 90);
    let on: Vec<_> = search.filters.iter().filter(|f| f.on).collect();
    assert!(on.iter().any(|f| f.label.contains("82%")), "{on:?}");
    assert!(on.iter().any(|f| f.label.contains("maximum Life")));

    let less = stat(belt, "reduced Charm Charges").stat.as_ref().unwrap();
    assert_eq!((less.value, less.range), (Some(14.0), Some((10.0, 15.0))));
    assert_eq!(magic.base, "Rider Bow");
    assert_eq!(
        magic.name.as_deref(),
        Some("Crackling Rider Bow of the Brute")
    );
    assert_eq!(targe.category, Some("armour.targe"));
    assert!(ring.unidentified && ring.rarity == Rarity::Unique);
    assert_eq!((orb.currency_id.as_deref(), orb.stack), (Some("chaos"), 15));

    assert_eq!(
        (stone.waystone_tier, stone.waystone_facts.len()),
        (Some(15), 5)
    );
    let known: Vec<_> = maps::known(Lang::En).collect();
    for m in &stone.mods {
        assert!(known.contains(&Danger::of(m)), "{}", m.text);
    }
    assert_eq!(stone.mods.len(), 6);
}

/// Lots of one rarity only: rare tablets cost several times more than plain
/// ones, and a used one less than a new one.
#[test]
fn a_plain_tablet_is_not_compared_with_rare_ones() {
    let tablet = |rarity: &str| {
        let text = format!(
            "Класс предмета: Плитки\nРедкость: {rarity}\nПлитка Делириума\n--------\n\
             Уровень предмета: 76\n--------\n{{ Собственное свойство }}\n\
             Добавляет Зеркало Делириума на карту\nОсталось зарядов - 10\n"
        );
        let it = item::parse(&text, &db()).expect("tablet");
        assert_eq!(it.category, Some("map.tablet"));
        Search::new(&it, 90)
    };
    for (rarity, option) in [
        ("Обычный", "normal"),
        ("Волшебный", "magic"),
        ("Редкий", "rare"),
    ] {
        let q = &tablet(rarity).body("securable")["query"];
        assert_eq!(
            q["filters"]["type_filters"]["filters"]["rarity"]["option"],
            option
        );
    }
    let s = tablet("Обычный");
    let on: Vec<_> = s.filters.iter().filter(|f| f.on).collect();
    assert_eq!((on.len(), on[0].min), (1, Some(10.0)), "{:?}", s.filters);
}

#[test]
fn poe2_10_mechanics_parse_cleanly() {
    let db = db();
    let chaos_bow = item::parse(
        "Класс предмета: Луки\nРедкость: Редкий\nТень\nЛук\n--------\n\
         Качество (свойства атак): +24% (augmented)\n\
         Урон от хаоса: 80-120 (augmented)\n\
         Шанс крит. попадания: 8.50%\n\
         Атак в секунду: 1.50 (augmented)\n\
         Гнёзда: S S S\n--------\nУровень предмета: 82\n--------\n\
         { Префикс \"Теневой\" (Уровень: 1) }\n+10 к ловкости\n\
         { Суффикс \"Быстрый\" (Уровень: 2) }\n+20% к сопротивлению огню\n\
         { Зачарование }\n+15% к сопротивлению холоду\n\
         { Собственное свойство }\n+10 к силе — Неизменяемое значение (implicit)\n--------\n\
         Освящено\nДважды осквернено\n",
        &db,
    )
    .unwrap();
    assert_eq!(chaos_bow.quality, Some(24));
    assert_eq!(chaos_bow.chaos_dps, Some(150.0));
    assert_eq!(chaos_bow.total_dps(), Some(150.0));
    assert!(chaos_bow.sanctified && chaos_bow.corrupted && chaos_bow.twice_corrupted);
    assert!(chaos_bow.is_exceptional());
    assert_eq!(
        (
            chaos_bow.prefixes,
            chaos_bow.suffixes,
            chaos_bow.max_affixes()
        ),
        (1, 1, Some(3))
    );
    assert!(chaos_bow.mods.iter().any(|m| m.kind == Kind::Enchant));
    assert!(
        chaos_bow
            .mods
            .iter()
            .any(|m| m.kind == Kind::Implicit && m.text == "+10 к силе")
    );

    let en_db = dictionaries(Lang::En);
    let omen = item::parse(
        "Item Class: Omens\nRarity: Currency\nOmen of Whittling\n--------\nStack Size: 1/10",
        &en_db,
    )
    .unwrap();
    assert_eq!(omen.category, Some("currency.omen"));

    let belt = item::parse(
        "Item Class: Belts\nRarity: Normal\nHeavy Belt\n--------\nItem Level: 82",
        &en_db,
    )
    .unwrap();
    assert!(belt.is_chance_base());
}
