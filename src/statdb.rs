//! Dictionaries published by the trade site: stats, base types and currency.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::lang::Lang;
use crate::text::{self, Line, Roll};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Explicit,
    Implicit,
    Fractured,
    Desecrated,
    Crafted,
    Enchant,
    Rune,
    Sanctum,
    Skill,
}

impl Kind {
    fn from_group(id: &str) -> Option<Self> {
        Some(match id {
            "explicit" => Self::Explicit,
            "implicit" => Self::Implicit,
            "fractured" => Self::Fractured,
            "desecrated" => Self::Desecrated,
            "crafted" => Self::Crafted,
            "enchant" => Self::Enchant,
            "rune" => Self::Rune,
            "sanctum" => Self::Sanctum,
            "skill" => Self::Skill,
            _ => return None,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Groups<T> {
    pub result: Vec<Group<T>>,
}

#[derive(Serialize, Deserialize)]
pub struct Group<T> {
    pub id: String,
    pub entries: Vec<T>,
}

#[derive(Serialize, Deserialize)]
pub struct RawStat {
    pub id: String,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
pub struct RawItem {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct RawStatic {
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

struct Stat {
    id: String,
    kind: Kind,
    key: String,
    note: Option<&'static str>,
    /// `None` for a placeholder, `Some` for a number that is part of the text.
    slots: Vec<Option<f64>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatMatch {
    /// Usually one id; several when the site has identically worded stats.
    pub ids: Vec<String>,
    pub value: Option<f64>,
    pub range: Option<(f64, f64)>,
}

#[derive(Default)]
pub struct Db {
    pub lang: Lang,
    stats: Vec<Stat>,
    stat_texts: HashMap<String, String>,
    by_key: HashMap<String, Vec<u32>>,
    by_stem: HashMap<String, Vec<u32>>,
    /// Base type (lower-case) -> (shown name, item group).
    bases: HashMap<String, (String, String)>,
    /// Currency name (lower-case) -> trade id.
    currency: HashMap<String, String>,
    currency_names: HashMap<String, String>,
    icons: HashMap<String, String>,
    /// Path of a picture and the stacks drawn with it.
    pictures: Vec<(String, Vec<String>)>,
}

/// Words that flip the sign of a stat: the site stores only one form.
const OPPOSITES: [(&str, &str); 6] = [
    (" reduced ", " increased "),
    (" less ", " more "),
    ("уменьшение", "увеличение"),
    ("снижение", "повышение"),
    ("понижение", "повышение"),
    ("меньше", "больше"),
];

impl Db {
    pub fn new(stats: Groups<RawStat>, items: Groups<RawItem>, stat: Groups<RawStatic>) -> Self {
        let mut db = Self::default();
        for g in stats.result {
            let Some(kind) = Kind::from_group(&g.id) else {
                continue;
            };
            for e in g.entries {
                let (body, note) = text::split_note(&e.text);
                let slots = slots(body);
                let key = text::parse_line(body).key;
                let n = db.stats.len() as u32;
                db.by_stem.entry(text::stem(&key)).or_default().push(n);
                db.by_key.entry(key.clone()).or_default().push(n);
                db.stat_texts
                    .entry(e.id.clone())
                    .or_insert_with(|| e.text.clone());
                db.stats.push(Stat {
                    id: e.id,
                    kind,
                    key,
                    note,
                    slots,
                });
            }
        }
        for g in items.result {
            for e in g.entries {
                if let Some(b) = e.base {
                    db.bases
                        .entry(text::name_key(&b))
                        .or_insert((b, g.id.clone()));
                }
            }
        }
        let mut places: HashMap<String, usize> = HashMap::new();
        for g in &stat.result {
            // They have no number on them, and the level of an uncut gem does
            // not show: known only not to be taken for something else.
            let stacks = !matches!(g.id.as_str(), "Waystones" | "UncutGems");
            for e in &g.entries {
                let Some(path) = &e.image else { continue };
                let n = *places.entry(path.clone()).or_insert_with(|| {
                    db.pictures.push((path.clone(), vec![]));
                    db.pictures.len() - 1
                });
                if stacks {
                    db.pictures[n].1.push(e.id.clone());
                }
            }
        }
        for e in stat.result.into_iter().flat_map(|g| g.entries) {
            if !e.text.is_empty() && e.id != "sep" {
                db.currency
                    .entry(text::name_key(&e.text))
                    .or_insert(e.id.clone());
                if let Some(i) = e.image {
                    db.icons.entry(e.id.clone()).or_insert(i);
                }
                db.currency_names.entry(e.id).or_insert(e.text);
            }
        }
        db
    }

    pub fn is_empty(&self) -> bool {
        self.stats.is_empty()
    }

    pub fn currency_id(&self, name: &str) -> Option<&str> {
        self.currency.get(&text::name_key(name)).map(String::as_str)
    }

    pub fn currency_name(&self, id: &str) -> Option<&str> {
        self.currency_names.get(id).map(String::as_str)
    }

    /// Raw trade template text for a stat id in this database's language.
    pub fn stat_text(&self, id: &str) -> Option<&str> {
        self.stat_texts.get(id).map(String::as_str)
    }

    /// What to tell apart in the stash.
    pub fn pictures(&self) -> Vec<(String, Vec<String>)> {
        self.pictures.clone()
    }

    /// Path of the icon on the game's CDN.
    pub fn icon(&self, id: &str) -> Option<&str> {
        self.icons.get(id).map(String::as_str)
    }

    /// Exact base type, or the longest one contained in a magic item's name.
    pub fn base(&self, name: &str) -> Option<(&str, &str)> {
        let key = text::name_key(name);
        if let Some((b, g)) = self.bases.get(&key) {
            return Some((b, g));
        }
        let words: Vec<&str> = key.split(' ').collect();
        for len in (1..words.len()).rev() {
            for w in words.windows(len) {
                if let Some((b, g)) = self.bases.get(&w.join(" ")) {
                    return Some((b, g));
                }
            }
        }
        None
    }

    /// Finds the trade stat for one modifier (one or several lines of text).
    pub fn find(&self, kind: Kind, category: Option<&str>, text: &str) -> Option<StatMatch> {
        let line = text::parse_line(text);
        // The wider "explicit" pool is what buyers compare against; special
        // kinds are only used when the stat has no explicit twin. Relics are
        // the exception: their explicit lines belong to `sanctum.*` first.
        let kinds: &[Kind] = match kind {
            Kind::Explicit if category == Some("sanctum.relic") => &[Kind::Sanctum, Kind::Explicit],
            Kind::Fractured => &[Kind::Explicit, Kind::Fractured],
            Kind::Desecrated => &[Kind::Explicit, Kind::Desecrated],
            Kind::Crafted => &[Kind::Explicit, Kind::Crafted],
            Kind::Explicit => &[Kind::Explicit, Kind::Desecrated, Kind::Sanctum, Kind::Skill],
            Kind::Implicit => &[Kind::Implicit, Kind::Skill],
            Kind::Enchant => &[Kind::Enchant],
            Kind::Rune => &[Kind::Rune],
            Kind::Sanctum => &[Kind::Sanctum],
            Kind::Skill => &[Kind::Skill],
        };
        for &k in kinds {
            if let Some(m) = self.find_exact(k, category, &line, 1.0) {
                return Some(m);
            }
        }
        for &k in kinds {
            for (from, to) in OPPOSITES {
                for (from, to) in [(from, to), (to, from)] {
                    if line.key.contains(from) {
                        let l = Line {
                            key: line.key.replace(from, to),
                            rolls: line.rolls.clone(),
                        };
                        if let Some(m) = self.find_exact(k, category, &l, -1.0) {
                            return Some(m);
                        }
                    }
                }
            }
        }
        kinds
            .iter()
            .find_map(|&k| self.find_similar(k, category, &line))
    }

    fn find_exact(&self, k: Kind, cat: Option<&str>, l: &Line, sign: f64) -> Option<StatMatch> {
        let found = self.by_key.get(&l.key)?;
        self.pick(found.iter().copied(), k, cat, l, sign)
    }

    fn find_similar(&self, k: Kind, cat: Option<&str>, l: &Line) -> Option<StatMatch> {
        let found = self.by_stem.get(&text::stem(&l.key))?;
        let ranked: Vec<_> = found
            .iter()
            .copied()
            .filter(|&n| {
                let s = &self.stats[n as usize];
                s.kind == k && constants_agree(&s.slots, &l.rolls)
            })
            .map(|n| (text::distance(&self.stats[n as usize].key, &l.key), n))
            .collect();
        let best = ranked.iter().map(|&(d, _)| d).min()?;
        if best * 5 > l.key.chars().count() {
            return None;
        }
        self.pick(
            ranked
                .into_iter()
                .filter(|&(d, _)| d == best)
                .map(|(_, n)| n),
            k,
            cat,
            l,
            1.0,
        )
    }

    fn pick(
        &self,
        found: impl Iterator<Item = u32>,
        kind: Kind,
        cat: Option<&str>,
        line: &Line,
        sign: f64,
    ) -> Option<StatMatch> {
        let fits: Vec<&Stat> = found
            .map(|n| &self.stats[n as usize])
            .filter(|s| s.kind == kind && constants_agree(&s.slots, &line.rolls))
            .collect();
        let best = fits.iter().map(|s| note_rank(s, cat)).min()?;
        let fits: Vec<&Stat> = fits
            .into_iter()
            .filter(|s| note_rank(s, cat) == best)
            .collect();
        let (value, range) = combine(&fits[0].slots, &line.rolls, sign);
        Some(StatMatch {
            ids: fits.iter().map(|s| s.id.clone()).collect(),
            value,
            range,
        })
    }
}

/// Which numbers of a site text are placeholders and which are literal.
fn slots(body: &str) -> Vec<Option<f64>> {
    // `#` is swapped for an improbable number so both keep their order.
    const MARK: f64 = 987_654_321.0;
    let body = body.replace(text::ONE_MORE.0, "# additional ");
    text::parse_line(&body.replace("+#", "#").replace('#', "987654321"))
        .rolls
        .iter()
        .map(|r| (r.value.abs() != MARK).then_some(r.value))
        .collect()
}

fn constants_agree(slots: &[Option<f64>], rolls: &[Roll]) -> bool {
    slots.len() == rolls.len()
        && slots
            .iter()
            .zip(rolls)
            .all(|(s, r)| s.is_none_or(|v| (v - r.value).abs() < 1e-6))
}

/// "from # to #" stats are searched by their average on the trade site.
fn combine(slots: &[Option<f64>], rolls: &[Roll], sign: f64) -> (Option<f64>, Option<(f64, f64)>) {
    let r: Vec<&Roll> = slots
        .iter()
        .zip(rolls)
        .filter(|(s, _)| s.is_none())
        .map(|(_, r)| r)
        .collect();
    if r.is_empty() {
        return (None, None);
    }
    let n = r.len() as f64;
    let value = sign * r.iter().map(|r| r.value).sum::<f64>() / n;
    let range = r
        .iter()
        .map(|r| r.range)
        .collect::<Option<Vec<_>>>()
        .map(|v| {
            let a = sign * v.iter().map(|x| x.0).sum::<f64>() / n;
            let b = sign * v.iter().map(|x| x.1).sum::<f64>() / n;
            (a.min(b), a.max(b))
        });
    (Some(value), range)
}

/// Lower is better. Tells local stats from global ones by item category.
fn note_rank(s: &Stat, cat: Option<&str>) -> u8 {
    let cat = cat.unwrap_or("");
    let armour = cat.starts_with("armour.") && cat != "armour.quiver";
    let weapon = cat.starts_with("weapon.");
    let is = |words: &[&str]| words.iter().any(|w| s.key.contains(w));
    let fits = match s.note {
        None => return 1,
        Some("Local") => {
            (armour
                && is(&[
                    "броне",
                    "брони",
                    "уклонени",
                    "энергетическ",
                    "барьер",
                    "блока",
                    "armour",
                    "evasion",
                    "energy shield",
                    "ward",
                    "block",
                ]))
                || (weapon
                    && is(&[
                        "меткост",
                        "скорости атаки",
                        "крит",
                        "перезарядк",
                        "добивание",
                        "accuracy",
                        "attack speed",
                        "critical",
                        "reload",
                        "culling",
                    ]))
        }
        Some("Armour") => armour,
        Some("Weapons") => weapon,
        Some("Jewellery") => cat.starts_with("accessory."),
        Some("Jewel") => cat == "jewel",
        Some("Charm") => cat == "flask.charm",
        Some("Flask") => cat.starts_with("flask.") && cat != "flask.charm",
        Some(_) => return 1,
    };
    if fits { 0 } else { 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flask_note_does_not_match_charms() {
        let mk = |note| Stat {
            id: "x".into(),
            kind: Kind::Explicit,
            key: "#% increased charges gained".into(),
            slots: vec![None],
            note,
        };
        assert_eq!(note_rank(&mk(Some("Flask")), Some("flask.life")), 0);
        assert_eq!(note_rank(&mk(Some("Flask")), Some("flask.charm")), 2);
        assert_eq!(note_rank(&mk(Some("Charm")), Some("flask.charm")), 0);
        assert_eq!(note_rank(&mk(None), Some("flask.charm")), 1);
    }

    #[test]
    fn sanctum_relics_prefer_sanctum_stats_over_explicit() {
        let db = Db::new(
            Groups {
                result: vec![
                    Group {
                        id: "explicit".into(),
                        entries: vec![RawStat {
                            id: "explicit.armour".into(),
                            text: "#% increased Armour".into(),
                        }],
                    },
                    Group {
                        id: "sanctum".into(),
                        entries: vec![RawStat {
                            id: "sanctum.armour".into(),
                            text: "#% increased Armour".into(),
                        }],
                    },
                ],
            },
            Groups { result: vec![] },
            Groups { result: vec![] },
        );
        let relic = db
            .find(
                Kind::Explicit,
                Some("sanctum.relic"),
                "20% increased Armour",
            )
            .unwrap();
        assert_eq!(relic.ids, ["sanctum.armour"]);
        let chest = db
            .find(Kind::Explicit, Some("armour.chest"), "20% increased Armour")
            .unwrap();
        assert_eq!(chest.ids, ["explicit.armour"]);
    }

    #[test]
    fn local_crit_ward_and_reload_rank_preferred_on_matching_items() {
        let mk = |key: &str| Stat {
            id: "x".into(),
            kind: Kind::Explicit,
            key: key.into(),
            slots: vec![None],
            note: Some("Local"),
        };
        assert_eq!(
            note_rank(&mk("#% increased critical hit chance"), Some("weapon.bow")),
            0
        );
        assert_eq!(
            note_rank(&mk("#% increased reload speed"), Some("weapon.crossbow")),
            0
        );
        assert_eq!(
            note_rank(&mk("#% increased runic ward"), Some("armour.helmet")),
            0
        );
        assert_eq!(
            note_rank(
                &mk("#% increased critical hit chance"),
                Some("accessory.ring")
            ),
            2
        );
    }
}
