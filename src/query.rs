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
    /// True for inverted (`reduced` -> negative `increased`) stats where the
    /// filter bound must be sent as `max` instead of `min`.
    pub inverted: bool,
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

/// Maximum query complexity accepted by pathofexile.com without logging in.
pub const BUDGET: usize = 4;
/// Comfortable default complexity cap when signed in via `POESESSID`.
pub const BUDGET_AUTH: usize = 30;
const MAX_DEFAULT: usize = 5;
/// Scores from here on are only used when nothing better is left.
const WEAK: u32 = 20;

pub fn budget(logged_in: bool) -> usize {
    if logged_in { BUDGET_AUTH } else { BUDGET }
}

/// Slightly below the actual value, so close alternatives are found too.
/// For negative (inverted) values, relaxes towards zero so stronger reductions
/// (`<= max`) remain included.
pub fn relaxed(v: f64, percent: u32) -> f64 {
    if v.abs() <= 10.0 && v.fract() == 0.0 {
        return v;
    }
    if v < 0.0 {
        let m = v * (f64::from(percent) / 100.0);
        return if v.fract() == 0.0 || m.abs() >= 20.0 {
            m.ceil()
        } else {
            (m * 10.0).ceil() / 10.0
        };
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
        Self::for_item(it, percent, false)
    }

    pub fn for_item(it: &Item, percent: u32, logged_in: bool) -> Self {
        let known = it.base_known.then(|| it.base.clone());
        let mut s = Self {
            name: None,
            base: known,
            category: it.category,
            rarity: None,
            same_base: true,
            // Without login `misc_filters.corrupted` alone uses 2 of 4 slots,
            // so enable it automatically only when authenticated.
            hide_corrupted: logged_in && !it.corrupted,
            waystone_tier: it.waystone_tier,
            filters: vec![],
        };
        if it.rarity == Rarity::Unique {
            if !it.unidentified && it.name.is_some() {
                s.name.clone_from(&it.name);
            } else {
                // Unidentified uniques have no name, so keep rarity filter.
                s.rarity = Some("unique");
            }
        } else if it.ilvl.is_some() {
            // A plain tablet costs several times less than a rare one. For rare
            // gear without login, omitting `rarity: rare` leaves room for an
            // extra stat within the site's unauthenticated complexity cap.
            s.rarity = match it.rarity {
                Rarity::Normal => Some("normal"),
                Rarity::Magic => Some("magic"),
                Rarity::Rare if logged_in || it.is_tablet() => Some("rare"),
                _ => None,
            };
        }
        if it.rarity == Rarity::Rare && s.category.is_some() && it.waystone_tier.is_none() {
            s.same_base = false;
        }
        s.add_properties(it, percent);
        s.add_totals(it, percent);
        s.add_mods(it, percent);
        s.choose_defaults(it, budget(logged_in));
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
            inverted: false,
        });
    }

    fn add_properties(&mut self, it: &Item, p: u32) {
        const EQ: &str = "equipment_filters";
        let kinds = usize::from(it.phys_dps.is_some())
            + usize::from(it.ele_dps.is_some())
            + usize::from(it.chaos_dps.is_some());
        let total = (kinds >= 2 || it.chaos_dps.is_some())
            .then(|| it.total_dps())
            .flatten();
        self.property(EQ, "dps", "Урон в секунду", total, p);
        self.property(EQ, "pdps", "Физический урон в секунду", it.phys_dps, p);
        self.property(EQ, "edps", "Стихийный урон в секунду", it.ele_dps, p);
        let has_dps = it.total_dps().is_some();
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
        if it.rarity == Rarity::Gem {
            self.property(
                "misc_filters",
                "gem_sockets",
                "Гнёзда камня",
                Some(f64::from(it.sockets)),
                100,
            );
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
                EQ,
                "rune_sockets",
                "Гнёзда",
                Some(f64::from(it.sockets)),
                100,
            );
            self.property(
                "type_filters",
                "quality",
                "Качество",
                it.quality.map(f64::from),
                100,
            );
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
                inverted: false,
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
                inverted: stat.value.is_some_and(|v| v < 0.0),
            });
        }
    }

    /// Approximate filter complexity under pathofexile.com's unauthenticated
    /// limit (`BUDGET`). Non-`type_filters` groups cost 1 for the group plus 1
    /// per filter inside it.
    pub fn complexity(&self) -> usize {
        let mut cost = 0usize;
        let by_base = self.base.is_some() && (self.same_base || self.category.is_none());
        if self.name.is_some() {
            cost += 1;
        }
        if by_base || self.category.is_some() {
            cost += 1;
        }
        if self.rarity.is_some() {
            cost += 1;
        }
        let mut extra_groups: Vec<&str> = vec![];
        let mut prop_cost = |group: &'static str| -> usize {
            if group != "type_filters" && !extra_groups.contains(&group) {
                extra_groups.push(group);
                2
            } else {
                1
            }
        };
        if self.waystone_tier.is_some() {
            cost += prop_cost("map_filters");
        }
        if self.hide_corrupted {
            cost += prop_cost("misc_filters");
        }
        for f in self.filters.iter().filter(|f| f.on) {
            match &f.target {
                Target::Property(group, _) => cost += prop_cost(group),
                Target::Stat(ids) if ids.len() > 1 => cost += ids.len() + 1,
                Target::Stat(_) => cost += 1,
            }
        }
        cost
    }

    fn try_tick(&mut self, idx: usize, limit: usize) -> bool {
        self.filters[idx].on = true;
        if self.complexity() <= limit {
            true
        } else {
            self.filters[idx].on = false;
            false
        }
    }

    /// Ticks what usually makes the price while staying within `limit`.
    fn choose_defaults(&mut self, it: &Item, limit: usize) {
        // Charges left: a used tablet is worth less than a new one.
        if it.is_tablet() {
            for i in 0..self.filters.len() {
                if self.filters[i].tag == Tag::Mod(Kind::Implicit) {
                    self.try_tick(i, limit);
                }
            }
        }
        if it.rarity == Rarity::Gem {
            for want in ["Уровень камня", "Гнёзда камня", "Качество"]
            {
                let tick = match want {
                    "Уровень камня" => true,
                    "Гнёзда камня" => it.sockets >= 5,
                    "Качество" => it.quality.is_some_and(|q| q >= 20),
                    _ => false,
                };
                if tick && let Some(i) = self.filters.iter().position(|f| f.label == want) {
                    self.try_tick(i, limit);
                }
            }
            return;
        }
        if matches!(it.rarity, Rarity::Normal | Rarity::Magic)
            && !it.is_waystone()
            && !it.is_tablet()
        {
            if it.quality.is_some_and(|q| q > 20)
                && let Some(i) = self.filters.iter().position(|f| f.label == "Качество")
            {
                self.try_tick(i, limit);
            }
            let max_s = it.normal_max_sockets();
            if max_s > 0
                && it.sockets > max_s
                && let Some(i) = self.filters.iter().position(|f| f.label == "Гнёзда")
            {
                self.try_tick(i, limit);
            }
            if it.ilvl.is_some_and(|l| l >= 81)
                && let Some(i) = self
                    .filters
                    .iter()
                    .position(|f| f.label == "Уровень предмета")
            {
                self.try_tick(i, limit);
            }
            return;
        }
        if it.rarity != Rarity::Rare || it.unidentified || it.waystone_tier.is_some() {
            return;
        }
        let cat = it.category.unwrap_or("");
        let armour = cat.starts_with("armour.");
        let martial = it.total_dps().is_some();
        let extra_sockets =
            !it.corrupted && it.normal_max_sockets() > 0 && it.sockets > it.normal_max_sockets();
        let has_total = self.filters.iter().any(|f| f.tag == Tag::Total);
        let mut ranked: Vec<(u32, usize)> = self
            .filters
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                score(f, armour, martial, has_total, extra_sockets).map(|s| (s, i))
            })
            .collect();
        ranked.sort_unstable();
        // Weak mods only help to fill up a search that would be too broad.
        let strong = ranked.iter().filter(|(s, _)| *s < WEAK).count();
        let mut ticked = 0usize;
        let cap = strong.clamp(3, MAX_DEFAULT);
        for &(_, i) in &ranked {
            if ticked >= cap {
                break;
            }
            if self.try_tick(i, limit) {
                ticked += 1;
            }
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
            let value = match (f.min, f.inverted) {
                (Some(m), true) => json!({"max": m}),
                (Some(m), false) => json!({"min": m}),
                (None, _) => json!({}),
            };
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
fn score(
    f: &Filter,
    armour: bool,
    martial: bool,
    has_total: bool,
    extra_sockets: bool,
) -> Option<u32> {
    match (&f.target, f.tag) {
        (Target::Property(_, id), _) => match *id {
            "dps" if martial => Some(0),
            "pdps" | "edps" if martial && f.value >= Some(100.0) => Some(1),
            "ar" | "ev" | "es" | "ward" if armour && f.value >= Some(60.0) => Some(5),
            "quality" if f.value > Some(20.0) => Some(5),
            "rune_sockets" if extra_sockets => Some(5),
            _ => None,
        },
        (_, Tag::Total) => Some(2),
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

    #[test]
    fn default_searches_stay_within_unauthenticated_budget() {
        // Normal tablet with implicit charges remaining.
        let tablet = Item {
            category: Some("map.tablet"),
            rarity: Rarity::Normal,
            base: "Заражённая плитка".into(),
            base_known: true,
            ilvl: Some(80),
            mods: vec![Mod {
                kind: Kind::Implicit,
                affix: None,
                tier: None,
                text: "Добавляет Заражение на карту\nОсталось зарядов - 10".into(),
                stat: Some(StatMatch {
                    ids: vec!["implicit.stat_4041853756".into()],
                    value: Some(10.0),
                    range: None,
                }),
            }],
            ..Item::default()
        };
        let s = Search::new(&tablet, 90);
        assert!(!s.hide_corrupted);
        assert!(s.complexity() <= BUDGET, "tablet cost={}", s.complexity());

        // Unique amulet.
        let unique = Item {
            category: Some("accessory.amulet"),
            rarity: Rarity::Unique,
            name: Some("Медальон твёрдого шага".into()),
            base: "Амулет с нефритом".into(),
            base_known: true,
            ilvl: Some(81),
            ..Item::default()
        };
        let s = Search::new(&unique, 90);
        assert!(s.complexity() <= BUDGET, "unique cost={}", s.complexity());

        // Rare ring with 5 strong explicit mods must still stay <= BUDGET.
        let mk = |id: &str, text: &str, value: f64| Mod {
            kind: Kind::Explicit,
            affix: None,
            tier: Some(1),
            text: text.into(),
            stat: Some(StatMatch {
                ids: vec![id.into()],
                value: Some(value),
                range: None,
            }),
        };
        let ring = Item {
            category: Some("accessory.ring"),
            rarity: Rarity::Rare,
            base: "Iron Ring".into(),
            base_known: true,
            ilvl: Some(80),
            mods: vec![
                mk("explicit.a", "+90 to maximum Life", 90.0),
                mk("explicit.b", "+35% to Chaos Resistance", 35.0),
                mk("explicit.c", "+40% to Fire Resistance", 40.0),
                mk("explicit.d", "+40% to Cold Resistance", 40.0),
                mk("explicit.e", "+20% increased Cast Speed", 20.0),
            ],
            ..Item::default()
        };
        let s = Search::new(&ring, 90);
        assert!(s.complexity() <= BUDGET, "rare cost={}", s.complexity());

        // Signed-in search gets rarity, hide_corrupted, and full default mods.
        let auth = Search::for_item(&ring, 90, true);
        assert!(auth.hide_corrupted);
        assert_eq!(auth.rarity, Some("rare"));
        assert!(auth.filters.iter().filter(|f| f.on).count() >= 4);
        assert!(auth.complexity() <= BUDGET_AUTH);
    }

    #[test]
    fn inverted_reduced_stats_use_max_and_relax_toward_zero() {
        let it = Item {
            rarity: Rarity::Rare,
            category: Some("accessory.ring"),
            base: "Gold Ring".into(),
            base_known: true,
            mods: vec![Mod {
                kind: Kind::Explicit,
                affix: None,
                tier: Some(1),
                text: "20% reduced Attribute Requirements".into(),
                stat: Some(StatMatch {
                    ids: vec!["explicit.req".into()],
                    value: Some(-20.0),
                    range: None,
                }),
            }],
            ..Item::default()
        };
        let mut s = Search::new(&it, 90);
        let f = s.filters.iter_mut().find(|f| f.inverted).unwrap();
        assert_eq!(f.min, Some(-18.0));
        f.on = true;
        let b = s.body("securable");
        assert_eq!(b["query"]["stats"][0]["filters"][0]["value"]["max"], -18.0);
        assert!(b["query"]["stats"][0]["filters"][0]["value"]["min"].is_null());
    }

    #[test]
    fn gems_use_gem_sockets_and_exceptional_bases_auto_tick_quality_and_sockets() {
        let gem = Item {
            rarity: Rarity::Gem,
            category: Some("gem.activegem"),
            base: "Spark".into(),
            base_known: true,
            level: Some(20),
            quality: Some(20),
            sockets: 5,
            ..Item::default()
        };
        let s = Search::for_item(&gem, 90, true);
        let b = s.body("securable");
        assert_eq!(
            b["query"]["filters"]["misc_filters"]["filters"]["gem_sockets"]["min"],
            5.0
        );
        assert_eq!(
            b["query"]["filters"]["misc_filters"]["filters"]["gem_level"]["min"],
            20.0
        );
        assert_eq!(
            b["query"]["filters"]["type_filters"]["filters"]["quality"]["min"],
            20.0
        );

        let base = Item {
            rarity: Rarity::Normal,
            category: Some("armour.chest"),
            base: "Expert Hexer's Robe".into(),
            base_known: true,
            ilvl: Some(82),
            quality: Some(24),
            sockets: 3,
            ..Item::default()
        };
        assert!(base.is_exceptional());
        let s = Search::for_item(&base, 90, true);
        let on: Vec<&str> = s
            .filters
            .iter()
            .filter(|f| f.on)
            .map(|f| f.label.as_str())
            .collect();
        assert!(on.contains(&"Качество"), "{on:?}");
        assert!(on.contains(&"Гнёзда"), "{on:?}");
        assert!(on.contains(&"Уровень предмета"), "{on:?}");
    }

    #[test]
    fn pure_chaos_weapon_gets_dps_crit_and_aps() {
        let it = Item {
            rarity: Rarity::Rare,
            category: Some("weapon.bow"),
            base: "Cultist Bow".into(),
            chaos_dps: Some(320.0),
            crit: Some(8.5),
            aps: Some(1.4),
            ..Item::default()
        };
        let s = Search::new(&it, 90);
        let props: Vec<&str> = s
            .filters
            .iter()
            .filter_map(|f| match &f.target {
                Target::Property(_, k) => Some(*k),
                _ => None,
            })
            .collect();
        assert!(props.contains(&"dps"), "{props:?}");
        assert!(props.contains(&"crit"), "{props:?}");
        assert!(props.contains(&"aps"), "{props:?}");
    }
}
