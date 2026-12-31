//! Names in the language of the game for what guide files call by internal ids or in English.
//!
//! The names come from the game's own data, published by the repoe-fork
//! project, and from the trade site. They are loaded when the player opens a
//! comparison of guides, boiled down and kept for a week.

use std::collections::HashMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::http::Client;
use crate::lang::Lang;
use crate::statdb::{Groups, RawStat};
use crate::{store, text, trade};

const FILE: &str = "names";
const DATA: &str = "repoe-fork.github.io";
const WEEK: u64 = 7 * 24 * 3600;
const HOUR: u64 = 3600;

/// Folders of game data with things that can be worn.
const WORN: [&str; 7] = [
    "Armours", "Weapons", "Flasks", "Rings", "Amulets", "Belts", "Quivers",
];

/// The trade site knows only one direction of a modifier.
const FLIPS: [(&str, &str); 2] = [(" reduced ", " increased "), (" less ", " more ")];
const FLIPPED: [(&str, &str); 3] = [
    ("увеличение", "уменьшение"),
    ("повышение", "понижение"),
    ("больше", "меньше"),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Name {
    pub ru: String,
    pub en: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Names {
    pub time: u64,
    pub gems: HashMap<String, Name>,
    /// English name in lower case -> Russian name.
    pub uniques: HashMap<String, String>,
    pub bases: HashMap<String, String>,
    /// English base in lower case -> its class in the game's data.
    #[serde(default)]
    pub kinds: HashMap<String, String>,
    /// Only the passives worth calling by name.
    pub passives: HashMap<String, String>,
    /// English key of a modifier -> Russian text with `#` for numbers.
    pub mods: HashMap<String, String>,
}

#[derive(Clone, Deserialize)]
struct Thing {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    item_class: Option<String>,
}

#[derive(Deserialize)]
struct Tree {
    passives: HashMap<String, Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    is_notable: bool,
    #[serde(default)]
    is_keystone: bool,
}

/// Last part of `Metadata/Items/Gems/SkillGemComet`. The folder in front of it
/// differs between files for one and the same gem.
pub fn tail(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

impl Names {
    /// What an earlier start has left, if it is still good enough. A gem it
    /// does not know means that the game has been updated since.
    pub fn kept<'a>(lang: Lang, gems: impl IntoIterator<Item = &'a str>) -> (Option<Self>, bool) {
        let Some(n) = store::load_cached::<Self>(&lang.file(FILE)) else {
            return (None, false);
        };
        let fresh = n.fresh(gems, trade::now());
        (Some(n), fresh)
    }

    pub fn fresh<'a>(&self, gems: impl IntoIterator<Item = &'a str>, now: u64) -> bool {
        let age = now.saturating_sub(self.time);
        // Kept by a version that did not need the classes yet.
        if self.kinds.is_empty() {
            return false;
        }
        age < HOUR || age < WEEK && gems.into_iter().all(|g| self.gems.contains_key(g))
    }

    pub fn load(http: &Client, lang: Lang) -> Result<Self, String> {
        let data = |path: &str| format!("/poe2/{path}.min.json");
        let mut n = Self {
            time: trade::now(),
            ..Self::default()
        };
        let own = |path: &str| match lang {
            Lang::Ru => data(&format!("Russian/{path}")),
            Lang::En => data(path),
        };
        for what in ["base_items", "uniques"] {
            let en: HashMap<String, Thing> = get(http, DATA, &data(what))?;
            let same = match lang {
                Lang::Ru => get(http, DATA, &own(what))?,
                Lang::En => en.clone(),
            };
            if what == "uniques" {
                n.named_items(en, same);
            } else {
                n.things(en, same);
            }
        }
        n.tree(get(http, DATA, &own("passive_skill_trees/Default"))?);
        // Guides quote modifiers in English already.
        if lang != Lang::En {
            let stats = "/api/trade2/data/stats";
            let en = get(http, Lang::En.host(), stats)?;
            n.modifiers(en, get(http, lang.host(), stats)?);
        }
        let _ = store::save_cached(&lang.file(FILE), &n);
        Ok(n)
    }

    fn things(&mut self, en: HashMap<String, Thing>, mut ru: HashMap<String, Thing>) {
        for (path, t) in en {
            let Some(en) = shown(t.name) else { continue };
            let Some(ru) = shown(ru.remove(&path).and_then(|t| t.name)) else {
                continue;
            };
            let kind = path.split('/').nth(2).unwrap_or_default();
            if kind == "Gem" || kind == "Gems" {
                self.gems.insert(tail(&path).into(), Name { ru, en });
            } else if WORN.contains(&kind) {
                let key = text::name_key(&en);
                if let Some(c) = t.item_class {
                    self.kinds.insert(key.clone(), c);
                }
                self.bases.insert(key, ru);
            }
        }
    }

    fn named_items(&mut self, en: HashMap<String, Thing>, mut ru: HashMap<String, Thing>) {
        for (id, t) in en {
            if let Some(en) = shown(t.name)
                && let Some(ru) = shown(ru.remove(&id).and_then(|t| t.name))
            {
                self.uniques.insert(text::name_key(&en), ru);
            }
        }
    }

    fn tree(&mut self, t: Tree) {
        for n in t.passives.into_values() {
            if (n.is_notable || n.is_keystone)
                && let Some(name) = shown(n.name)
            {
                self.passives.insert(n.id, name);
            }
        }
    }

    fn modifiers(&mut self, en: Groups<RawStat>, ru: Groups<RawStat>) {
        let ru: HashMap<String, String> = ru
            .result
            .into_iter()
            .flat_map(|g| g.entries)
            .map(|e| (e.id, e.text))
            .collect();
        // "pseudo" holds sums made up by the site, not modifiers.
        for e in en
            .result
            .into_iter()
            .filter(|g| g.id != "pseudo")
            .flat_map(|g| g.entries)
        {
            if let Some(t) = ru.get(&e.id) {
                self.mods
                    .entry(text::parse_line(&e.text).key)
                    .or_insert_with(|| without_endings(text::split_note(t).0));
            }
        }
    }

    pub fn gem(&self, id: &str) -> Name {
        self.gems.get(id).cloned().unwrap_or_else(|| {
            let plain = spaced(id);
            Name {
                ru: plain.clone(),
                en: plain,
            }
        })
    }

    pub fn unique(&self, en: &str) -> String {
        let ru = self.uniques.get(&text::name_key(en));
        ru.map_or_else(|| en.to_owned(), Clone::clone)
    }

    pub fn base(&self, en: &str) -> String {
        let ru = self.bases.get(&text::name_key(en));
        ru.map_or_else(|| en.to_owned(), Clone::clone)
    }

    /// `+31% to Fire Resistance` -> `+31% к сопротивлению огню`. Text the site
    /// does not know stays as the author wrote it.
    pub fn modifier(&self, line: &str) -> String {
        let cleaned = clean_markup(line);
        let l = text::parse_line(&cleaned);
        let (mut ru, flipped) = match self.mods.get(&l.key) {
            Some(t) => (t.clone(), false),
            None => {
                let other = FLIPS.iter().find_map(|(from, to)| {
                    let k = l.key.replacen(from, to, 1);
                    self.mods.get(&k).filter(|_| k != l.key)
                });
                match other {
                    Some(t) => (t.clone(), true),
                    None => return cleaned,
                }
            }
        };
        if flipped {
            match FLIPPED.iter().find(|(from, _)| ru.contains(from)) {
                Some((from, to)) => ru = ru.replacen(from, to, 1),
                None => return cleaned,
            }
        }
        let hashes = ru.matches('#').count();
        let mut values: Vec<f64> = l.rolls.iter().map(|r| r.value).collect();
        if hashes < values.len() {
            // Templates like `#% ... за каждые 10 интеллекта` keep constants
            // as literal numbers instead of `#`: strip matching constants.
            let ru_literals = text::parse_line(&ru).rolls;
            for lit in ru_literals {
                if let Some(pos) = values.iter().position(|v| (*v - lit.value).abs() < 1e-6) {
                    values.remove(pos);
                }
            }
        }
        if hashes != values.len() {
            return cleaned;
        }
        let mut iter = values.into_iter().peekable();
        let mut out = String::with_capacity(ru.len() + 8);
        let mut first = true;
        for c in ru.chars() {
            match (c, iter.peek()) {
                ('#', Some(&val)) => {
                    if first && cleaned.trim_start().starts_with('+') && !out.ends_with('+') {
                        out.push('+');
                    }
                    first = false;
                    out += &val.to_string();
                    iter.next();
                }
                _ => out.push(c),
            }
        }
        out
    }
}

fn get<T: DeserializeOwned>(http: &Client, host: &str, path: &str) -> Result<T, String> {
    let r = http.get(host, path)?;
    if r.status != 200 {
        return Err(format!("{host} ответил {}", r.status));
    }
    serde_json::from_slice(&r.body).map_err(|e| format!("непонятный ответ {host}: {e}"))
}

/// Names of things that never made it into the game are marked with "[DNT".
fn shown(name: Option<String>) -> Option<String> {
    name.filter(|n| !n.trim().is_empty() && !n.contains("[DNT"))
}

/// `[Physical|Физический]` -> `Физический`, `[Armour]` -> `Armour`.
fn clean_markup(s: &str) -> String {
    if !s.contains('[') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        out += &rest[..open];
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push('[');
            rest = after;
            break;
        };
        let inner = &after[..close];
        out += inner.rsplit_once('|').map_or(inner, |(_, shown)| shown);
        rest = &after[close + 1..];
    }
    out + rest
}

/// `секунд(-ы)` -> `секунд`, plus stripping PoE 2 `[Term|Display]` glossary tags.
fn without_endings(s: &str) -> String {
    let s = clean_markup(s);
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(at) = rest.find("(-") {
        out += &rest[..at];
        rest = match rest[at..].find(')') {
            Some(end) => &rest[at + end + 1..],
            None => "",
        };
    }
    out + rest
}

/// `SupportGemColdMastery` -> `Cold Mastery`: better than nothing for a gem
/// newer than the names.
fn spaced(id: &str) -> String {
    let id = id.strip_prefix("SkillGem").unwrap_or(id);
    let id = id.strip_prefix("SupportGem").unwrap_or(id);
    let mut out = String::with_capacity(id.len() + 4);
    for c in id.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A handful of names, enough for the tests of guides too.
    pub fn sample() -> Names {
        let mut n = Names::default();
        for (id, en, ru) in [
            ("SkillGemFrostbolt", "Frostbolt", "Ледяная стрела"),
            ("SkillGemComet", "Comet", "Комета"),
            ("SkillGemColdSnap", "Snap", "Подрыв"),
            ("SkillGemBlasphemy", "Blasphemy", "Богохульство"),
            ("SupportGemIcicle", "Icicle", "Сосулька"),
            ("SupportGemMagnifiedEffect", "Magnified Area I", "Область I"),
            (
                "SupportGemMagnifiedEffectTwo",
                "Magnified Area II",
                "Область II",
            ),
            ("SupportGemSpellEcho", "Spell Echo", "Эхо чар"),
        ] {
            let name = Name {
                ru: ru.into(),
                en: en.into(),
            };
            n.gems.insert(id.into(), name);
        }
        for (en, ru) in [
            ("snakepit", "Змеиная яма"),
            ("blueflame bracers", "Синее пламя"),
        ] {
            n.uniques.insert(en.into(), ru.into());
        }
        for (en, ru) in [
            ("ruby ring", "Кольцо с рубином"),
            ("amber amulet", "Амулет с янтарём"),
        ] {
            n.bases.insert(en.into(), ru.into());
        }
        n.passives.insert("cold7".into(), "Ледяной разум".into());
        n.passives.insert("mana3".into(), "Поток маны".into());
        let stats = |list: &[(&str, &str)]| -> Groups<RawStat> {
            let entries: Vec<_> = list
                .iter()
                .map(|(id, text)| serde_json::json!({"id": id, "text": text}))
                .collect();
            serde_json::from_value(serde_json::json!({"result": [
                {"id": "pseudo", "entries": [{"id": "p", "text": "+#% to Fire Resistance"}]},
                {"id": "explicit", "entries": entries},
            ]}))
            .unwrap()
        };
        n.modifiers(
            stats(&[
                ("a", "#% to Fire Resistance"),
                ("b", "# to maximum Life"),
                ("c", "Adds # to # Lightning damage to Attacks"),
                ("d", "#% increased Charges per use"),
                ("e", "Gains # Charges per Second"),
                ("f", "# to Spirit"),
                ("g", "#% increased Damage per 10 Intelligence"),
            ]),
            stats(&[
                ("p", "сумма"),
                ("a", "#% к сопротивлению огню"),
                ("b", "# к максимуму здоровья"),
                ("c", "Добавляет от # до # урона от молнии к атакам"),
                ("d", "#% увеличение количества используемых зарядов"),
                ("e", "Получает зарядов в секунду(-ы): #"),
                ("f", "# к духу"),
                ("g", "#% увеличение [Damage|урона] за каждые 10 интеллекта"),
            ]),
        );
        n
    }

    #[test]
    fn modifiers_are_told_in_russian() {
        let n = sample();
        for (en, ru) in [
            ("+31% to Fire Resistance", "+31% к сопротивлению огню"),
            ("+30 to maximum Life", "+30 к максимуму здоровья"),
            (
                "Adds 1 to 33 Lightning damage to Attacks",
                "Добавляет от 1 до 33 урона от молнии к атакам",
            ),
            (
                "23% reduced Charges per use",
                "23% уменьшение количества используемых зарядов",
            ),
            (
                "Gains 0.15 Charges per Second",
                "Получает зарядов в секунду: 0.15",
            ),
            (
                "1% increased Damage per 10 Intelligence",
                "1% увеличение урона за каждые 10 интеллекта",
            ),
            // Glossary tags on unknown lines are still cleaned up.
            ("Deals [Physical|Физический] hit", "Deals Физический hit"),
            // Unknown text and stray numbers are left alone.
            ("Buy this one first", "Buy this one first"),
            ("+1 Socket", "+1 Socket"),
        ] {
            assert_eq!(n.modifier(en), ru);
        }
    }

    #[test]
    fn unknown_names_stay_readable() {
        let n = sample();
        assert_eq!(n.gem("SkillGemComet").ru, "Комета");
        assert_eq!(n.gem("SupportGemColdMastery").ru, "Cold Mastery");
        assert_eq!(n.unique("Snakepit"), "Змеиная яма");
        assert_eq!(n.unique("New Thing"), "New Thing");
        assert_eq!(n.base("Ruby Ring"), "Кольцо с рубином");
    }

    #[test]
    fn game_data_is_boiled_down() {
        let things = |ru: bool| -> HashMap<String, Thing> {
            let name = |en: &str, r: &str| serde_json::json!({"name": if ru { r } else { en }});
            serde_json::from_value(serde_json::json!({
                "Metadata/Items/Gem/SupportGemFluke": name("Fluke", "Удача"),
                "Metadata/Items/Rings/FourRing3": {
                    "name": if ru { "Кольцо с рубином" } else { "Ruby Ring" },
                    "item_class": "Ring",
                },
                "Metadata/Items/Currency/CurrencyX": name("Orb", "Сфера"),
                "Metadata/Items/Gems/SkillGemOld": name("[DNT] Old", "[DNT] Old"),
            }))
            .unwrap()
        };
        let mut n = Names::default();
        n.things(things(false), things(true));
        assert_eq!(n.gem("SupportGemFluke").ru, "Удача");
        assert_eq!((n.gems.len(), n.bases.len()), (1, 1));
        assert_eq!(n.kinds["ruby ring"], "Ring");

        // An unknown gem asks for new names, but not on every look.
        n.time = 1_000_000;
        let (hour, day) = (1_000_000 + HOUR, 1_000_000 + 24 * HOUR);
        assert!(n.fresh(["SupportGemFluke"], day));
        assert!(!n.fresh(["SupportGemNew"], hour));
        assert!(n.fresh(["SupportGemNew"], hour - 1));
        assert!(!n.fresh(["SupportGemFluke"], n.time + WEEK));
        // Kept by an older version.
        n.kinds.clear();
        assert!(!n.fresh(["SupportGemFluke"], day));
    }
}
