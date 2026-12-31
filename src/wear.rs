//! "Wear, sell or throw away": how close an item is to what the guide asks
//! for, next to the one the player wears. Whether it sells is told by the
//! price; this part knows only about the build.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::guide::{Guide, Worn as Wish};
use crate::item::{Item, Rarity};
use crate::names::Names;
use crate::statdb::{Db, Kind};
use crate::store;
use crate::text;

const FILE: &str = "worn.json";
/// In modifiers of the guide: less is not worth changing clothes for.
const GAIN: f64 = 0.5;
/// Up to three charms hang side by side, in any order.
pub const CHARMS: [&str; 3] = ["Charm1", "Charm2", "Charm3"];
/// From the weakest flask to the best: a better one restores more, whatever
/// else is written on it.
const FLASKS: [&str; 9] = [
    "Lesser",
    "Medium",
    "Greater",
    "Grand",
    "Giant",
    "Colossal",
    "Gargantuan",
    "Transcendent",
    "Ultimate",
];

/// Key combat, defence, resistance and attribute totals kept for numeric
/// before/after comparisons against a worn item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub dps: f64,
    pub armour: f64,
    pub evasion: f64,
    pub es: f64,
    pub ward: f64,
    pub spirit: f64,
    pub life: f64,
    pub mana: f64,
    pub fire_res: f64,
    pub cold_res: f64,
    pub light_res: f64,
    pub chaos_res: f64,
    pub strength: f64,
    pub dexterity: f64,
    pub intelligence: f64,
}

impl Summary {
    pub fn is_empty(&self) -> bool {
        self.dps == 0.0
            && self.armour == 0.0
            && self.evasion == 0.0
            && self.es == 0.0
            && self.ward == 0.0
            && self.spirit == 0.0
            && self.life == 0.0
            && self.mana == 0.0
            && self.fire_res == 0.0
            && self.cold_res == 0.0
            && self.light_res == 0.0
            && self.chaos_res == 0.0
            && self.strength == 0.0
            && self.dexterity == 0.0
            && self.intelligence == 0.0
    }

    pub fn of(it: &Item) -> Self {
        let dps = it.total_dps().unwrap_or(0.0);
        let mut s = Self {
            dps,
            armour: it.armour.unwrap_or(0.0),
            evasion: it.evasion.unwrap_or(0.0),
            es: it.energy_shield.unwrap_or(0.0),
            ward: it.ward.unwrap_or(0.0),
            spirit: it.spirit.unwrap_or(0.0),
            ..Self::default()
        };
        for m in &it.mods {
            let parsed = text::parse_line(&m.text);
            let k = &parsed.key;
            if k.contains("приспешник")
                || k.contains("minion")
                || k.contains("bonded")
                || k.contains("враг")
                || k.contains("enemies")
                || k.contains("enemy")
                || k.contains("presence")
                || k.contains("присутстви")
                || k.contains("за каждые")
                || k.contains("за каждый")
                || k.contains(" per ")
                || k.starts_with("per ")
            {
                continue;
            }
            let Some(v) = m
                .stat
                .as_ref()
                .and_then(|st| st.value)
                .or_else(|| parsed.rolls.first().map(|r| r.value))
            else {
                continue;
            };
            if v == 0.0 {
                continue;
            }
            let flat = !k.contains('%');
            if flat && (k.contains("к максимуму здоровья") || k.contains("to maximum life"))
            {
                s.life += v;
            } else if flat && (k.contains("к максимуму маны") || k.contains("to maximum mana"))
            {
                s.mana += v;
            } else if flat
                && it.energy_shield.is_none()
                && (k.contains("к максимуму энергетического щита")
                    || k.contains("to maximum energy shield"))
            {
                s.es += v;
            } else if flat
                && it.armour.is_none()
                && (k.contains("к броне") || k.contains("to armour"))
            {
                s.armour += v;
            } else if flat
                && it.evasion.is_none()
                && (k.contains("к уклонению") || k.contains("to evasion rating"))
            {
                s.evasion += v;
            } else if flat
                && it.spirit.is_none()
                && (k.contains("к духу") || k.contains("to spirit"))
            {
                s.spirit += v;
            } else if (k.contains("сопротивлен") || k.contains("resistance"))
                && !k.contains("максимальн")
                && !k.contains("максимум")
                && !k.contains("maximum")
                && !k.contains("пробива")
                && !k.contains("penetrat")
                && !k.contains("снижа")
                && !k.contains("reduced")
                && !k.contains("порог")
            {
                if k.contains("всем стихиям") || k.contains("all elemental") {
                    s.fire_res += v;
                    s.cold_res += v;
                    s.light_res += v;
                } else {
                    if k.contains("огн") || k.contains("fire") {
                        s.fire_res += v;
                    }
                    if k.contains("холод") || k.contains("cold") {
                        s.cold_res += v;
                    }
                    if k.contains("молни") || k.contains("lightning") {
                        s.light_res += v;
                    }
                    if k.contains("хаос") || k.contains("chaos") {
                        s.chaos_res += v;
                    }
                }
            } else if flat && !k.contains("требован") && !k.contains("requirement") {
                if k.contains("ко всем характеристикам")
                    || k.contains("к характеристикам")
                    || k.contains("to all attributes")
                {
                    s.strength += v;
                    s.dexterity += v;
                    s.intelligence += v;
                } else {
                    if k.contains("к силе")
                        || k.contains("силе и")
                        || k.contains("и силе")
                        || k.contains("to strength")
                        || k.contains("strength and")
                        || k.contains("and strength")
                    {
                        s.strength += v;
                    }
                    if k.contains("к ловкости")
                        || k.contains("ловкости и")
                        || k.contains("и ловкости")
                        || k.contains("to dexterity")
                        || k.contains("dexterity and")
                        || k.contains("and dexterity")
                    {
                        s.dexterity += v;
                    }
                    if k.contains("к интеллекту")
                        || k.contains("интеллекту и")
                        || k.contains("и интеллекту")
                        || k.contains("to intelligence")
                        || k.contains("intelligence and")
                        || k.contains("and intelligence")
                    {
                        s.intelligence += v;
                    }
                }
            }
        }
        s
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub label: &'static str,
    pub diff: f64,
    pub suffix: &'static str,
    /// True for losses on resistances or attributes (can break cap/reqs).
    pub warn: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Comparison {
    Ready {
        worn_title: String,
        place: String,
        deltas: Vec<Delta>,
    },
    /// The worn item was saved before numeric summaries existed.
    NeedsResave { worn_title: String },
}

pub fn compare_summary(new: &Summary, old: &Summary) -> Vec<Delta> {
    let rows = [
        ("УВС", new.dps - old.dps, "", false),
        ("ЭЩ", new.es - old.es, "", false),
        ("Броня", new.armour - old.armour, "", false),
        ("Уклон.", new.evasion - old.evasion, "", false),
        ("Барьер", new.ward - old.ward, "", false),
        ("Дух", new.spirit - old.spirit, "", true),
        ("Здоровье", new.life - old.life, "", false),
        ("Мана", new.mana - old.mana, "", false),
        ("Огонь", new.fire_res - old.fire_res, "%", true),
        ("Холод", new.cold_res - old.cold_res, "%", true),
        ("Молния", new.light_res - old.light_res, "%", true),
        ("Хаос", new.chaos_res - old.chaos_res, "%", true),
        ("Сила", new.strength - old.strength, "", true),
        ("Ловк.", new.dexterity - old.dexterity, "", true),
        ("Инт.", new.intelligence - old.intelligence, "", true),
    ];
    rows.into_iter()
        .filter(|(_, d, _, _)| d.abs() >= 0.5)
        .map(|(label, diff, suffix, important)| Delta {
            label,
            diff,
            suffix,
            warn: important && diff < 0.0,
        })
        .collect()
}

/// What is left of an item the player has shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub title: String,
    /// `None` for anything but a unique.
    pub unique: Option<String>,
    /// Number of the stat on the trade site and its value.
    stats: Vec<(String, Option<f64>)>,
    /// Only for flasks and charms, where it matters more than modifiers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    /// Numeric combat/defence/resist/attribute totals for stat-delta display.
    /// `None` only for legacy `worn.json` entries saved before 1.5.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
}

impl Shown {
    pub fn new(it: &Item) -> Self {
        let title = it.name.as_ref().unwrap_or(&it.base).clone();
        // A line may stand for several stats with the same wording: any fits.
        let one = |m: &crate::item::Mod| {
            let s = m.stat.as_ref()?;
            let ids: Vec<&str> = s.ids.iter().map(|i| number(i)).collect();
            Some((ids.join(" "), s.value))
        };
        Self {
            unique: (it.rarity == Rarity::Unique).then(|| title.clone()),
            title,
            stats: it.mods.iter().filter_map(one).collect(),
            base: is_small(it).then(|| it.base.clone()),
            summary: Some(Summary::of(it)),
        }
    }

    /// Sum over all lines about this stat, or `None` if there are none.
    fn value(&self, ids: &[String]) -> Option<Option<f64>> {
        let about = |s: &str| s.split(' ').any(|i| ids.iter().any(|x| number(x) == i));
        let mut found = self.stats.iter().filter(|(s, _)| about(s)).peekable();
        found.peek()?;
        Some(found.map(|(_, v)| *v).sum())
    }
}

/// `explicit.stat_123` and `implicit.stat_123` are the same thing to wear.
fn number(id: &str) -> &str {
    id.split_once('.').map_or(id, |(_, n)| n)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wardrobe {
    pub worn: HashMap<String, Shown>,
}

impl Wardrobe {
    pub fn load() -> Self {
        store::load(FILE).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = store::save(FILE, self);
    }

    /// Compatible worn slots that currently hold a saved item.
    pub fn worn_places(&self, it: &Item) -> Vec<&'static str> {
        places(it)
            .iter()
            .copied()
            .filter(|p| self.worn.contains_key(*p))
            .collect()
    }

    /// True if `it` matches an item currently saved as worn in any compatible slot.
    pub fn is_worn(&self, it: &Item) -> bool {
        let slots = places(it);
        if slots.is_empty() {
            return false;
        }
        let this = Shown::new(it);
        slots
            .iter()
            .filter_map(|p| self.worn.get(*p))
            .any(|w| same_shown(w, &this))
    }

    /// Compares `it` numerically against what is currently worn in the same slot.
    /// Works even when no build guide is selected.
    pub fn compare(&self, it: &Item, preferred_place: Option<&str>) -> Option<Comparison> {
        if !is_gear(it) || it.unidentified || is_small(it) {
            return None;
        }
        let slots = places(it);
        if slots.is_empty() {
            return None;
        }
        let this = Shown::new(it);
        // Never compare an item with itself if already marked as worn.
        if slots
            .iter()
            .filter_map(|p| self.worn.get(*p))
            .any(|w| same_shown(w, &this))
        {
            return None;
        }
        let place = preferred_place
            .filter(|p| slots.contains(p) && self.worn.contains_key(*p))
            .or_else(|| slots.iter().copied().find(|p| self.worn.contains_key(*p)))?;
        let worn = self.worn.get(place)?;
        let Some(worn_summary) = &worn.summary else {
            return Some(Comparison::NeedsResave {
                worn_title: worn.title.clone(),
            });
        };
        let this_summary = this.summary.as_ref()?;
        let deltas = compare_summary(this_summary, worn_summary);
        Some(Comparison::Ready {
            worn_title: worn.title.clone(),
            place: place.to_owned(),
            deltas,
        })
    }
}

pub fn same_shown(a: &Shown, b: &Shown) -> bool {
    a.title == b.title && a.unique == b.unique && a.stats == b.stats && a.base == b.base
}

/// Places of the guide where such a thing can be worn.
pub fn places(it: &Item) -> &'static [&'static str] {
    match it.category {
        Some("armour.helmet") => &["Helm1"],
        Some("armour.chest") => &["BodyArmour1"],
        Some("armour.gloves") => &["Gloves1"],
        Some("armour.boots") => &["Boots1"],
        Some("accessory.amulet") => &["Amulet1"],
        Some("accessory.belt") => &["Belt1"],
        Some("accessory.ring") => &["Ring1", "Ring2", "Ring3"],
        Some("flask.life") => &["Flask1"],
        Some("flask.mana") => &["Flask2"],
        Some("flask.charm") => &CHARMS,
        Some(
            "weapon.sceptre" | "weapon.wand" | "weapon.spear" | "weapon.flail" | "weapon.claw"
            | "weapon.dagger" | "weapon.onesword" | "weapon.oneaxe" | "weapon.onemace",
        ) => &["Weapon1", "Offhand1", "Weapon2", "Offhand2"],
        Some(c) if c.starts_with("weapon.") => &["Weapon1", "Weapon2"],
        Some(c) if c.starts_with("armour.") => &["Offhand1", "Offhand2"],
        _ => &[],
    }
}

/// Something this feature has an opinion about.
pub fn is_gear(it: &Item) -> bool {
    !places(it).is_empty() || matches!(it.category, Some("jewel"))
}

fn is_small(it: &Item) -> bool {
    it.category.is_some_and(|c| c.starts_with("flask."))
}

/// Trade category of a class of the game's data.
fn category(class: &str) -> Option<&'static str> {
    Some(match class {
        "Staff" => "weapon.staff",
        "Warstaff" => "weapon.warstaff",
        "Wand" => "weapon.wand",
        "Sceptre" => "weapon.sceptre",
        "Bow" => "weapon.bow",
        "Crossbow" => "weapon.crossbow",
        "Spear" => "weapon.spear",
        "Flail" => "weapon.flail",
        "Claw" => "weapon.claw",
        "Dagger" => "weapon.dagger",
        "One Hand Sword" => "weapon.onesword",
        "One Hand Axe" => "weapon.oneaxe",
        "One Hand Mace" => "weapon.onemace",
        "Two Hand Sword" => "weapon.twosword",
        "Two Hand Axe" => "weapon.twoaxe",
        "Two Hand Mace" => "weapon.twomace",
        "Talisman" => "weapon.talisman",
        "TrapTool" => "weapon.trap",
        "Focus" => "armour.focus",
        "Buckler" => "armour.buckler",
        "Targe" => "armour.targe",
        "TowerShield" => "armour.towershield",
        "CrestShield" => "armour.crestshield",
        "Quiver" => "armour.quiver",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Better by the guide than what is worn, or the very thing it names.
    Wear,
    /// Close to the guide, but nobody knows what is worn there.
    Maybe,
    /// It is what is worn.
    On,
    No,
    /// The guide says nothing about this place.
    Silent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub answer: Answer,
    /// Place it was compared for.
    pub place: String,
    /// The guide has this unique there.
    pub unique: Option<String>,
    /// The guide has a weapon of another kind there.
    pub other_kind: bool,
    /// Wishes of the guide that come true and that do not.
    pub have: Vec<String>,
    pub miss: Vec<String>,
    /// What is worn there, and how many wishes it fulfils.
    pub worn: Option<(String, usize)>,
    /// Wishes the worn one fulfils and this one does not.
    pub lose: Vec<String>,
    /// A flask of a better or a worse kind than the worn one.
    pub base: Option<Ordering>,
    /// Charms of the guide, if this is none of them.
    pub wanted: Vec<String>,
    /// A worn charm the guide knows nothing about.
    pub instead: Option<String>,
}

/// One line of the guide in the words of the game.
struct Line {
    text: String,
    ids: Vec<String>,
    value: Option<f64>,
}

impl Line {
    /// How much of the wish comes true, 0 to 1.
    fn part(&self, s: &Shown) -> f64 {
        match (s.value(&self.ids), self.value) {
            (None, _) => 0.0,
            (Some(Some(v)), Some(want)) if want != 0.0 => (v / want).clamp(0.0, 1.0),
            (Some(_), _) => 1.0,
        }
    }
}

/// A wish counts as fulfilled from half of the value on.
fn count(lines: &[Line], s: &Shown) -> usize {
    lines.iter().filter(|l| l.part(s) >= 0.5).count()
}

fn sum(lines: &[Line], s: &Shown) -> f64 {
    lines.iter().map(|l| l.part(s)).sum()
}

/// What the guide asks for there, as far as the site knows it: the rest cannot
/// be found on an item.
fn lines(s: &Wish, it: &Item, n: &Names, db: &Db) -> Vec<Line> {
    let one = |m: &String| {
        let own = n.modifier(m);
        let stat = db.find(Kind::Explicit, it.category, &own)?;
        Some(Line {
            text: label(&own),
            value: stat.value,
            ids: stat.ids,
        })
    };
    let all = s.mods.iter().filter_map(one);
    all.filter(|l| !l.ids.is_empty()).collect()
}

fn pick(lines: &[Line], f: impl Fn(&Line) -> bool) -> Vec<String> {
    let some = lines.iter().filter(|l| f(l));
    some.map(|l| l.text.clone()).collect()
}

fn is(a: &str, b: &str) -> bool {
    text::name_key(a) == text::name_key(b)
}

fn named(s: &Wish, n: &Names) -> Option<String> {
    s.unique.as_ref().map(|u| n.unique(u))
}

/// Both flasks of the guide are in the same slot, life first.
fn flask(s: &Wish, n: &Names) -> &'static str {
    let kind = n.kinds.get(&text::name_key(&s.base));
    match (kind.map(String::as_str), s.cell) {
        (Some("LifeFlask"), _) => "flask.life",
        (Some("ManaFlask"), _) => "flask.mana",
        (_, 0) => "flask.life",
        _ => "flask.mana",
    }
}

fn grade(s: &Shown, n: &Names) -> Option<usize> {
    let base = s.base.as_ref()?;
    let same = |f: &str, kind| is(&n.base(&format!("{f} {kind} Flask")), base);
    let mut all = FLASKS.iter();
    all.position(|f| same(f, "Life") || same(f, "Mana"))
}

/// A charm is worn for what it does, so its kind comes first.
fn charm(it: &Item, g: &Guide, w: &Wardrobe, n: &Names, db: &Db) -> Advice {
    let this = &Shown::new(it);
    // Without modifiers the guide's parser takes the base for a note.
    let kind = |s: &Wish| {
        let b = if s.base.is_empty() { &s.note } else { &s.base };
        n.base(b)
    };
    let fits = |s: &Wish, x: &Shown| match (named(s, n), &x.unique, &x.base) {
        (Some(u), Some(x), _) => is(&u, x),
        (None, None, Some(b)) => is(&kind(s), b),
        _ => false,
    };
    let of_guide = |s: &&Wish| s.slot.starts_with("Charm");
    let wishes: Vec<&Wish> = g.slots.iter().filter(of_guide).collect();
    let worn: Vec<&Shown> = CHARMS.iter().filter_map(|p| w.worn.get(*p)).collect();
    let on = worn.iter().any(|w| same_shown(w, this));
    let mut a = Advice::about(CHARMS[0]);
    if wishes.is_empty() {
        if on {
            a.answer = Answer::On;
        }
        return a;
    }
    let Some(s) = wishes.iter().find(|s| fits(s, this)) else {
        let name = |s: &&Wish| named(s, n).map_or_else(|| kind(s), |u| format!("«{u}»"));
        a.answer = if on { Answer::On } else { Answer::No };
        a.wanted = wishes.iter().map(name).collect();
        return a;
    };
    a.unique = named(s, n);
    let lines = lines(s, it, n, db);
    a.have = pick(&lines, |l| l.part(this) >= 0.5);
    a.miss = pick(&lines, |l| l.part(this) < 0.5);
    let same = worn.iter().find(|x| fits(s, x));
    if let Some(x) = same.filter(|_| !on) {
        a.worn = Some((x.title.clone(), count(&lines, x)));
        a.lose = pick(&lines, |l| l.part(x) >= 0.5 && l.part(this) < 0.5);
    }
    a.answer = match same {
        _ if on => Answer::On,
        Some(x) if sum(&lines, this) - sum(&lines, x) >= GAIN => Answer::Wear,
        Some(_) => Answer::No,
        None if worn.is_empty() && a.unique.is_none() => Answer::Maybe,
        None => {
            let odd = worn.iter().find(|x| !wishes.iter().any(|s| fits(s, x)));
            a.instead = odd.map(|x| x.title.clone());
            Answer::Wear
        }
    };
    a
}

impl Advice {
    /// Nothing is known about this place yet.
    fn about(place: &str) -> Self {
        Self {
            answer: Answer::Silent,
            place: place.into(),
            unique: None,
            other_kind: false,
            have: vec![],
            miss: vec![],
            worn: None,
            lose: vec![],
            base: None,
            wanted: vec![],
            instead: None,
        }
    }
}

fn label(line: &str) -> String {
    text::without_ranges(line).replace('\n', " ")
}

/// `None` for things that are not worn.
pub fn advise(it: &Item, g: &Guide, w: &Wardrobe, n: &Names, db: &Db) -> Option<Advice> {
    if !is_gear(it) || it.unidentified {
        return None;
    }
    let this = Shown::new(it);
    if it.category == Some("flask.charm") {
        return Some(charm(it, g, w, n, db));
    }
    let hit = |s: &Wish| {
        let u = named(s, n).zip(this.unique.as_ref());
        u.is_some_and(|(a, b)| is(&a, b))
    };
    // Jewels have no fixed place: only names can match.
    if places(it).is_empty() {
        return g.slots.iter().find(|s| hit(s)).map(|s| Advice {
            answer: Answer::Wear,
            unique: named(s, n),
            ..Advice::about(&s.slot)
        });
    }
    let about = |s: &Wish, place: &str| {
        if is_small(it) {
            s.slot == "Flask1" && (hit(s) || it.category == Some(flask(s, n)))
        } else {
            s.slot == place
        }
    };
    let kind = |s: &Wish| {
        let class = n.kinds.get(&text::name_key(&s.base))?;
        category(class)
    };
    let mut all: Vec<(f64, Advice)> = vec![];
    for place in places(it) {
        let worn = w.worn.get(*place);
        let on = worn.is_some_and(|x| same_shown(x, &this));
        let mut matched_place = false;
        for s in g.slots.iter().filter(|s| about(s, place)) {
            let mut a = Advice::about(place);
            if let Some(u) = named(s, n) {
                matched_place = true;
                let hit = hit(s);
                let again = worn.is_some_and(|x| x.unique == this.unique);
                a.answer = match (on, hit) {
                    (true, _) => Answer::On,
                    (_, true) if !again => Answer::Wear,
                    _ => Answer::No,
                };
                a.worn = worn.map(|x| (x.title.clone(), 0));
                a.unique = Some(u);
                // Worn items always win; otherwise said only when no other
                // place has anything to compare.
                let rank = if on {
                    200.0
                } else if hit {
                    150.0
                } else {
                    -100.0
                };
                all.push((rank, a));
                continue;
            }
            if s.mods.is_empty() {
                continue;
            }
            matched_place = true;
            a.other_kind = kind(s).is_some_and(|k| it.category != Some(k));
            let lines = lines(s, it, n, db);
            a.have = pick(&lines, |l| l.part(&this) >= 0.5);
            a.miss = pick(&lines, |l| l.part(&this) < 0.5);
            let score = sum(&lines, &this);
            let old = worn.map_or(0.0, |x| sum(&lines, x));
            if let Some(x) = worn.filter(|_| !on) {
                a.worn = Some((x.title.clone(), count(&lines, x)));
                a.lose = pick(&lines, |l| l.part(x) >= 0.5 && l.part(&this) < 0.5);
                let grades = grade(&this, n).zip(grade(x, n));
                a.base = grades.map(|(a, b)| a.cmp(&b)).filter(|o| o.is_ne());
            }
            a.answer = if on {
                Answer::On
            } else if a.other_kind {
                Answer::No
            } else if lines.is_empty() {
                Answer::Silent
            } else if worn.is_some() {
                let better = match a.base {
                    Some(Ordering::Less) => false,
                    Some(Ordering::Greater) => score - old > -GAIN,
                    _ => score - old >= GAIN,
                };
                if better { Answer::Wear } else { Answer::No }
            } else if score * 2.0 >= lines.len() as f64 {
                Answer::Maybe
            } else {
                Answer::No
            };
            let rank = match a.answer {
                Answer::On => 200.0,
                Answer::Wear => 100.0,
                Answer::Maybe => 50.0,
                Answer::No => 0.0,
                Answer::Silent => -50.0,
            };
            all.push((rank + score - old, a));
        }
        if on && !matched_place {
            all.push((
                200.0,
                Advice {
                    answer: Answer::On,
                    ..Advice::about(place)
                },
            ));
        }
    }
    let best = all.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
    Some(best.map_or_else(|| Advice::about(places(it)[0]), |b| b.1))
}

/// Ready-to-open trade query built from one gear slot of the build guide.
#[derive(Clone, Debug)]
pub struct GuideOffer {
    pub slot: String,
    pub title: String,
    pub subtitle: String,
    pub body: Value,
}

fn slot_category(s: &Wish, n: &Names) -> Option<&'static str> {
    match s.slot.as_str() {
        "Helm1" => Some("armour.helmet"),
        "BodyArmour1" => Some("armour.chest"),
        "Gloves1" => Some("armour.gloves"),
        "Boots1" => Some("armour.boots"),
        "Amulet1" => Some("accessory.amulet"),
        "Belt1" => Some("accessory.belt"),
        "Ring1" | "Ring2" | "Ring3" => Some("accessory.ring"),
        "Flask1" | "Flask2" => Some(flask(s, n)),
        slot if slot.starts_with("Charm") => Some("flask.charm"),
        slot if slot.starts_with("Jewel") => Some("jewel"),
        "Weapon1" | "Weapon2" | "Offhand1" | "Offhand2" => {
            let class = n.kinds.get(&text::name_key(&s.base))?;
            category(class)
        }
        _ => None,
    }
}

/// Turns each configured gear slot in the build guide into a trade-site query
/// ready to open in the browser (`?q=...`), using a `count` group for rare
/// slots so searches actually find affordable upgrades.
pub fn guide_offers(
    g: &Guide,
    status: &str,
    max_price: Option<(f64, &str)>,
    n: &Names,
    db: &Db,
) -> Vec<GuideOffer> {
    let mut out = vec![];
    for s in &g.slots {
        let cat = slot_category(s, n);
        let mut groups: Map<String, Value> = Map::new();
        let mut put = |group: &str, id: &str, v: Value| {
            groups
                .entry(group)
                .or_insert_with(|| json!({"filters": {}}))["filters"][id] = v;
        };
        if let Some((max, cur)) = max_price
            && max > 0.0
        {
            put("trade_filters", "price", json!({"option": cur, "max": max}));
        }
        if let Some(u) = named(s, n) {
            put("type_filters", "rarity", json!({"option": "unique"}));
            let q = json!({
                "status": {"option": status},
                "name": u,
                "stats": [{"type": "and", "filters": []}],
                "filters": groups,
            });
            out.push(GuideOffer {
                slot: s.slot.clone(),
                title: u,
                subtitle: "Уникальный предмет".into(),
                body: json!({"query": q, "sort": {"price": "asc"}}),
            });
            continue;
        }
        if s.mods.is_empty() {
            continue;
        }
        let mut stat_filters = vec![];
        let mut seen_ids = vec![];
        let mut preview = vec![];
        for m in &s.mods {
            let own = n.modifier(m);
            let Some(stat) = db.find(Kind::Explicit, cat, &own) else {
                continue;
            };
            let Some(id) = stat.ids.first() else {
                continue;
            };
            if seen_ids.contains(id) {
                continue;
            }
            seen_ids.push(id.clone());
            let val = match stat.value {
                Some(v) if v > 0.0 => json!({"min": crate::query::relaxed(v, 70)}),
                Some(v) if v < 0.0 => json!({"max": crate::query::relaxed(v, 70)}),
                _ => json!({}),
            };
            stat_filters.push(json!({"id": id, "value": val}));
            if preview.len() < 3 {
                preview.push(label(&own));
            }
        }
        if stat_filters.is_empty() && cat.is_none() {
            continue;
        }
        if let Some(c) = cat {
            put("type_filters", "category", json!({"option": c}));
        }
        put("type_filters", "rarity", json!({"option": "nonunique"}));
        let mut stats = vec![];
        let count_min = if stat_filters.is_empty() {
            stats.push(json!({"type": "and", "filters": []}));
            0
        } else {
            let min = stat_filters.len().clamp(1, 3);
            stats.push(json!({
                "type": "count",
                "value": {"min": min},
                "filters": stat_filters,
            }));
            min
        };
        let q = json!({
            "status": {"option": status},
            "stats": stats,
            "filters": groups,
        });
        let title = if !s.base.is_empty() {
            n.base(&s.base)
        } else {
            crate::guide::slot_name(&s.slot).to_owned()
        };
        let subtitle = if count_min > 0 {
            format!(
                "от {count_min} из {} свойств: {}",
                seen_ids.len(),
                preview.join(", ")
            )
        } else {
            "По категории".into()
        };
        out.push(GuideOffer {
            slot: s.slot.clone(),
            title,
            subtitle,
            body: json!({"query": q, "sort": {"price": "asc"}}),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Mod;
    use crate::statdb::StatMatch;

    fn mk_mod(text: &str, value: f64) -> Mod {
        Mod {
            kind: Kind::Explicit,
            affix: None,
            tier: None,
            text: text.into(),
            stat: Some(StatMatch {
                ids: vec!["explicit.x".into()],
                value: Some(value),
                range: None,
            }),
        }
    }

    #[test]
    fn summary_and_deltas_detect_resists_and_attribute_losses() {
        let old = Item {
            category: Some("armour.chest"),
            rarity: Rarity::Rare,
            base: "Vaal Regalia".into(),
            energy_shield: Some(600.0),
            mods: vec![
                mk_mod("+40% к сопротивлению огню", 40.0),
                mk_mod("+15% к сопротивлению всем стихиям", 15.0),
                mk_mod("+28 к силе", 28.0),
                mk_mod("+20 к интеллекту", 20.0),
                mk_mod("Приспешники имеют +25% к сопротивлению всем стихиям", 25.0),
            ],
            ..Item::default()
        };
        let new = Item {
            category: Some("armour.chest"),
            rarity: Rarity::Rare,
            base: "Vaal Regalia".into(),
            energy_shield: Some(850.0),
            mods: vec![
                mk_mod("+30% к сопротивлению огню", 30.0),
                mk_mod("+35 к интеллекту", 35.0),
            ],
            ..Item::default()
        };
        let mut w = Wardrobe::default();
        w.worn.insert("BodyArmour1".into(), Shown::new(&old));
        let Some(Comparison::Ready { deltas, .. }) = w.compare(&new, Some("BodyArmour1")) else {
            panic!("expected ready comparison");
        };
        let find = |l: &str| deltas.iter().find(|d| d.label == l).cloned();
        assert_eq!(find("ЭЩ").unwrap().diff, 250.0);
        let fire = find("Огонь").unwrap();
        assert_eq!(fire.diff, -25.0);
        assert!(fire.warn);
        let str_d = find("Сила").unwrap();
        assert_eq!(str_d.diff, -28.0);
        assert!(str_d.warn);
        assert_eq!(find("Инт.").unwrap().diff, 15.0);
        // Same item against itself returns None, and is_worn recognizes it.
        assert!(w.compare(&old, Some("BodyArmour1")).is_none());
        assert!(w.is_worn(&old));
        assert!(!w.is_worn(&new));
    }

    #[test]
    fn summary_parses_russian_dual_attributes_accessories_and_excludes_debuffs() {
        let ring = Item {
            category: Some("accessory.ring"),
            rarity: Rarity::Rare,
            base: "Кольцо с аметистом".into(),
            mods: vec![
                mk_mod("+14 к силе и ловкости", 14.0),
                mk_mod("+12 к ловкости и интеллекту", 12.0),
                mk_mod("+45 к максимуму энергетического щита", 45.0),
                mk_mod("+2% к максимуму сопротивления огню", 2.0),
                mk_mod("Урон пробивает 10% сопротивления молнии", 10.0),
                mk_mod(
                    "Враги в вашем присутствии имеют -15% к сопротивлению холоду",
                    -15.0,
                ),
                mk_mod("1% увеличение урона за каждые 10 ловкости", 1.0),
            ],
            ..Item::default()
        };
        let s = Summary::of(&ring);
        assert_eq!(s.strength, 14.0);
        assert_eq!(s.dexterity, 26.0);
        assert_eq!(s.intelligence, 12.0);
        assert_eq!(s.es, 45.0);
        assert_eq!(s.fire_res, 0.0);
        assert_eq!(s.cold_res, 0.0);
        assert_eq!(s.light_res, 0.0);
    }

    #[test]
    fn empty_summary_caster_item_does_not_loop_needs_resave() {
        let wand = Item {
            category: Some("weapon.wand"),
            rarity: Rarity::Rare,
            base: "Siphoning Wand".into(),
            mods: vec![mk_mod("+4 to Level of all Spell Skills", 4.0)],
            ..Item::default()
        };
        let other = Item {
            category: Some("weapon.wand"),
            rarity: Rarity::Rare,
            base: "Siphoning Wand".into(),
            mods: vec![mk_mod("+5 to Level of all Spell Skills", 5.0)],
            ..Item::default()
        };
        let mut w = Wardrobe::default();
        w.worn.insert("Weapon1".into(), Shown::new(&wand));
        // Round-trip through JSON to ensure `Some(Summary::default())` persists.
        let json = serde_json::to_string(&w).unwrap();
        let loaded: Wardrobe = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            loaded.compare(&other, Some("Weapon1")),
            Some(Comparison::Ready { deltas, .. }) if deltas.is_empty()
        ));
        // Legacy JSON without `summary` field still reports NeedsResave.
        let legacy: Wardrobe = serde_json::from_str(
            r#"{"worn":{"Weapon1":{"title":"Old Wand","unique":null,"stats":[]}}}"#,
        )
        .unwrap();
        assert!(matches!(
            legacy.compare(&other, Some("Weapon1")),
            Some(Comparison::NeedsResave { .. })
        ));
    }

    #[test]
    fn guide_offers_sets_soft_minimums_nonunique_and_ring3() {
        let g = Guide {
            slots: vec![crate::guide::Worn {
                slot: "Ring3".into(),
                base: "Ruby Ring".into(),
                mods: vec!["+100 to maximum Life".into()],
                ..crate::guide::Worn::default()
            }],
            ..Guide::default()
        };
        let n = crate::names::tests::sample();
        let db = Db::new(
            crate::statdb::Groups {
                result: vec![crate::statdb::Group {
                    id: "explicit".into(),
                    entries: vec![crate::statdb::RawStat {
                        id: "explicit.life".into(),
                        text: "# к максимуму здоровья".into(),
                    }],
                }],
            },
            crate::statdb::Groups { result: vec![] },
            crate::statdb::Groups { result: vec![] },
        );
        let offers = guide_offers(&g, "securable", None, &n, &db);
        assert_eq!(offers.len(), 1);
        let q = &offers[0].body["query"];
        assert_eq!(
            q["filters"]["type_filters"]["filters"]["category"]["option"],
            "accessory.ring"
        );
        assert_eq!(
            q["filters"]["type_filters"]["filters"]["rarity"]["option"],
            "nonunique"
        );
        assert_eq!(q["stats"][0]["filters"][0]["value"]["min"], 70.0);
    }
}
