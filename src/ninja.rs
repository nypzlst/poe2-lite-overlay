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
        match self.days.last_mut() {
            Some(last) if last.date == date => *last = day,
            _ => self.days.push(day),
        }
        if self.days.len() > MAX_HISTORY_DAYS {
            let extra = self.days.len() - MAX_HISTORY_DAYS;
            self.days.drain(..extra);
        }
        true
    }

    /// Percent change over up to the last 7 recorded days, plus day count.
    pub fn change_pct(&self, pick: fn(&RateDay) -> f64) -> Option<(f64, usize)> {
        if self.days.len() < 2 {
            return None;
        }
        let span = self.days.len().min(7);
        let first = pick(&self.days[self.days.len() - span]);
        let last = pick(self.days.last()?);
        if first <= 0.0 || !first.is_finite() || !last.is_finite() {
            return None;
        }
        Some(((last - first) / first * 100.0, span - 1))
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Rates {
    pub league: String,
    pub updated: u64,
    /// Exalted orbs per divine orb.
    pub exalted_per_divine: f64,
    /// Trade id -> price in divine orbs.
    pub divine: HashMap<String, f64>,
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
struct Line {
    id: String,
    #[serde(rename = "primaryValue")]
    value: Option<f64>,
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
    }

    /// Exalted orbs per 1 chaos orb.
    pub fn exalted_per_chaos(&self) -> Option<f64> {
        self.exalted("chaos").filter(|&c| c.is_finite() && c > 0.0)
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
                    self.divine.insert(l.id, in_div);
                }
            }
        }
        if let Some(&d) = self
            .divine
            .get("exalted")
            .filter(|d| d.is_finite() && **d > 0.0)
        {
            self.exalted_per_divine = 1.0 / d;
        }
        self.divine.entry("divine".into()).or_insert(1.0);
    }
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
    fn rate_history_tracks_days_and_percent_change() {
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
        assert_eq!(span, 1);
        assert!((pct + 30.0).abs() < 0.01);
        // Switching league resets history.
        assert!(h.record("2026-12-31", &mk("L2", 25.0, 400.0)));
        assert_eq!(h.days.len(), 1);
        assert_eq!(h.league, "L2");
    }
}
