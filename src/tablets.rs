//! Precursor Tablets: player marks ("keep", "sell", "junk") by tablet type and
//! by individual modifiers, plus the verdict shown when checking a tablet.

use serde::{Deserialize, Serialize};

use crate::item::{Item, Mod, Rarity};
use crate::lang::Lang;
use crate::maps;
use crate::statdb::{Db, Kind};
use crate::text;

/// What the player wants to do with a tablet or a tablet modifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    /// «Себе» — keep and run yourself.
    Keep,
    /// «Сливать» — sell on trade.
    Sell,
    /// «Не нужна» — junk / skip / reforge.
    Junk,
}

impl Mark {
    pub const ALL: [Self; 3] = [Self::Keep, Self::Sell, Self::Junk];

    pub fn title(self) -> &'static str {
        match self {
            Self::Keep => "Себе",
            Self::Sell => "Сливать",
            Self::Junk => "Не нужна",
        }
    }
}

/// A marked tablet kind (base type or unique name).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindMark {
    /// Canonical id (e.g. `"delirium"`) or normalized base/name key.
    pub id: String,
    /// Displayed label in the game's language.
    pub text: String,
    pub mark: Mark,
}

/// A marked tablet modifier (trade stat id or masked text).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModMark {
    pub id: String,
    pub text: String,
    pub mark: Mark,
    /// Optional minimum value for this rule to match (e.g. Quantity >= 15%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
}

/// Saved tablet preferences, stored in `config.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub kinds: Vec<KindMark>,
    pub mods: Vec<ModMark>,
}

/// Known PoE 2 Precursor Tablet base types: `(canonical_id, ru, en, aliases)`.
const KINDS: [(&str, &str, &str, &[&str]); 8] = [
    (
        "abyss",
        "Плитка Бездны",
        "Abyss Precursor Tablet",
        &["abyss tablet"],
    ),
    (
        "breach",
        "Плитка Разлома",
        "Breach Precursor Tablet",
        &["breach tablet"],
    ),
    (
        "delirium",
        "Плитка Делириума",
        "Delirium Precursor Tablet",
        &["delirium tablet"],
    ),
    (
        "expedition",
        "Плитка Экспедиции",
        "Expedition Precursor Tablet",
        &["expedition tablet"],
    ),
    (
        "irradiated",
        "Заражённая плитка",
        "Precursor Tablet",
        &["irradiated precursor tablet", "irradiated tablet"],
    ),
    (
        "overseer",
        "Плитка Смотрителя",
        "Overseer Precursor Tablet",
        &["overseer tablet"],
    ),
    (
        "ritual",
        "Плитка Ритуала",
        "Ritual Precursor Tablet",
        &["ritual tablet"],
    ),
    (
        "temple",
        "Плитка Храма",
        "Temple Precursor Tablet",
        &["temple tablet"],
    ),
];

/// All known tablet base kinds in the given game language.
pub fn known_kinds(lang: Lang) -> Vec<(String, String)> {
    KINDS
        .iter()
        .map(|(id, ru, en, _)| {
            let label = match lang {
                Lang::Ru => *ru,
                Lang::En => *en,
            };
            ((*id).to_owned(), label.to_owned())
        })
        .collect()
}

/// Canonical `(id, display_text)` for a tablet's base type (or unique name).
pub fn kind_of(it: &Item, lang: Lang) -> (String, String) {
    if it.rarity == Rarity::Unique {
        if let Some(name) = it.name.as_deref().filter(|n| !n.is_empty()) {
            return (format!("unique:{}", text::name_key(name)), name.to_owned());
        }
        let prefix = match lang {
            Lang::Ru => "Уник",
            Lang::En => "Unique",
        };
        return (
            format!("unique-base:{}", text::name_key(&it.base)),
            format!("{prefix}: {}", it.base),
        );
    }
    let key = text::name_key(&it.base);
    if let Some((id, ru, en, _)) = KINDS.iter().find(|(_, ru, en, aliases)| {
        text::name_key(ru) == key || text::name_key(en) == key || aliases.iter().any(|a| *a == key)
    }) {
        let label = match lang {
            Lang::Ru => *ru,
            Lang::En => *en,
        };
        return ((*id).to_owned(), label.to_owned());
    }
    (key, it.base.clone())
}

/// Whether a modifier on a tablet is worth marking (excludes implicit mechanic
/// header and remaining-uses count).
pub fn markable_mod(m: &Mod) -> bool {
    if m.kind == Kind::Implicit {
        return false;
    }
    let low = m.text.to_lowercase();
    !low.contains("осталось зарядов") && !low.contains("uses remaining")
}

/// Canonical `(id, masked_text)` for a tablet modifier.
pub fn mod_key(m: &Mod) -> (String, String) {
    let masked = maps::masked(&m.text);
    let id = m
        .stat
        .as_ref()
        .and_then(|s| s.ids.first())
        .unwrap_or(&masked)
        .clone();
    (id, masked)
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.mods.is_empty()
    }

    pub fn clear(&mut self) {
        self.kinds.clear();
        self.mods.clear();
    }

    pub fn kind_mark(&self, id: &str) -> Option<Mark> {
        self.kinds.iter().find(|k| k.id == id).map(|k| k.mark)
    }

    /// Sets `mark` on a tablet kind, or removes it when clicking the same mark again.
    pub fn toggle_kind(&mut self, id: String, text: String, mark: Mark) {
        if let Some(pos) = self.kinds.iter().position(|k| k.id == id) {
            if self.kinds[pos].mark == mark {
                self.kinds.remove(pos);
            } else {
                self.kinds[pos].mark = mark;
                self.kinds[pos].text = text;
            }
        } else {
            self.kinds.push(KindMark { id, text, mark });
        }
    }

    pub fn mod_mark(&self, id: &str, masked_text: &str) -> Option<Mark> {
        self.mods
            .iter()
            .find(|m| m.id == id || m.text == masked_text)
            .map(|m| m.mark)
    }

    pub fn mod_min(&self, id: &str, masked_text: &str) -> Option<f64> {
        self.mods
            .iter()
            .find(|m| m.id == id || m.text == masked_text)
            .and_then(|m| m.min)
    }

    /// Evaluates a modifier mark taking its optional `min` threshold into account.
    pub fn mod_mark_for(&self, id: &str, masked_text: &str, value: Option<f64>) -> Option<Mark> {
        let entry = self
            .mods
            .iter()
            .find(|m| m.id == id || m.text == masked_text)?;
        if let Some(req) = entry.min.filter(|v| v.is_finite() && *v > 0.0)
            && !value.is_some_and(|v| v >= req)
        {
            return None;
        }
        Some(entry.mark)
    }

    pub fn set_mod_min(&mut self, id: &str, masked_text: &str, min: Option<f64>) {
        if let Some(entry) = self
            .mods
            .iter_mut()
            .find(|m| m.id == id || m.text == masked_text)
        {
            entry.min = min.filter(|v| v.is_finite() && *v > 0.0);
        }
    }

    /// Sets `mark` on a tablet modifier, or removes it when clicking the same mark again.
    pub fn toggle_mod(&mut self, id: String, text: String, mark: Mark) {
        if let Some(pos) = self.mods.iter().position(|m| m.id == id || m.text == text) {
            if self.mods[pos].mark == mark {
                self.mods.remove(pos);
            } else {
                self.mods[pos].mark = mark;
                self.mods[pos].text = text;
            }
        } else {
            self.mods.push(ModMark {
                id,
                text,
                mark,
                min: None,
            });
        }
    }

    /// Updates displayed labels of known tablet kinds when the game language changes.
    pub fn translate(&mut self, lang: Lang) {
        for k in &mut self.kinds {
            if let Some((_, ru, en, _)) = KINDS.iter().find(|(id, ..)| *id == k.id) {
                k.text = match lang {
                    Lang::Ru => *ru,
                    Lang::En => *en,
                }
                .to_owned();
            }
        }
    }

    /// Updates displayed labels of marked tablet modifiers using the loaded
    /// trade stat dictionary for the current game language. Returns `true` if
    /// any label changed.
    pub fn translate_mods(&mut self, db: &Db) -> bool {
        let mut changed = false;
        for m in &mut self.mods {
            if let Some(raw) = db.stat_text(&m.id) {
                let masked = maps::masked(raw);
                if m.text != masked {
                    m.text = masked;
                    changed = true;
                }
            }
        }
        changed
    }
}

/// Combined verdict for a checked tablet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Clear verdict: Keep / Sell / Junk, with a short Russian explanation.
    Mark(Mark, String),
    /// Conflicting marks on modifiers (e.g. both Keep and Junk).
    Mixed(String),
    /// Nothing marked yet for this tablet's kind or modifiers.
    None,
}

/// Evaluates a checked tablet against the player's saved `Rules`.
pub fn verdict(rules: &Rules, it: &Item, lang: Lang) -> Verdict {
    let (kid, _) = kind_of(it, lang);
    let kind_mark = rules.kind_mark(&kid);

    if it.unidentified {
        return match kind_mark {
            Some(m) => Verdict::Mark(
                m,
                "По виду плитки · не опознана, свойства неизвестны".into(),
            ),
            None => Verdict::None,
        };
    }

    let (mut keep, mut sell, mut junk) = (0usize, 0usize, 0usize);
    for m in it.mods.iter().filter(|m| markable_mod(m)) {
        let (id, masked) = mod_key(m);
        let val = m
            .stat
            .as_ref()
            .and_then(|s| s.value)
            .or_else(|| text::parse_line(&m.text).rolls.first().map(|r| r.value));
        match rules.mod_mark_for(&id, &masked, val) {
            Some(Mark::Keep) => keep += 1,
            Some(Mark::Sell) => sell += 1,
            Some(Mark::Junk) => junk += 1,
            None => {}
        }
    }

    let by_kind = |m: Mark| format!("По виду: {}", m.title());
    let summary = || {
        let mut parts = vec![];
        if keep > 0 {
            parts.push(format!("себе: {keep}"));
        }
        if sell > 0 {
            parts.push(format!("сливать: {sell}"));
        }
        if junk > 0 {
            parts.push(format!("не нужна: {junk}"));
        }
        parts.join(", ")
    };

    if keep + sell + junk == 0 {
        return match kind_mark {
            Some(m) => Verdict::Mark(m, "По виду плитки".into()),
            None => Verdict::None,
        };
    }

    let mut note = format!("По свойствам ({})", summary());
    let chosen = match (keep > 0, sell > 0, junk > 0) {
        (true, false, false) => Some(Mark::Keep),
        (false, true, false) => Some(Mark::Sell),
        (false, false, true) => Some(Mark::Junk),
        (true, true, false) => Some(Mark::Keep),
        _ => None,
    };

    if let Some(km) = kind_mark
        && chosen != Some(km)
    {
        note = format!("{note} · {}", by_kind(km));
    }

    match chosen {
        Some(m) => Verdict::Mark(m, note),
        None => Verdict::Mixed(note),
    }
}

/// Compact search token for a known tablet kind in the game's stash search bar.
fn kind_token(id: &str, text: &str, lang: Lang) -> String {
    let known = match (id, lang) {
        ("abyss", Lang::Ru) => Some("бездн"),
        ("abyss", Lang::En) => Some("abyss"),
        ("breach", Lang::Ru) => Some("разлом"),
        ("breach", Lang::En) => Some("breach"),
        ("delirium", Lang::Ru) => Some("делириум"),
        ("delirium", Lang::En) => Some("delirium"),
        ("expedition", Lang::Ru) => Some("экспедиц"),
        ("expedition", Lang::En) => Some("expedition"),
        ("irradiated", Lang::Ru) => Some("зараж"),
        ("irradiated", Lang::En) => Some("irradiated"),
        ("overseer", Lang::Ru) => Some("смотрител"),
        ("overseer", Lang::En) => Some("overseer"),
        ("ritual", Lang::Ru) => Some("ритуал"),
        ("ritual", Lang::En) => Some("ritual"),
        ("temple", Lang::Ru) => Some("храм"),
        ("temple", Lang::En) => Some("temple"),
        _ => None,
    };
    if let Some(t) = known {
        return t.to_owned();
    }
    text.replace('"', "").trim().to_lowercase()
}

/// Extracts a short distinctive phrase from a masked modifier for stash search.
fn mod_token(masked: &str) -> Option<String> {
    let clean = masked.replace(['"', '\n'], " ");
    let best = clean
        .split('#')
        .map(|part| {
            part.trim_matches(|c: char| !c.is_alphabetic())
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| s.chars().count() >= 5)
        .max_by_key(|s| s.chars().count())?;
    Some(best.to_lowercase())
}

/// Builds a PoE 2 stash search string matching all tablet kinds and modifiers
/// assigned `mark` (e.g. `Mark::Junk` for 3→1 reforging or `Mark::Sell`).
pub fn stash_search(rules: &Rules, mark: Mark, lang: Lang) -> Option<String> {
    let mut terms: Vec<String> = vec![];
    for k in rules.kinds.iter().filter(|k| k.mark == mark) {
        let t = kind_token(&k.id, &k.text, lang);
        if !t.is_empty() && !terms.contains(&t) {
            terms.push(t);
        }
    }
    for m in rules.mods.iter().filter(|m| m.mark == mark) {
        if let Some(t) = mod_token(&m.text)
            && !terms.contains(&t)
        {
            terms.push(t);
        }
    }
    if terms.is_empty() {
        return None;
    }
    let joined = terms.join("|");
    Some(if joined.contains(' ') {
        format!("\"{joined}\"")
    } else {
        joined
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statdb::StatMatch;

    fn tablet(base: &str, mods: &[(&str, &str)]) -> Item {
        Item {
            category: Some("map.tablet"),
            base: base.into(),
            mods: mods
                .iter()
                .map(|(id, text)| Mod {
                    kind: Kind::Explicit,
                    affix: None,
                    tier: None,
                    text: (*text).into(),
                    stat: Some(StatMatch {
                        ids: vec![(*id).into()],
                        value: None,
                        range: None,
                    }),
                })
                .collect(),
            ..Item::default()
        }
    }

    #[test]
    fn kinds_match_across_languages_and_toggle() {
        let mut r = Rules::default();
        let ru = tablet("Плитка Делириума", &[]);
        let en = tablet("Delirium Precursor Tablet", &[]);
        let (id_ru, text_ru) = kind_of(&ru, Lang::Ru);
        let (id_en, _) = kind_of(&en, Lang::En);
        assert_eq!(id_ru, "delirium");
        assert_eq!(id_ru, id_en);

        r.toggle_kind(id_ru.clone(), text_ru.clone(), Mark::Sell);
        assert_eq!(r.kind_mark(&id_ru), Some(Mark::Sell));
        r.translate(Lang::En);
        assert_eq!(r.kinds[0].text, "Delirium Precursor Tablet");
        // Switching mark updates in place; clicking same mark removes it.
        r.toggle_kind(id_ru.clone(), text_ru.clone(), Mark::Junk);
        assert_eq!(r.kind_mark(&id_ru), Some(Mark::Junk));
        // Unique tablets never inherit normal base Junk verdicts.
        let mut uniq = tablet("Плитка Делириума", &[]);
        uniq.rarity = Rarity::Unique;
        uniq.name = Some("Видения рая".into());
        assert_eq!(verdict(&r, &uniq, Lang::Ru), Verdict::None);
        let (uid, utext) = kind_of(&uniq, Lang::Ru);
        assert!(uid.starts_with("unique:"));
        assert_eq!(utext, "Видения рая");
        // Unidentified unique tablet also never inherits normal base Junk.
        let mut unid_uniq = tablet("Плитка Делириума", &[]);
        unid_uniq.rarity = Rarity::Unique;
        unid_uniq.unidentified = true;
        assert_eq!(verdict(&r, &unid_uniq, Lang::Ru), Verdict::None);
        // Translating mod labels updates text from loaded Db.
        let db = Db::new(
            crate::statdb::Groups {
                result: vec![crate::statdb::Group {
                    id: "explicit".into(),
                    entries: vec![crate::statdb::RawStat {
                        id: "explicit.stat_1".into(),
                        text: "#% increased Quantity of Items".into(),
                    }],
                }],
            },
            crate::statdb::Groups { result: vec![] },
            crate::statdb::Groups { result: vec![] },
        );
        r.toggle_mod(
            "explicit.stat_1".into(),
            "#% увеличение количества предметов".into(),
            Mark::Keep,
        );
        assert!(r.translate_mods(&db));
        assert_eq!(r.mods[0].text, "#% increased Quantity of Items");

        // Optional minimum value threshold on a marked modifier.
        r.set_mod_min(
            "explicit.stat_1",
            "#% increased Quantity of Items",
            Some(15.0),
        );
        let low = tablet(
            "Плитка Разлома",
            &[("explicit.stat_1", "10% increased Quantity of Items")],
        );
        let high = tablet(
            "Плитка Разлома",
            &[("explicit.stat_1", "18% increased Quantity of Items")],
        );
        assert_eq!(verdict(&r, &low, Lang::Ru), Verdict::None);
        assert!(matches!(
            verdict(&r, &high, Lang::Ru),
            Verdict::Mark(Mark::Keep, _)
        ));

        // Stash search string groups marked kinds & mods by mark.
        let junk_q = stash_search(&r, Mark::Junk, Lang::Ru).unwrap();
        assert_eq!(junk_q, "делириум");
        let keep_q = stash_search(&r, Mark::Keep, Lang::En).unwrap();
        assert!(keep_q.contains("increased quantity"), "{keep_q}");
        assert!(stash_search(&r, Mark::Sell, Lang::Ru).is_none());
        r.toggle_kind(id_ru.clone(), text_ru, Mark::Junk);
        assert_eq!(r.kind_mark(&id_ru), None);
    }

    #[test]
    fn verdict_combines_kind_and_modifier_marks() {
        let mut r = Rules::default();
        let it = tablet(
            "Плитка Экспедиции",
            &[
                ("explicit.stat_1", "+12(10-15)% к количеству предметов"),
                ("explicit.stat_2", "+20% к шансу сундуков"),
            ],
        );
        assert_eq!(verdict(&r, &it, Lang::Ru), Verdict::None);

        // Kind mark alone.
        r.toggle_kind("expedition".into(), "Плитка Экспедиции".into(), Mark::Junk);
        assert!(matches!(
            verdict(&r, &it, Lang::Ru),
            Verdict::Mark(Mark::Junk, _)
        ));

        // Valuable modifier mark overrides junk base and mentions kind note.
        let (mid, mtext) = mod_key(&it.mods[0]);
        r.toggle_mod(mid, mtext, Mark::Sell);
        match verdict(&r, &it, Lang::Ru) {
            Verdict::Mark(Mark::Sell, note) => {
                assert!(note.contains("По виду: Не нужна"), "{note}")
            }
            other => panic!("unexpected verdict: {other:?}"),
        }

        // Conflicting Keep + Junk modifiers report Mixed.
        let (mid2, mtext2) = mod_key(&it.mods[1]);
        r.toggle_mod(mid2, mtext2, Mark::Junk);
        let (mid1, mtext1) = mod_key(&it.mods[0]);
        r.toggle_mod(mid1, mtext1, Mark::Keep);
        assert!(matches!(verdict(&r, &it, Lang::Ru), Verdict::Mixed(_)));
    }

    #[test]
    fn implicit_and_uses_remaining_mods_are_skipped() {
        let imp = Mod {
            kind: Kind::Implicit,
            affix: None,
            tier: None,
            text: "Добавляет Зеркало Делириума на карту".into(),
            stat: None,
        };
        let uses = Mod {
            kind: Kind::Explicit,
            affix: None,
            tier: None,
            text: "Осталось зарядов - 10".into(),
            stat: None,
        };
        let good = Mod {
            kind: Kind::Explicit,
            affix: None,
            tier: None,
            text: "+15% к редкости предметов".into(),
            stat: None,
        };
        assert!(!markable_mod(&imp));
        assert!(!markable_mod(&uses));
        assert!(markable_mod(&good));
    }
}
