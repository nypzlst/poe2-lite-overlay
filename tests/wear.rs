//! "Wear, sell or throw away" on made-up items and a made-up guide.
use std::cmp::Ordering;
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

    // Jewels have no place of their own, only the name counts.
    let ask = |it: &Item| wear::advise(it, &p.guide, &p.wardrobe, &p.names, &p.db);
    assert_eq!(ask(&unique(&p.db, "Jewels", "Another One", "Ruby")), None);
}

/// A magic item: its name is the base with a word before and after it.
fn magic(db: &Db, class: &str, name: &str, mods: &[&str]) -> Item {
    let mods: String = mods
        .iter()
        .map(|m| format!("{{ Prefix Modifier \"X\" (Tier: 1) }}\n{m}\n"))
        .collect();
    let text = format!(
        "Item Class: {class}\nRarity: Magic\n{name}\n--------\nItem Level: 80\n--------\n{mods}"
    );
    item::parse(&text, db).expect("item")
}

/// A guide with both flasks and three charms, the way the game saves them.
fn hung() -> Player {
    let mut p = Player::new();
    let slot = |id: &str, x: u32, text: &str| json!({"inventory_id": id, "slot_x": x, "additional_text": text});
    let named = |id: &str, x: u32, name: &str| json!({"inventory_id": id, "slot_x": x, "unique_name": name});
    let v = json!({"name": "G", "skills": [], "passives": [], "inventory_slots": [
        slot("Flask1", 0, "Transcendent Life Flask\n1. 56% increased Amount Recovered\n\
            2. 30% increased maximum Charges"),
        named("Flask1", 1, "Melting Maelstrom"),
        slot("Charm1", 0, "Thawing Charm\n1. 31% increased maximum Charges\n\
            2. Something the site has never heard of"),
        named("Charm1", 1, "Nascent Hope"),
        slot("Charm1", 2, "Stone Charm"),
    ]});
    p.guide = Guide::parse(&v.to_string()).unwrap();
    for (base, class) in [
        ("giant life flask", "LifeFlask"),
        ("transcendent life flask", "LifeFlask"),
        ("ultimate life flask", "LifeFlask"),
        ("ultimate mana flask", "ManaFlask"),
        ("thawing charm", "UtilityFlask"),
    ] {
        p.names.kinds.insert(base.into(), class.into());
    }
    p
}

#[test]
fn flasks_have_a_place_each() {
    let mut p = hung();
    let life = |p: &Player, name: &str, mods: &[&str]| magic(&p.db, "Life Flasks", name, mods);
    let (more, charges) = (
        "60% increased Amount Recovered",
        "30% increased maximum Charges",
    );
    let poor = life(&p, "Transcendent Life Flask of X", &[charges]);
    assert_eq!(poor.base, "Transcendent Life Flask");
    assert_eq!(wear::places(&poor), ["Flask1"]);
    let a = p.ask(&poor);
    assert_eq!(
        (a.answer, a.have.len(), a.miss.len()),
        (Answer::Maybe, 1, 1)
    );

    p.wears("Flask1", &poor);
    assert_eq!(p.ask(&poor).answer, Answer::On);
    let good = life(&p, "Y Transcendent Life Flask of X", &[more, charges]);
    let a = p.ask(&good);
    assert_eq!(
        (a.answer, a.worn.unwrap().1, a.base),
        (Answer::Wear, 1, None)
    );
    // Good modifiers do not save a flask for beginners.
    let weak = life(&p, "Y Giant Life Flask of X", &[more, charges]);
    let a = p.ask(&weak);
    assert_eq!((a.answer, a.base), (Answer::No, Some(Ordering::Less)));
    // The same modifiers on a better one are worth it, none at all are not.
    let a = p.ask(&life(&p, "Ultimate Life Flask of X", &[charges]));
    assert_eq!((a.answer, a.base), (Answer::Wear, Some(Ordering::Greater)));
    assert_eq!(
        p.ask(&life(&p, "Ultimate Life Flask", &[])).answer,
        Answer::No
    );

    // The other one is for mana, and the guide names it.
    let mana = magic(&p.db, "Mana Flasks", "Ultimate Mana Flask of X", &[charges]);
    assert_eq!(wear::places(&mana), ["Flask2"]);
    let a = p.ask(&mana);
    assert_eq!(a.answer, Answer::No);
    assert_eq!(a.unique.as_deref(), Some("Melting Maelstrom"));
    let named = unique(
        &p.db,
        "Mana Flasks",
        "Melting Maelstrom",
        "Ultimate Mana Flask",
    );
    assert_eq!(p.ask(&named).answer, Answer::Wear);
    p.wears("Flask2", &named);
    assert_eq!(p.ask(&named).answer, Answer::On);
    assert_eq!(p.ask(&poor).answer, Answer::On);
}

#[test]
fn charms_are_chosen_by_kind_and_hang_in_any_order() {
    let mut p = hung();
    let charm = |p: &Player, name: &str, mods: &[&str]| magic(&p.db, "Charms", name, mods);
    let thawing = charm(&p, "Thawing Charm of X", &["10% increased maximum Charges"]);
    let a = p.ask(&thawing);
    // What the site does not know is not asked for.
    assert_eq!(
        (a.answer, a.have.len(), a.miss.len()),
        (Answer::Maybe, 0, 1)
    );

    // Not in the guide: it says what is.
    let ruby = charm(&p, "Ruby Charm of X", &["31% increased maximum Charges"]);
    let a = p.ask(&ruby);
    assert_eq!(a.answer, Answer::No);
    assert_eq!(a.wanted, ["Thawing Charm", "«Nascent Hope»", "Stone Charm"]);
    p.wears("Charm3", &ruby);
    let a = p.ask(&ruby);
    assert_eq!((a.answer, a.wanted.len()), (Answer::On, 3));

    // Now it is known which one can make way.
    let a = p.ask(&thawing);
    assert_eq!(
        (a.answer, a.instead.as_deref()),
        (Answer::Wear, Some("Ruby Charm of X"))
    );
    let hope = unique(&p.db, "Charms", "Nascent Hope", "Ruby Charm");
    let a = p.ask(&hope);
    assert_eq!(
        (a.answer, a.unique.as_deref()),
        (Answer::Wear, Some("Nascent Hope"))
    );

    // The place on the belt does not matter.
    p.wears("Charm2", &thawing);
    assert_eq!(p.ask(&thawing).answer, Answer::On);
    let full = charm(&p, "Thawing Charm of Y", &["30% increased maximum Charges"]);
    let a = p.ask(&full);
    assert_eq!((a.answer, a.instead), (Answer::Wear, None));
    assert_eq!(a.worn, Some(("Thawing Charm of X".into(), 0)));
    p.wears("Charm2", &full);
    let a = p.ask(&thawing);
    assert_eq!((a.answer, a.lose.len()), (Answer::No, 1));
    // A second one of the same name is no news either.
    p.wears("Charm1", &hope);
    let mut second = hope.clone();
    second.mods[0].stat.as_mut().unwrap().value = Some(25.0);
    assert_eq!(p.ask(&second).answer, Answer::No);
    // One without modifiers, the guide gives only its kind.
    assert_eq!(
        p.ask(&charm(&p, "Stone Charm of X", &[])).answer,
        Answer::Wear
    );
}

/// Saved before flasks had a place: nothing the player has shown is lost.
#[test]
fn an_older_wardrobe_still_fits() {
    let p = Player::new();
    let ring = p.ring(&["+90 to maximum Life"]);
    let saved = serde_json::to_string(&Shown::new(&ring)).unwrap();
    assert!(!saved.contains("base"), "{saved}");
    assert_eq!(
        serde_json::from_str::<Shown>(&saved).unwrap(),
        Shown::new(&ring)
    );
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

#[test]
fn worn_items_in_unique_and_silent_slots_report_on() {
    let mut p = Player::new();
    // Ring1 wants a unique ("Blackheart"), Ring2 wants a rare. Wearing a rare
    // ring in Ring1 must still report Answer::On when inspecting that worn ring.
    let temp = rare(&p.db, "Rings", "Iron Ring", &["+20 to Strength"]);
    p.wears("Ring1", &temp);
    let a = p.ask(&temp);
    assert_eq!((a.answer, a.place.as_str()), (Answer::On, "Ring1"));

    // Belt1 is absent from the guide; wearing a belt there still reports Answer::On.
    let belt = rare(&p.db, "Belts", "Ornate Belt", &["+100 to maximum Life"]);
    p.wears("Belt1", &belt);
    let a = p.ask(&belt);
    assert_eq!((a.answer, a.place.as_str()), (Answer::On, "Belt1"));

    // A slot whose numbered guide mods are unrecognizable must not return Answer::Maybe.
    let v = json!({"name": "G", "skills": [], "passives": [], "inventory_slots": [{
        "inventory_id": "Belt1", "additional_text": "Ornate Belt\n1. Totally unknown shorthand mod"}]});
    let g = Guide::parse(&v.to_string()).unwrap();
    let other_belt = rare(&p.db, "Belts", "Ornate Belt", &["+100 to maximum Life"]);
    let a = wear::advise(&other_belt, &g, &Wardrobe::default(), &p.names, &p.db).unwrap();
    assert_eq!(a.answer, Answer::Silent);
}
