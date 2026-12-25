//! What the stash is worth: counted currency tab, kept items, daily history.

use serde::{Deserialize, Serialize};

use crate::ninja::Rates;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Price {
    /// Follows the poe.ninja rate of this currency id.
    Rate(String),
    /// Price seen on the trade site when the item was added.
    Fixed { amount: f64, currency: String },
}

impl Price {
    pub fn exalted(&self, rates: &Rates) -> Option<f64> {
        match self {
            Self::Rate(id) => rates.exalted(id),
            Self::Fixed { amount, currency } => rates.exalted(currency).map(|r| r * amount),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    pub title: String,
    pub count: u32,
    pub price: Price,
    pub added: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Shot {
    pub time: u64,
    /// `(currency id, count)` in tab order.
    pub counts: Vec<(String, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Local date, `2026-12-25`.
    pub date: String,
    pub exalted: f64,
    pub divine: f64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stash {
    pub league: String,
    pub shot: Option<Shot>,
    pub items: Vec<Kept>,
    pub history: Vec<Day>,
}

const KEEP_DAYS: usize = 120;

impl Stash {
    pub fn shot_total(&self, rates: &Rates) -> f64 {
        self.shot
            .iter()
            .flat_map(|s| &s.counts)
            .filter_map(|(id, n)| Some(rates.exalted(id)? * f64::from(*n)))
            .sum()
    }

    pub fn items_total(&self, rates: &Rates) -> f64 {
        self.items
            .iter()
            .filter_map(|k| Some(k.price.exalted(rates)? * f64::from(k.count)))
            .sum()
    }

    pub fn total(&self, rates: &Rates) -> f64 {
        self.shot_total(rates) + self.items_total(rates)
    }

    /// Same currency is merged, so adding a stack twice is easy to notice.
    pub fn add(&mut self, new: Kept) {
        if let Price::Rate(_) = new.price
            && let Some(k) = self.items.iter_mut().find(|k| k.price == new.price)
        {
            k.count += new.count;
            k.added = new.added;
            return;
        }
        self.items.push(new);
    }

    /// Keeps one entry per day: the last known total.
    pub fn note(&mut self, date: &str, rates: &Rates) {
        if rates.exalted_per_divine <= 0.0 || (self.shot.is_none() && self.items.is_empty()) {
            return;
        }
        let exalted = self.total(rates);
        let day = Day {
            date: date.into(),
            exalted,
            divine: exalted / rates.exalted_per_divine,
        };
        match self.history.last_mut() {
            Some(d) if d.date == date => *d = day,
            _ => self.history.push(day),
        }
        let extra = self.history.len().saturating_sub(KEEP_DAYS);
        self.history.drain(..extra);
    }

    /// Change against the previous recorded day, in divine orbs.
    pub fn change(&self) -> Option<(f64, &str)> {
        let [.., before, last] = self.history.as_slice() else {
            return None;
        };
        Some((last.divine - before.divine, &before.date))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rates() -> Rates {
        Rates {
            exalted_per_divine: 100.0,
            divine: [
                ("divine".to_owned(), 1.0),
                ("exalted".into(), 0.01),
                ("chaos".into(), 0.05),
            ]
            .into(),
            ..Rates::default()
        }
    }

    fn kept(price: Price, count: u32) -> Kept {
        Kept {
            title: "x".into(),
            count,
            price,
            added: 0,
        }
    }

    #[test]
    fn totals_and_history() {
        let r = rates();
        let mut s = Stash::default();
        s.note("2026-12-24", &r);
        assert!(s.history.is_empty(), "пустой стеш в историю не пишем");
        s.shot = Some(Shot {
            time: 1,
            counts: vec![("chaos".into(), 10), ("неизвестно".into(), 5)],
        });
        s.note("2026-12-24", &r);
        s.add(kept(
            Price::Fixed {
                amount: 2.0,
                currency: "divine".into(),
            },
            1,
        ));
        s.add(kept(Price::Rate("exalted".into()), 20));
        s.add(kept(Price::Rate("exalted".into()), 5));
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.total(&r), 50.0 + 200.0 + 25.0);
        s.note("2026-12-25", &r);
        s.note("2026-12-25", &r);
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.change(), Some((2.25, "2026-12-24")));
    }
}
