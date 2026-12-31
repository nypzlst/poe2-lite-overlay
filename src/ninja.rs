//! Currency rates from poe.ninja, refreshed at most once an hour.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::http::{Client, encode};
use crate::store;
use crate::trade::now;

pub const HOST: &str = "poe.ninja";
pub const MAX_AGE: u64 = 3600;

/// Categories whose ids match the trade site's currency ids.
const TYPES: [&str; 14] = [
    "Currency",
    "Fragments",
    "Abyss",
    "Essences",
    "Runes",
    "Ritual",
    "Expedition",
    "Delirium",
    "Breach",
    "UncutGems",
    "SoulCores",
    "Idols",
    "Verisium",
    "Forgemarks",
];

/// Ten of the first turn into one of the second.
const SHARDS: [(&str, &str); 4] = [
    ("transmutation-shard", "transmute"),
    ("chance-shard", "chance"),
    ("regal-shard", "regal"),
    ("artificers-shard", "artificers"),
];

const MAX_HISTORY_DAYS: usize = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RateDay {
    /// `YYYY-MM-DD`
    pub date: String,
    pub chaos_per_divine: f64,
    pub exalted_per_divine: f64,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateHistory {
    pub league: String,
    pub days: Vec<RateDay>,
}

impl RateHistory {
    pub fn cached() -> Self {
        store::load_cached("rates-history.json").unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = store::save_cached("rates-history.json", self);
    }

    pub fn record(&mut self, date: &str, rates: &Rates) -> bool {
        let Some(chaos_per_divine) = rates.chaos_per_divine() else {
            return false;
        };
        if rates.league.is_empty()
            || !rates.exalted_per_divine.is_finite()
            || rates.exalted_per_divine <= 0.0
        {
            return false;
        }
        if self.league != rates.league {
            self.league.clone_from(&rates.league);
            self.days.clear();
        }
        let day = RateDay {
            date: date.to_owned(),
            chaos_per_divine,
            exalted_per_divine: rates.exalted_per_divine,
        };
        if let Some(existing) = self.days.iter_mut().find(|d| d.date == date) {
            *existing = day;
        } else {
            self.days.push(day);
            self.days.sort_by(|a, b| a.date.cmp(&b.date));
        }
        if self.days.len() > MAX_HISTORY_DAYS {
            let extra = self.days.len() - MAX_HISTORY_DAYS;
            self.days.drain(..extra);
        }
        true
    }

    /// Percent change over up to the last 7 recorded days, plus calendar day span.
    pub fn change_pct(&self, pick: fn(&RateDay) -> f64) -> Option<(f64, usize)> {
        if self.days.len() < 2 {
            return None;
        }
        let span = self.days.len().min(7);
        let first_day = &self.days[self.days.len() - span];
        let last_day = self.days.last()?;
        let first = pick(first_day);
        let last = pick(last_day);
        if first <= 0.0 || !first.is_finite() || !last.is_finite() {
            return None;
        }
        let cal_days = day_number(&last_day.date)
            .zip(day_number(&first_day.date))
            .and_then(|(b, a)| usize::try_from(b - a).ok())
            .filter(|&d| d > 0)
            .unwrap_or(span - 1);
        Some(((last - first) / first * 100.0, cal_days))
    }
}

/// Days since Unix epoch for `YYYY-MM-DD` (Howard Hinnant's civil calendar algorithm).
fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rates {
    pub league: String,
    pub updated: u64,
    /// Exalted orbs per divine orb.
    pub exalted_per_divine: f64,
    /// Trade id -> price in divine orbs.
    pub divine: HashMap<String, f64>,
    /// Trade id -> 7-day price change percent from poe.ninja sparkline.
    pub change_7d: HashMap<String, f64>,
    /// True when some poe.ninja categories failed during `load()`.
    #[serde(skip)]
    pub partial: bool,
}

/// What sums are shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    /// Whatever people would name such a price in.
    #[default]
    Auto,
    Exalted,
    Chaos,
    Divine,
}

impl Unit {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Exalted, Self::Chaos, Self::Divine];

    /// For what the player owns or has earned: left to itself, the program
    /// counts that in chaos orbs, while cheap things are priced in exalted.
    pub fn for_total(self, ex: f64, rates: &Rates) -> Self {
        match self {
            Self::Auto if ex.abs() < rates.exalted_per_divine => Self::Chaos,
            u => u,
        }
    }

    /// Trade id of the currency for this sum and its price in exalted orbs.
    pub fn of(self, ex: f64, rates: &Rates) -> (&'static str, f64) {
        let price = |id: &'static str| (id, rates.exalted(id).unwrap_or(0.0));
        let (chaos, divine) = (price("chaos"), ("divine", rates.exalted_per_divine));
        let pick = match self {
            Self::Auto if divine.1 > 0.0 && ex.abs() >= divine.1 => divine,
            Self::Auto if chaos.1 > 1.0 && ex.abs() >= 3.0 * chaos.1 => chaos,
            Self::Chaos => chaos,
            Self::Divine => divine,
            Self::Auto | Self::Exalted => ("exalted", 1.0),
        };
        // Without rates there is nothing to convert to.
        if pick.1 > 0.0 { pick } else { ("exalted", 1.0) }
    }
}

#[derive(Deserialize)]
struct Page {
    core: Core,
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Core {
    rates: HashMap<String, f64>,
    primary: String,
}

#[derive(Deserialize)]
struct Sparkline {
    #[serde(rename = "totalChange")]
    total_change: Option<f64>,
}

#[derive(Deserialize)]
struct Line {
    id: String,
    #[serde(rename = "primaryValue")]
    value: Option<f64>,
    #[serde(default)]
    sparkline: Option<Sparkline>,
}

impl Rates {
    pub fn fresh(&self, league: &str) -> bool {
        self.league == league && now().saturating_sub(self.updated) < MAX_AGE
    }

    /// Price of one unit in exalted orbs.
    pub fn exalted(&self, id: &str) -> Option<f64> {
        if id == "exalted" {
            return Some(1.0);
        }
        self.divine.get(id).map(|d| d * self.exalted_per_divine)
    }

    /// Chaos orbs per 1 divine orb.
    pub fn chaos_per_divine(&self) -> Option<f64> {
        self.divine
            .get("chaos")
            .copied()
            .filter(|&c| c.is_finite() && c > 0.0)
            .map(|c| 1.0 / c)
            .filter(|&v| v.is_finite() && v > 0.0)
    }

    /// Exalted orbs per 1 chaos orb.
    pub fn exalted_per_chaos(&self) -> Option<f64> {
        self.exalted("chaos").filter(|&c| c.is_finite() && c > 0.0)
    }

    /// 7-day price trend (%) reported by poe.ninja sparkline, if available.
    pub fn change_7d(&self, id: &str) -> Option<f64> {
        self.change_7d.get(id).copied().filter(|v| v.is_finite())
    }

    /// Returns `(next_tier_id, net_gain_in_exalted)` when reforging 3 units of
    /// `id` at the Reforging Bench yields a next-tier essence/rune worth more
    /// than 3 units of `id` (by at least 0.5 exalted).
    pub fn reforge_gain(&self, id: &str) -> Option<(String, f64)> {
        let next = next_reforge_tier(id)?;
        let cur = self.exalted(id).filter(|v| v.is_finite() && *v > 0.0)?;
        let up = self.exalted(&next).filter(|v| v.is_finite() && *v > 0.0)?;
        let gain = up - cur * 3.0;
        (gain >= 0.5).then_some((next, gain))
    }

    /// Preserves categories from a previous same-league cache when a partial
    /// poe.ninja fetch missed some overview endpoints (e.g. due to 429).
    pub fn merge_missing(&mut self, previous: &Self) {
        if previous.league != self.league {
            return;
        }
        for (id, &val) in &previous.divine {
            if val.is_finite() && val > 0.0 {
                self.divine.entry(id.clone()).or_insert(val);
            }
        }
        for (id, &pct) in &previous.change_7d {
            if pct.is_finite() {
                self.change_7d.entry(id.clone()).or_insert(pct);
            }
        }
        self.cap_shards();
    }

    pub fn load(http: &Client, league: &str) -> Result<Self, String> {
        let mut out = Self {
            league: league.into(),
            updated: now(),
            ..Self::default()
        };
        let mut problem = None;
        for t in TYPES {
            let path = format!(
                "/poe2/api/economy/exchange/current/overview?league={}&type={t}",
                encode(league)
            );
            let r = match http.get(HOST, &path) {
                Ok(r) if r.status == 200 => r,
                Ok(r) => {
                    problem = Some(format!("poe.ninja ответил {}", r.status));
                    // Being told off once is enough: do not hammer the rest.
                    if matches!(r.status, 403 | 429) {
                        break;
                    } else {
                        continue;
                    }
                }
                Err(e) => {
                    problem = Some(e);
                    break;
                }
            };
            match serde_json::from_slice::<Page>(&r.body) {
                Ok(p) => out.add(p),
                Err(e) => problem = Some(format!("Непонятный ответ poe.ninja: {e}")),
            }
        }
        out.cap_shards();
        if out.divine.contains_key("chaos")
            && out.exalted_per_divine.is_finite()
            && out.exalted_per_divine > 0.0
        {
            if problem.is_some() {
                // Retry partial fetches in 5 minutes instead of caching them for a full hour.
                out.partial = true;
                out.updated = now().saturating_sub(MAX_AGE.saturating_sub(300));
            }
            Ok(out)
        } else {
            Err(problem.unwrap_or_else(|| "poe.ninja пока не знает цен этой лиги".into()))
        }
    }

    /// The rates of the last time, which an older version may have saved.
    pub fn cached() -> Self {
        let mut r: Self = store::load_cached("rates.json").unwrap_or_default();
        r.cap_shards();
        r
    }

    /// Hardly anyone trades shards, so their rates are off by several times.
    fn cap_shards(&mut self) {
        for (shard, orb) in SHARDS {
            if let Some(orb) = self.divine.get(orb).copied()
                && let Some(v) = self.divine.get_mut(shard)
            {
                *v = v.min(orb / 10.0);
            }
        }
    }

    fn add(&mut self, p: Page) {
        // Values are quoted in `primary`; convert if it is ever not divine.
        let per_divine = if p.core.primary == "divine" {
            1.0
        } else {
            match p
                .core
                .rates
                .get("divine")
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
            {
                Some(v) => v,
                None => return,
            }
        };
        if !p.core.primary.is_empty() && p.core.primary != "divine" {
            self.divine.insert(p.core.primary, per_divine);
        }
        for l in p.lines {
            if let Some(v) = l.value.filter(|v| v.is_finite() && *v > 0.0) {
                let in_div = v * per_divine;
                if in_div.is_finite() && in_div > 0.0 {
                    if let Some(pct) = l
                        .sparkline
                        .and_then(|s| s.total_change)
                        .filter(|v| v.is_finite())
                    {
                        self.change_7d.insert(l.id.clone(), pct);
                    }
                    self.divine.insert(l.id, in_div);
                }
            }
        }
        if let Some(&d) = self
            .divine
            .get("exalted")
            .filter(|d| d.is_finite() && **d > 0.0)
        {
            let ex_per_div = 1.0 / d;
            if ex_per_div.is_finite() && ex_per_div > 0.0 {
                self.exalted_per_divine = ex_per_div;
            }
        }
        self.divine.entry("divine".into()).or_insert(1.0);
    }
}

/// Next tier produced by the PoE 2 Reforging Bench (3 of `id` -> 1 of next).
fn next_reforge_tier(id: &str) -> Option<String> {
    if let Some(rest) = id.strip_prefix("lesser-essence-of-") {
        return Some(format!("essence-of-{rest}"));
    }
    if let Some(rest) = id.strip_prefix("essence-of-") {
        return Some(format!("greater-essence-of-{rest}"));
    }
    if let Some(rest) = id.strip_prefix("greater-essence-of-") {
        return Some(format!("perfect-essence-of-{rest}"));
    }
    if let Some(rest) = id.strip_prefix("lesser-").filter(|r| r.ends_with("-rune")) {
        return Some(rest.to_owned());
    }
    if id.ends_with("-rune") && !id.starts_with("greater-") && !id.starts_with("perfect-") {
        return Some(format!("greater-{id}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_exalted() {
        let p: Page = serde_json::from_str(
            r#"{"core":{"rates":{"exalted":314.8},"primary":"divine"},
                "lines":[{"id":"exalted","primaryValue":0.003177},{"id":"chaos","primaryValue":0.04053},{"id":"x","primaryValue":null}]}"#,
        )
        .unwrap();
        let mut r = Rates::default();
        r.add(p);
        assert_eq!(r.exalted("exalted"), Some(1.0));
        assert!((r.exalted("chaos").unwrap() - 12.757).abs() < 0.01);
        assert!((r.exalted("divine").unwrap() - 314.76).abs() < 0.01);
        assert_eq!(r.exalted("x"), None);
    }

    #[test]
    fn a_shard_costs_no_more_than_a_tenth_of_its_orb() {
        let of = |v: &[(&str, f64)]| Rates {
            divine: v.iter().map(|(i, p)| ((*i).to_owned(), *p)).collect(),
            ..Rates::default()
        };
        let mut r = of(&[
            ("transmute", 0.001),
            ("transmutation-shard", 0.005),
            ("chance", 0.05),
            ("chance-shard", 0.004),
            ("regal-shard", 0.002),
        ]);
        r.cap_shards();
        assert_eq!(r.divine["transmutation-shard"], 0.0001);
        // Cheaper than that is fine, and without the orb nothing is known.
        assert_eq!(r.divine["chance-shard"], 0.004);
        assert_eq!(r.divine["regal-shard"], 0.002);
    }

    #[test]
    fn non_divine_primary_and_missing_divine_rate_are_handled_safely() {
        // Missing divine rate for a non-divine primary must not produce inf/NaN.
        let bad: Page = serde_json::from_str(
            r#"{"core":{"rates":{},"primary":"exalted"},
                "lines":[{"id":"chaos","primaryValue":10.0}]}"#,
        )
        .unwrap();
        let mut r = Rates::default();
        r.add(bad);
        assert_eq!(r.exalted_per_divine, 0.0);
        assert!(r.divine.is_empty());

        // Valid exalted-primary response inserts exalted itself and converts properly.
        let ex: Page = serde_json::from_str(
            r#"{"core":{"rates":{"divine":0.005},"primary":"exalted"},
                "lines":[{"id":"chaos","primaryValue":10.0}]}"#,
        )
        .unwrap();
        let mut r = Rates::default();
        r.add(ex);
        assert!((r.exalted_per_divine - 200.0).abs() < 0.01);
        assert!((r.exalted("exalted").unwrap() - 1.0).abs() < 0.001);
        assert!((r.exalted("chaos").unwrap() - 10.0).abs() < 0.01);
        assert!((r.exalted("divine").unwrap() - 200.0).abs() < 0.01);
    }

    #[test]
    fn rate_history_tracks_calendar_days_and_handles_rollback() {
        let mk = |league: &str, c_per_d: f64, ex_per_d: f64| Rates {
            league: league.into(),
            exalted_per_divine: ex_per_d,
            divine: [("chaos".into(), 1.0 / c_per_d)].into(),
            ..Rates::default()
        };
        let mut h = RateHistory::default();
        assert!(h.record("2026-12-28", &mk("L1", 20.0, 360.0)));
        assert!(h.change_pct(|d| d.chaos_per_divine).is_none());
        assert!(h.record("2026-12-30", &mk("L1", 14.0, 380.0)));
        let (pct, span) = h.change_pct(|d| d.chaos_per_divine).unwrap();
        assert_eq!(span, 2, "2026-12-28 to 2026-12-30 is 2 calendar days");
        assert!((pct + 30.0).abs() < 0.01);
        // Clock rollback to an existing date updates in place instead of duplicating.
        assert!(h.record("2026-12-28", &mk("L1", 28.0, 360.0)));
        assert_eq!(h.days.len(), 2);
        let (pct, span) = h.change_pct(|d| d.chaos_per_divine).unwrap();
        assert_eq!(span, 2);
        assert!((pct + 50.0).abs() < 0.01);
        // Switching league resets history.
        assert!(h.record("2026-12-31", &mk("L2", 25.0, 400.0)));
        assert_eq!(h.days.len(), 1);
        assert_eq!(h.league, "L2");
    }

    #[test]
    fn partial_rates_merge_missing_from_same_league_only() {
        let prev = Rates {
            league: "L1".into(),
            exalted_per_divine: 300.0,
            divine: [("chaos".into(), 0.05), ("essence-a".into(), 0.1)].into(),
            ..Rates::default()
        };
        let mut fresh = Rates {
            league: "L1".into(),
            exalted_per_divine: 320.0,
            divine: [("chaos".into(), 0.04)].into(),
            partial: true,
            ..Rates::default()
        };
        fresh.merge_missing(&prev);
        assert_eq!(fresh.divine.get("chaos"), Some(&0.04));
        assert_eq!(fresh.divine.get("essence-a"), Some(&0.1));
        // Different league must not bleed through.
        let mut other = Rates {
            league: "L2".into(),
            exalted_per_divine: 200.0,
            divine: [("chaos".into(), 0.05)].into(),
            partial: true,
            ..Rates::default()
        };
        other.merge_missing(&prev);
        assert!(!other.divine.contains_key("essence-a"));
    }

    #[test]
    fn sparkline_7d_change_and_3to1_reforge_gain() {
        let p: Page = serde_json::from_str(
            r#"{"core":{"rates":{"exalted":100.0},"primary":"divine"},
                "lines":[
                    {"id":"exalted","primaryValue":0.01,"sparkline":{"totalChange":0.0}},
                    {"id":"lesser-essence-of-haste","primaryValue":0.02,"sparkline":{"totalChange":-12.5}},
                    {"id":"essence-of-haste","primaryValue":0.10,"sparkline":{"totalChange":18.4}},
                    {"id":"lesser-iron-rune","primaryValue":0.01},
                    {"id":"iron-rune","primaryValue":0.02}
                ]}"#,
        )
        .unwrap();
        let mut r = Rates::default();
        r.add(p);
        assert_eq!(r.change_7d("essence-of-haste"), Some(18.4));
        assert_eq!(r.change_7d("lesser-essence-of-haste"), Some(-12.5));
        let (next, gain) = r.reforge_gain("lesser-essence-of-haste").unwrap();
        assert_eq!(next, "essence-of-haste");
        assert!((gain - 4.0).abs() < 0.01);
        assert!(r.reforge_gain("lesser-iron-rune").is_none());
    }
}
