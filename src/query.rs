//! Turns a parsed item into editable search filters and a trade-site query.

use serde_json::{Map, Value, json};

use crate::item::{Item, Rarity};
use crate::statdb::Kind;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Total,
    Property,
    Mod(Kind),
}

#[derive(Clone, Debug)]
pub enum Target {
    /// `(group, id)` of a trade filter such as `("equipment_filters", "es")`.
    Property(&'static str, &'static str),
    Stat(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct Filter {
    pub on: bool,
    pub label: String,
    /// Full game text with roll ranges, shown on hover.
    pub hint: String,
    pub tag: Tag,
    pub tier: Option<u32>,
    pub target: Target,
    pub value: Option<f64>,
    pub range: Option<(f64, f64)>,
    pub min: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Search {
    /// Unique name; the site needs it together with the base type.
    pub name: Option<String>,
    pub base: Option<String>,
    pub category: Option<&'static str>,
    pub rarity: Option<&'static str>,
    /// Restrict rares to the same base type instead of the whole category.
    pub same_base: bool,
    pub hide_corrupted: bool,
    pub waystone_tier: Option<u32>,
    pub filters: Vec<Filter>,
}

const MAX_DEFAULT: usize = 5;
/// Scores from here on are only used when nothing better is left.
const WEAK: u32 = 20;

/// Slightly below the actual value, so close alternatives are found too.
pub fn relaxed(v: f64, percent: u32) -> f64 {
    if v.abs() <= 10.0 && v.fract() == 0.0 {
        return v;
    }
    let m = v - v.abs() * (1.0 - f64::from(percent) / 100.0);
    if v.fract() == 0.0 || m.abs() >= 20.0 {
        m.floor()
    } else {
        (m * 10.0).floor() / 10.0
    }
}

impl Search {
    pub fn new(it: &Item, percent: u32) -> Self {
        let known = it.base_known.then(|| it.base.clone());
        let mut s = Self {
            name: None,
            base: known,
            category: it.category,
            rarity: None,
            same_base: true,
            hide_corrupted: !it.corrupted && it.ilvl.is_some(),
            waystone_tier: it.waystone_tier,
            filters: vec![],
        };
        if it.rarity == Rarity::Unique {
            s.rarity = Some("unique");
            if !it.unidentified {
                s.name.clone_from(&it.name);
            }
        } else if it.ilvl.is_some() {
            // A plain tablet costs several times less than a rare one.
            s.rarity = match it.rarity {
                Rarity::Normal => Some("normal"),
                Rarity::Magic => Some("magic"),
                Rarity::Rare => Some("rare"),
                _ => None,
            };
        }
        if it.rarity == Rarity::Rare && s.category.is_some() && it.waystone_tier.is_none() {
            s.same_base = false;
        }
        s.add_properties(it, percent);
        s.add_totals(it, percent);
        s.add_mods(it, percent);
        s.choose_defaults(it);
        s
    }

    fn property(
        &mut self,
        group: &'static str,
        id: &'static str,
        label: &str,
        v: Option<f64>,
        percent: u32,
    ) {
        let Some(v) = v.filter(|v| *v > 0.0) else {
            return;
        };
        self.filters.push(Filter {
            on: false,
            label: label.into(),
            hint: String::new(),
            tag: Tag::Property,
            tier: None,
            target: Target::Property(group, id),
            value: Some(v),
            range: None,
            min: Some(relaxed(v, percent)),
        });
    }

    fn add_properties(&mut self, it: &Item, p: u32) {
        const EQ: &str = "equipment_filters";
        let total = match (it.phys_dps, it.ele_dps) {
            (Some(a), Some(b)) => Some(a + b),
            _ => None,
        };
        self.property(EQ, "dps", "Урон в секунду", total, p);
        self.property(EQ, "pdps", "Физический урон в секунду", it.phys_dps, p);
        self.property(EQ, "edps", "Стихийный урон в секунду", it.ele_dps, p);
        let has_dps = it.phys_dps.is_some() || it.ele_dps.is_some();
        self.property(
            EQ,
            "crit",
            "Шанс крит. попадания",
            has_dps.then_some(()).and(it.crit),
            p,
        );
        self.property(
            EQ,
            "aps",
            "Атак в секунду",
            has_dps.then_some(()).and(it.aps),
            p,
        );
        self.property(EQ, "ar", "Броня", it.armour, p);
        self.property(EQ, "ev", "Уклонение", it.evasion, p);
        self.property(EQ, "es", "Энергетический щит", it.energy_shield, p);
        self.property(EQ, "ward", "Рунический барьер", it.ward, p);
        self.property(EQ, "block", "Шанс блока", it.block, p);
        self.property(EQ, "spirit", "Дух", it.spirit, p);
        self.property(
            EQ,
            "rune_sockets",
            "Гнёзда",
            Some(f64::from(it.sockets)),
            100,
        );
        if it.rarity == Rarity::Gem {
            self.property(
                "misc_filters",
                "gem_level",
                "Уровень камня",
                it.level.map(f64::from),
                100,
            );
            self.property(
                "type_filters",
                "quality",
                "Качество",
                it.quality.map(f64::from),
                100,
            );
        } else {
            self.property(
                "type_filters",
                "ilvl",
                "Уровень предмета",
                it.ilvl.map(f64::from),
                100,
            );
        }
    }

    fn add_totals(&mut self, it: &Item, p: u32) {
        if it.rarity != Rarity::Rare {
            return;
        }
        let sum = |keys: &[&str]| -> (f64, usize) {
            it.mods
                .iter()
                .filter(|m| {
                    let k = crate::text::parse_line(&m.text).key;
                    keys.iter().any(|w| k == *w)
                })
                .filter_map(|m| m.stat.as_ref()?.value)
                .fold((0.0, 0), |(s, n), v| (s + v, n + 1))
        };
        let (single, n1) = sum(&[
            "#% к сопротивлению огню",
            "#% к сопротивлению холоду",
            "#% к сопротивлению молнии",
            "#% to fire resistance",
            "#% to cold resistance",
            "#% to lightning resistance",
        ]);
        let (all, n2) = sum(&[
            "#% к сопротивлению всем стихиям",
            "#% to all elemental resistances",
        ]);
        let total = single + all * 3.0;
        // With a single line the plain stat says the same thing.
        if n1 + n2 > 1 && total > 0.0 {
            self.filters.push(Filter {
                on: false,
                label: format!("Всего {total}% сопротивления стихиям"),
                hint: "Огонь, холод и молния вместе".into(),
                tag: Tag::Total,
                tier: None,
                target: Target::Stat(vec!["pseudo.pseudo_total_elemental_resistance".into()]),
                value: Some(total),
                range: None,
                min: Some(relaxed(total, p)),
            });
        }
    }

    fn add_mods(&mut self, it: &Item, p: u32) {
        for m in &it.mods {
            let Some(stat) = &m.stat else { continue };
            self.filters.push(Filter {
                on: false,
                label: text::without_ranges(&m.text).replace('\n', " "),
                hint: m.text.clone(),
                tag: Tag::Mod(m.kind),
                tier: m.tier,
                target: Target::Stat(stat.ids.clone()),
                value: stat.value,
                range: stat.range,
                min: stat.value.map(|v| relaxed(v, p)),
            });
        }
    }

    /// Ticks what usually makes the price; the rest stays one click away.
    fn choose_defaults(&mut self, it: &Item) {
        // Charges left: a used tablet is worth less than a new one.
        if it.category == Some("map.tablet") {
            self.filters
                .iter_mut()
                .filter(|f| f.tag == Tag::Mod(Kind::Implicit))
                .for_each(|f| f.on = true);
        }
        if it.rarity == Rarity::Gem {
            self.filters
                .iter_mut()
                .filter(|f| f.label == "Уровень камня")
                .for_each(|f| f.on = true);
            return;
        }
        if it.rarity != Rarity::Rare || it.unidentified || it.waystone_tier.is_some() {
            return;
        }
        let cat = it.category.unwrap_or("");
        let armour = cat.starts_with("armour.");
        let martial = it.phys_dps.is_some() || it.ele_dps.is_some();
        let has_total = self.filters.iter().any(|f| f.tag == Tag::Total);
        let mut ranked: Vec<(u32, usize)> = self
            .filters
            .iter()
            .enumerate()
            .filter_map(|(i, f)| score(f, armour, martial, has_total).map(|s| (s, i)))
            .collect();
        ranked.sort_unstable();
        // Weak mods only help to fill up a search that would be too broad.
        let strong = ranked.iter().filter(|(s, _)| *s < WEAK).count();
        for &(_, i) in ranked.iter().take(strong.clamp(3, MAX_DEFAULT)) {
            self.filters[i].on = true;
        }
    }

    pub fn body(&self, status: &str) -> Value {
        let mut groups: Map<String, Value> = Map::new();
        let mut put = |group: &str, id: &str, v: Value| {
            groups
                .entry(group)
                .or_insert_with(|| json!({"filters": {}}))["filters"][id] = v;
        };
        let by_base = self.base.is_some() && (self.same_base || self.category.is_none());
        if let (Some(c), false) = (self.category, by_base) {
            put("type_filters", "category", json!({"option": c}));
        }
        if let Some(r) = self.rarity {
            put("type_filters", "rarity", json!({"option": r}));
        }
        if let Some(t) = self.waystone_tier {
            put("map_filters", "map_tier", json!({"min": t, "max": t}));
        }
        if self.hide_corrupted {
            put("misc_filters", "corrupted", json!({"option": "false"}));
        }
        let mut and = vec![];
        let mut stats = vec![];
        for f in self.filters.iter().filter(|f| f.on) {
            let value = f.min.map_or_else(|| json!({}), |m| json!({"min": m}));
            match &f.target {
                Target::Property(group, id) => put(group, id, value),
                Target::Stat(ids) if ids.len() == 1 => {
                    and.push(json!({"id": ids[0], "value": value}))
                }
                Target::Stat(ids) => {
                    let any: Vec<Value> = ids
                        .iter()
                        .map(|id| json!({"id": id, "value": value}))
                        .collect();
                    stats.push(json!({"type": "count", "value": {"min": 1}, "filters": any}));
                }
            }
        }
        stats.insert(0, json!({"type": "and", "filters": and}));
        let mut q = json!({"status": {"option": status}, "stats": stats, "filters": groups});
        if let Some(n) = &self.name {
            q["name"] = json!(n);
        }
        if by_base {
            q["type"] = json!(self.base);
        }
        json!({"query": q, "sort": {"price": "asc"}})
    }
}

/// Lower is more important; `None` never gets ticked automatically.
fn score(f: &Filter, armour: bool, martial: bool, has_total: bool) -> Option<u32> {
    match (&f.target, f.tag) {
        (Target::Property(_, id), _) => match *id {
            "dps" if martial => Some(0),
            "pdps" | "edps" if martial && f.value >= Some(100.0) => Some(1),
            "ar" | "ev" | "es" | "ward" if armour && f.value >= Some(60.0) => Some(2),
            _ => None,
        },
        (_, Tag::Total) => Some(3),
        (_, Tag::Mod(Kind::Explicit | Kind::Fractured | Kind::Desecrated | Kind::Crafted)) => {
            let l = f.label.to_lowercase();
            let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
            if has_total
                && has(&[
                    "к сопротивлению огню",
                    "к сопротивлению холоду",
                    "к сопротивлению молнии",
                    "to fire resistance",
                    "to cold resistance",
                    "to lightning resistance",
                ])
            {
                return None; // already inside the total
            }
            if armour
                && has(&[
                    "броне",
                    "брони",
                    "уклонени",
                    "энергетического щита",
                    "armour",
                    "evasion",
                    "energy shield",
                ])
            {
                return None; // already inside the defence value
            }
            if martial
                && has(&[
                    "физического урона",
                    "скорости атаки",
                    "добавляет от",
                    "physical damage",
                    "attack speed",
                    "adds ",
                ])
            {
                return None; // already inside the damage value
            }
            if has(&[
                "к уровню всех",
                "скорости передвижения",
                "к духу",
                "to level of all",
                "movement speed",
                "to spirit",
            ]) {
                return Some(1);
            }
            if has(&[
                "к максимуму здоровья",
                "к сопротивлению хаосу",
                "скорости сотворения чар",
                "to maximum life",
                "to chaos resistance",
                "increased cast speed",
            ]) {
                return Some(4);
            }
            if has(&[
                "радиуса обзора",
                "порогу",
                "регенераци",
                "light radius",
                "threshold",
                "regeneration",
            ]) {
                return None;
            }
            f.tier.map(|t| if t <= 3 { 4 + t } else { WEAK + t })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Mod, Rarity};
    use crate::statdb::{Kind, StatMatch};

    #[test]
    fn pure_elemental_weapon_keeps_crit_and_aps() {
        let it = Item {
            rarity: Rarity::Rare,
            base: "Crackling Quarterstaff".into(),
            ele_dps: Some(420.0),
            crit: Some(11.5),
            aps: Some(1.6),
            ..Item::default()
        };
        let s = Search::new(&it, 90);
        let props: Vec<&str> = s
            .filters
            .iter()
            .filter_map(|f| match &f.target {
                Target::Property(_, key) => Some(*key),
                _ => None,
            })
            .collect();
        assert!(props.contains(&"crit"), "{props:?}");
        assert!(props.contains(&"aps"), "{props:?}");
    }

    #[test]
    fn minion_resistance_is_not_folded_into_player_total() {
        let mk = |text: &str, value: f64| Mod {
            kind: Kind::Explicit,
            affix: None,
            text: text.into(),
            tier: None,
            stat: Some(StatMatch {
                ids: vec!["explicit.x".into()],
                value: Some(value),
                range: None,
            }),
        };
        let it = Item {
            rarity: Rarity::Rare,
            mods: vec![
                mk("+30% к сопротивлению огню", 30.0),
                mk("Приспешники имеют +25% к сопротивлению всем стихиям", 25.0),
                mk("Minions have +20% to all Elemental Resistances", 20.0),
                mk("Bonded: +15% to Fire Resistance", 15.0),
            ],
            ..Item::default()
        };
        let s = Search::new(&it, 90);
        assert!(
            !s.filters.iter().any(|f| f.tag == Tag::Total),
            "only one player resistance line should not create a total filter"
        );
    }
}
