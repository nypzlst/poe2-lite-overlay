//! "Wear, sell or throw away" on made-up items and a made-up guide.
use std::fs;

use poe2_lite_overlay::guide::Guide;
use poe2_lite_overlay::item::{self, Item};
use poe2_lite_overlay::lang::Lang;
use poe2_lite_overlay::names::Names;
use poe2_lite_overlay::statdb::Db;
use poe2_lite_overlay::wear::{self, Advice, Answer, Shown, Wardrobe};
use serde_json::json;

fn dictionaries(lang: Lang) -> Db {
    let read = |n: &str| fs::read_to_string(format!("tests/fixtures/{}", lang.file(n))).unwrap();
    Db::new(
        serde_json::from_str(&read("stats")).unwrap(),
        serde_json::from_str(&read("items")).unwrap(),
        serde_json::from_str(&read("static")).unwrap(),
    )
}

/// A rare item with these modifiers.
fn rare(db: &Db, class: &str, base: &str, mods: &[&str]) -> Item {
    let mods: String = mods
        .iter()
        .map(|m| format!("{{ Prefix Modifier \"X\" (Tier: 1) }}\n{m}\n"))
        .collect();
    let text = format!(
        "Item Class: {class}\nRarity: Rare\nGrim Thing\n{base}\n--------\nItem Level: 80\n--------\n{mods}"
    );
    item::parse(&text, db).expect("item")
}

fn unique(db: &Db, class: &str, name: &str, base: &str) -> Item {
    let text = format!(
        "Item Class: {class}\nRarity: Unique\n{name}\n{base}\n--------\nItem Level: 80\n--------\n\
         {{ Unique Modifier }}\n+20 to Strength\n"
    );
    item::parse(&text, db).expect("item")
}

fn guide() -> Guide {
    let slot = |id: &str, text: &str| json!({"inventory_id": id, "additional_text": text});
    let named = |id: &str, name: &str| json!({"inventory_id": id, "unique_name": name});
    let v = json!({"name": "G", "skills": [], "passives": [], "inventory_slots": [
        named("Ring1", "Blackheart"),
        slot("Ring2", "Ruby Ring\n1. +100 to maximum Life\n2. +40% to Fire Resistance\n\
            3. +40% to Cold Resistance\n4. +20 to Strength"),
        slot("BodyArmour1", "Soldier Cuirass\n1. +100 to maximum Life\n2. 80% increased Armour\n\
            3. Something the site has never heard of"),
        slot("Weapon1", "Siege Crossbow\n1. 100% increased Physical Damage"),
        named("Charm1", "Nascent Hope"),
    ]});
    Guide::parse(&v.to_string()).unwrap()
}

fn names() -> Names {
    let mut n = Names::default();
    for (base, class) in [("siege crossbow", "Crossbow"), ("rider bow", "Bow")] {
        n.kinds.insert(base.into(), class.into());
    }
    n
}

struct Player {
    db: Db,
    names: Names,
    guide: Guide,
    wardrobe: Wardrobe,
}

impl Player {
    fn new() -> Self {
        Self {
            db: dictionaries(Lang::En),
            names: names(),
            guide: guide(),
            wardrobe: Wardrobe::default(),
        }
    }

    fn ask(&self, it: &Item) -> Advice {
        wear::advise(it, &self.guide, &self.wardrobe, &self.names, &self.db).expect("advice")
    }

    fn wears(&mut self, place: &str, it: &Item) {
        self.wardrobe.worn.insert(place.into(), Shown::new(it));
    }

    fn ring(&self, mods: &[&str]) -> Item {
        rare(&self.db, "Rings", "Ruby Ring", mods)
    }
}

#[test]
fn a_ring_is_compared_with_the_worn_one() {
    let mut p = Player::new();
    let good = p.ring(&[
        "+90 to maximum Life",
        "+35% to Fire Resistance",
        "+38% to Cold Resistance",
    ]);
    let poor = p.ring(&["+80 to maximum Life", "+10 to Accuracy Rating"]);

    // Nobody knows what is worn yet: a close thing is only "maybe".
    let a = p.ask(&good);
    assert_eq!((a.answer, a.place.as_str()), (Answer::Maybe, "Ring2"));
    assert_eq!((a.have.len(), a.miss.len()), (3, 1));
    assert_eq!(a.worn, None);
    // The place of the unique ring must not get in the way.
    let a = p.ask(&poor);
    assert_eq!((a.answer, a.place.as_str()), (Answer::No, "Ring2"));
    assert_eq!(a.unique, None);

    p.wears("Ring2", &poor);
    assert_eq!(p.ask(&poor).answer, Answer::On);
    let a = p.ask(&good);
    assert_eq!(a.answer, Answer::Wear);
    assert_eq!(a.worn.unwrap().1, 1);
    assert!(a.lose.is_empty());

    p.wears("Ring2", &good);
    let a = p.ask(&poor);
    assert_eq!((a.answer, a.place.as_str()), (Answer::No, "Ring2"));
    assert_eq!(a.lose.len(), 2, "{:?}", a.lose);
    // A little more of the same is not worth it.
    let same = p.ring(&[
        "+95 to maximum Life",
        "+39% to Fire Resistance",
        "+38% to Cold Resistance",
    ]);
    assert_eq!(p.ask(&same).answer, Answer::No);
}

#[test]
fn small_numbers_do_not_count_as_a_wish_come_true() {
    let p = Player::new();
    let a = p.ask(&p.ring(&[
        "+10 to maximum Life",
        "+6% to Fire Resistance",
        "+7% to Cold Resistance",
        "+5 to Strength",
    ]));
    assert_eq!((a.answer, a.have.len()), (Answer::No, 0));
}

#[test]
fn the_named_unique_is_the_one_to_wear() {
    let mut p = Player::new();
    let named = unique(&p.db, "Rings", "Blackheart", "Iron Ring");
    let a = p.ask(&named);
    assert_eq!((a.answer, a.place.as_str()), (Answer::Wear, "Ring1"));
    assert_eq!(a.unique.as_deref(), Some("Blackheart"));
    p.wears("Ring1", &named);
    assert_eq!(p.ask(&named).answer, Answer::On);
    // A second one with other numbers is no news.
    let mut second = named.clone();
    second.mods[0].stat.as_mut().unwrap().value = Some(25.0);
    assert_eq!(p.ask(&second).answer, Answer::No);
    let other = unique(&p.db, "Rings", "Death Rush", "Iron Ring");
    assert_ne!(p.ask(&other).answer, Answer::Wear);

    // Charms have no place of their own, only the name counts.
    let charm = |name| unique(&p.db, "Charms", name, "Ruby Charm");
    assert_eq!(p.ask(&charm("Nascent Hope")).answer, Answer::Wear);
    let ask = |it: &Item| wear::advise(it, &p.guide, &p.wardrobe, &p.names, &p.db);
    assert_eq!(ask(&charm("Another One")), None);
}

#[test]
fn another_kind_of_weapon_is_not_for_this_build() {
    let p = Player::new();
    let mods = ["150% increased Physical Damage"];
    let a = p.ask(&rare(&p.db, "Crossbows", "Siege Crossbow", &mods));
    assert_eq!((a.answer, a.other_kind), (Answer::Maybe, false));
    let a = p.ask(&rare(&p.db, "Bows", "Rider Bow", &mods));
    assert_eq!((a.answer, a.other_kind), (Answer::No, true));
}

#[test]
fn unknown_wishes_and_silent_places_are_left_out() {
    let p = Player::new();
    let mods = ["+100 to maximum Life", "90% increased Armour"];
    let a = p.ask(&rare(&p.db, "Body Armours", "Soldier Cuirass", &mods));
    assert_eq!(a.answer, Answer::Maybe);
    assert_eq!((a.have.len(), a.miss.len()), (2, 0));
    let a = p.ask(&rare(&p.db, "Belts", "Ornate Belt", &mods[..1]));
    assert_eq!((a.answer, a.place.as_str()), (Answer::Silent, "Belt1"));
}

/// The guide speaks English, the game Russian.
#[test]
fn a_russian_item_is_compared_too() {
    let db = dictionaries(Lang::Ru);
    let text = fs::read_to_string("tests/fixtures/items_ru.txt").unwrap();
    let belt = text.split("\n\n").find(|t| t.contains("Пояса")).unwrap();
    let belt = item::parse(belt, &db).expect("item");
    let v = json!({"name": "G", "skills": [], "passives": [], "inventory_slots": [{
        "inventory_id": "Belt1", "additional_text": "Plate Belt\n1. +80 to maximum Mana\n\
            2. +41% to Fire Resistance\n3. +31% to Cold Resistance"}]});
    let mut n = Names::default();
    for (en, ru) in [
        ("+80 to maximum Mana", "# к максимуму маны"),
        ("+41% to Fire Resistance", "#% к сопротивлению огню"),
        ("+31% to Cold Resistance", "#% к сопротивлению холоду"),
    ] {
        let key = poe2_lite_overlay::text::parse_line(en).key;
        n.mods.insert(key, ru.into());
    }
    let g = Guide::parse(&v.to_string()).unwrap();
    let a = wear::advise(&belt, &g, &Wardrobe::default(), &n, &db).unwrap();
    assert_eq!((a.answer, a.have.len()), (Answer::Maybe, 2), "{a:?}");
    assert!(a.miss[0].contains("холоду"), "{:?}", a.miss);
}

#[test]
fn unidentified_things_get_no_advice() {
    let p = Player::new();
    let text = fs::read_to_string("tests/fixtures/items_en.txt").unwrap();
    let ring = text.split("\n\n").find(|t| t.contains("Unidentified"));
    let ring = item::parse(ring.unwrap(), &p.db).unwrap();
    assert!(wear::is_gear(&ring));
    assert_eq!(
        wear::advise(&ring, &p.guide, &p.wardrobe, &p.names, &p.db),
        None
    );
}
