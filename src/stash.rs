//! What the stash is worth: counted tabs, kept items, daily history.

use serde::{Deserialize, Serialize};

use crate::ninja::Rates;
use crate::tabs::{Kind, Label};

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

impl Shot {
    /// Several tabs as one.
    pub fn add(&mut self, o: &Self) {
        for (id, n) in &o.counts {
            match self.counts.iter_mut().find(|(i, _)| i == id) {
                Some((_, m)) => *m += n,
                None => self.counts.push((id.clone(), *n)),
            }
        }
    }
}

/// All of one currency in a tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pile {
    /// The first is what it is taken for, the others look just the same.
    pub ids: Vec<String>,
    pub count: u32,
    /// The number was hard to read.
    pub check: bool,
    pub cells: u32,
}

impl Pile {
    pub fn id(&self) -> &str {
        self.ids.first().map_or("", String::as_str)
    }

    fn exalted(&self, rates: &Rates) -> f64 {
        rates.exalted(self.id()).unwrap_or(0.0) * f64::from(self.count)
    }
}

/// A stash tab as it was when the player pressed the key on it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Counted {
    pub id: u64,
    pub kind: Kind,
    pub label: Option<Label>,
    pub time: u64,
    pub piles: Vec<Pile>,
}

impl Counted {
    pub fn total(&self, rates: &Rates) -> f64 {
        self.piles.iter().map(|p| p.exalted(rates)).sum()
    }

    pub fn shot(&self) -> Shot {
        let one = |p: &Pile| (p.id().to_owned(), p.count);
        Shot {
            time: self.time,
            counts: self.piles.iter().map(one).collect(),
        }
    }

    /// The same tab counted again?
    fn is(&self, kind: Kind, label: Option<&Label>, piles: &[Pile]) -> bool {
        if self.kind != kind {
            return false;
        }
        match (&self.label, label) {
            (Some(a), Some(b)) => a.same(b),
            // Without a name: there is hardly ever a second currency tab, and
            // elsewhere most of the things still lie there.
            _ if kind == Kind::Currency => true,
            (None, Some(_)) | (Some(_), None) => false,
            (None, None) => {
                let same = piles
                    .iter()
                    .filter(|p| self.piles.iter().any(|o| o.ids == p.ids));
                same.count() * 10 >= self.piles.len().max(piles.len()) * 7
            }
        }
    }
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
    /// The only tab there was before 1.0.
    #[serde(skip_serializing)]
    shot: Option<Shot>,
    pub tabs: Vec<Counted>,
    pub items: Vec<Kept>,
    pub history: Vec<Day>,
}

const KEEP_DAYS: usize = 120;

impl Stash {
    /// Brings a file of an older version up to date.
    pub fn upgraded(mut self) -> Self {
        if let Some(s) = self.shot.take()
            && self.tabs.is_empty()
        {
            let one = |(id, count): (String, u32)| Pile {
                ids: vec![id],
                count,
                check: false,
                cells: 1,
            };
            self.tabs.push(Counted {
                id: 1,
                kind: Kind::Currency,
                label: None,
                time: s.time,
                piles: s.counts.into_iter().map(one).collect(),
            });
        }
        self
    }

    /// Stores a fresh count over the last one of the same tab. Returns its
    /// place in the list.
    pub fn put(&mut self, mut new: Counted) -> usize {
        let old = self
            .tabs
            .iter()
            .position(|t| t.is(new.kind, new.label.as_ref(), &new.piles));
        let Some(i) = old else {
            new.id = self.tabs.iter().map(|t| t.id).max().unwrap_or(0) + 1;
            self.tabs.push(new);
            return self.tabs.len() - 1;
        };
        let old = &mut self.tabs[i];
        new.id = old.id;
        // Lookalikes the player has already told apart stay that way.
        for p in new.piles.iter_mut().filter(|p| p.ids.len() > 1) {
            let twin = old
                .piles
                .iter()
                .find(|o| o.ids.len() == p.ids.len() && o.ids.iter().all(|i| p.ids.contains(i)));
            if let Some(o) = twin {
                p.ids.clone_from(&o.ids);
            }
        }
        new.label = new.label.or(old.label.take());
        *old = new;
        i
    }

    pub fn tabs_total(&self, rates: &Rates) -> f64 {
        self.tabs.iter().map(|t| t.total(rates)).sum()
    }

    pub fn items_total(&self, rates: &Rates) -> f64 {
        self.items
            .iter()
            .filter_map(|k| Some(k.price.exalted(rates)? * f64::from(k.count)))
            .sum()
    }

    pub fn total(&self, rates: &Rates) -> f64 {
        self.tabs_total(rates) + self.items_total(rates)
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
        if rates.exalted_per_divine <= 0.0 || (self.tabs.is_empty() && self.items.is_empty()) {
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
        s = s.upgraded();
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

    fn label(seed: usize) -> Option<Label> {
        let dot = |i: usize| {
            if i * (seed + 3) % 7 < 2 {
                "f0e0c0"
            } else {
                "302010"
            }
        };
        Some(Label {
            w: 40,
            px: (0..40 * 12).map(dot).collect(),
        })
    }

    fn tab(kind: Kind, label: Option<Label>, piles: &[(&str, u32)]) -> Counted {
        let one = |(ids, count): &(&str, u32)| Pile {
            ids: ids.split('|').map(str::to_owned).collect(),
            count: *count,
            check: false,
            cells: 1,
        };
        Counted {
            id: 0,
            kind,
            label,
            time: 5,
            piles: piles.iter().map(one).collect(),
        }
    }

    #[test]
    fn a_tab_counted_again_takes_its_old_place() {
        let r = rates();
        let old = Stash {
            shot: Some(Shot {
                time: 1,
                counts: vec![("chaos".into(), 10)],
            }),
            ..Stash::default()
        };
        let mut s = old.upgraded();
        assert_eq!(s.put(tab(Kind::Currency, label(1), &[("chaos", 20)])), 0);
        assert_eq!(
            s.put(tab(Kind::Grid, label(2), &[("divine", 1), ("a|b", 1)])),
            1
        );
        assert_eq!(s.put(tab(Kind::Grid, label(3), &[("divine", 2)])), 2);
        assert_eq!(s.total(&r), 100.0 + 100.0 + 200.0);
        // The player says it was "b".
        s.tabs[1].piles[1].ids.reverse();
        assert_eq!(s.put(tab(Kind::Grid, label(2), &[("a|b", 2)])), 1);
        assert_eq!((s.tabs[1].id, s.tabs[1].piles[0].id()), (2, "b"));
        // The name was covered: judged by what lies there.
        assert_eq!(s.put(tab(Kind::Grid, None, &[("divine", 2)])), 3);
        assert_eq!(s.put(tab(Kind::Grid, None, &[("divine", 7)])), 3);
        assert_eq!(s.put(tab(Kind::Currency, None, &[])), 0);
        assert!(s.tabs[0].label.is_some());
        let text = serde_json::to_string(&s).unwrap();
        let back: Stash = serde_json::from_str(&text).unwrap();
        assert_eq!(back.upgraded().tabs.len(), 4);
    }
}
