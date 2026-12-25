//! Currency rates from poe.ninja, refreshed at most once an hour.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::http::{Client, encode};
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

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Rates {
    pub league: String,
    pub updated: u64,
    /// Exalted orbs per divine orb.
    pub exalted_per_divine: f64,
    /// Trade id -> price in divine orbs.
    pub divine: HashMap<String, f64>,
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
        if out.divine.contains_key("chaos") && out.exalted_per_divine > 0.0 {
            Ok(out)
        } else {
            Err(problem.unwrap_or_else(|| "poe.ninja пока не знает цен этой лиги".into()))
        }
    }

    fn add(&mut self, p: Page) {
        // Values are quoted in `primary`; convert if it is ever not divine.
        let per_divine = if p.core.primary == "divine" {
            1.0
        } else {
            p.core.rates.get("divine").copied().unwrap_or(0.0)
        };
        for l in p.lines {
            if let Some(v) = l.value.filter(|v| *v > 0.0) {
                self.divine.insert(l.id, v * per_divine);
            }
        }
        if let Some(d) = self.divine.get("exalted") {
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
}
