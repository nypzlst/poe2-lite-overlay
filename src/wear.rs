//! "Wear, sell or throw away": how close an item is to what the guide asks
//! for, next to the one the player wears. Whether it sells is told by the
//! price; this part knows only about the build.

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

/// What is left of an item the player has shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub title: String,
    /// `None` for anything but a unique.
    pub unique: Option<String>,
    /// Number of the stat on the trade site and its value.
    stats: Vec<(String, Option<f64>)>,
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
        Some(c) if c.starts_with("weapon.") => &["Weapon1", "Weapon2"],
        Some(c) if c.starts_with("armour.") => &["Offhand1", "Offhand2"],
        _ => &[],
    }
}

/// Something this feature has an opinion about.
pub fn is_gear(it: &Item) -> bool {
    !places(it).is_empty() || matches!(it.category, Some("jewel")) || is_small(it)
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

fn label(line: &str) -> String {
    text::without_ranges(line).replace('\n', " ")
}

/// `None` for things that are not worn.
pub fn advise(it: &Item, g: &Guide, w: &Wardrobe, n: &Names, db: &Db) -> Option<Advice> {
    if !is_gear(it) || it.unidentified {
        return None;
    }
    let this = Shown::new(it);
    let named = |s: &Wish| s.unique.as_ref().map(|u| n.unique(u));
    let is = |a: &str, b: &str| text::name_key(a) == text::name_key(b);
    let empty = Advice {
        answer: Answer::Silent,
        place: String::new(),
        unique: None,
        other_kind: false,
        have: vec![],
        miss: vec![],
        worn: None,
        lose: vec![],
    };
    // Flasks, charms and jewels have no fixed place: only names can match.
    if places(it).is_empty() {
        let hit = g.slots.iter().find(|s| {
            let u = named(s).zip(this.unique.as_ref());
            u.is_some_and(|(a, b)| is(&a, b))
        });
        return hit.map(|s| Advice {
            answer: Answer::Wear,
            place: s.slot.clone(),
            unique: named(s),
            ..empty
        });
    }
    let kind = |s: &Wish| {
        let class = n.kinds.get(&text::name_key(&s.base))?;
        category(class)
    };
    let mut all: Vec<(f64, Advice)> = vec![];
    for place in places(it) {
        let worn = w.worn.get(*place);
        let on = worn == Some(&this);
        for s in g.slots.iter().filter(|s| s.slot == *place) {
            let mut a = Advice {
                place: (*place).into(),
                ..empty.clone()
            };
            if let Some(u) = named(s) {
                let hit = this.unique.as_ref().is_some_and(|x| is(x, &u));
                let again = worn.is_some_and(|x| x.unique == this.unique);
                a.answer = match (on, hit) {
                    (true, _) => Answer::On,
                    (_, true) if !again => Answer::Wear,
                    _ => Answer::No,
                };
                a.worn = worn.map(|x| (x.title.clone(), 0));
                a.unique = Some(u);
                // Said only when no other place has anything to compare.
                all.push((if hit { 150.0 } else { -100.0 }, a));
                continue;
            }
            if s.mods.is_empty() {
                continue;
            }
            a.other_kind = kind(s).is_some_and(|k| it.category != Some(k));
            let mut lines: Vec<Line> = s
                .mods
                .iter()
                .map(|m| {
                    let own = n.modifier(m);
                    let stat = db.find(Kind::Explicit, it.category, &own);
                    Line {
                        text: label(&own),
                        value: stat.as_ref().and_then(|s| s.value),
                        ids: stat.map(|s| s.ids).unwrap_or_default(),
                    }
                })
                .collect();
            // What the site does not know cannot be found on an item.
            lines.retain(|l| !l.ids.is_empty());
            let of = |f: &dyn Fn(&Line) -> bool| -> Vec<String> {
                let l = lines.iter().filter(|l| f(l));
                l.map(|l| l.text.clone()).collect()
            };
            a.have = of(&|l| l.part(&this) >= 0.5);
            a.miss = of(&|l| l.part(&this) < 0.5);
            let score = sum(&lines, &this);
            let old = worn.map_or(0.0, |x| sum(&lines, x));
            if let Some(x) = worn.filter(|_| !on) {
                a.worn = Some((x.title.clone(), count(&lines, x)));
                a.lose = of(&|l| l.part(x) >= 0.5 && l.part(&this) < 0.5);
            }
            a.answer = if on {
                Answer::On
            } else if a.other_kind {
                Answer::No
            } else if worn.is_some() {
                if score - old >= GAIN {
                    Answer::Wear
                } else {
                    Answer::No
                }
            } else if score * 2.0 >= lines.len() as f64 {
                Answer::Maybe
            } else {
                Answer::No
            };
            let rank = match a.answer {
                Answer::On => 200.0,
                Answer::Wear => 100.0,
                Answer::Maybe => 50.0,
                _ => 0.0,
            };
            all.push((rank + score - old, a));
        }
    }
    let best = all.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
    Some(best.map_or_else(
        || Advice {
            place: places(it)[0].into(),
            ..empty
        },
        |b| b.1,
    ))
}
