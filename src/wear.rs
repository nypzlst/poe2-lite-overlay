//! "Wear, sell or throw away": how close an item is to what the guide asks
//! for, next to the one the player wears. Whether it sells is told by the
//! price; this part knows only about the build.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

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
        Some("accessory.ring") => &["Ring1", "Ring2"],
        Some("flask.life") => &["Flask1"],
        Some("flask.mana") => &["Flask2"],
        Some("flask.charm") => &CHARMS,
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
    let on = worn.contains(&this);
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
        let on = worn == Some(&this);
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
