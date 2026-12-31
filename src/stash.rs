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
        let v = match self {
            Self::Rate(id) => rates.exalted(id),
            Self::Fixed { amount, currency } => rates.exalted(currency).map(|r| r * amount),
        }?;
        v.is_finite().then_some(v)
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
        let unit = rates
            .exalted(self.id())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let total = unit * f64::from(self.count);
        if total.is_finite() { total } else { 0.0 }
    }
}

/// A stash tab as it was when the player pressed the key on it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Counted {
    pub id: u64,
    pub kind: Kind,
    pub label: Option<Label>,
    /// Optional player-assigned name (useful for dark or unnamed tabs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub time: u64,
    pub piles: Vec<Pile>,
}

impl Counted {
    pub fn display_name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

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

    /// Same tab recognized by its drawn name, even if a tooltip caused its
    /// grid detection to fall back to `Kind::Special`.
    fn same_label(&self, label: Option<&Label>) -> bool {
        matches!((&self.label, label), (Some(a), Some(b)) if a.same(b))
    }

    /// Fallback match when at least one of the two counts has no readable name.
    fn same_without_label(&self, kind: Kind, label: Option<&Label>, piles: &[Pile]) -> bool {
        if matches!((&self.label, label), (Some(_), Some(_))) {
            return false;
        }
        if self.kind == Kind::Currency && kind == Kind::Currency {
            return true;
        }
        let compatible = self.kind == kind || self.kind == Kind::Special || kind == Kind::Special;
        if !compatible {
            return false;
        }
        let same = piles
            .iter()
            .filter(|p| self.piles.iter().any(|o| o.ids == p.ids))
            .count();
        let (min_len, max_len) = (
            self.piles.len().min(piles.len()),
            self.piles.len().max(piles.len()),
        );
        match (&self.label, label) {
            // Both nameless: keep the original 70% overlap rule (handles 1-pile and empty tabs).
            (None, None) => self.kind == kind && same * 10 >= max_len * 7,
            // One scan missed the tab name (e.g. tooltip covered the header): merge when
            // multiple stacks clearly identify the same tab.
            (None, Some(_)) | (Some(_), None) => {
                same >= 2
                    && (same * 10 >= max_len * 6 || (min_len >= 3 && same * 10 >= min_len * 7))
            }
            (Some(_), Some(_)) => false,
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
                name: None,
                time: s.time,
                piles: s.counts.into_iter().map(one).collect(),
            });
        }
        self
    }

    /// Stores a fresh count over the last one of the same tab. Returns its
    /// place in the list.
    pub fn put(&mut self, mut new: Counted) -> usize {
        // Exact tab-name matches always win over nameless/content heuristics.
        let old = self
            .tabs
            .iter()
            .position(|t| t.same_label(new.label.as_ref()))
            .or_else(|| {
                self.tabs
                    .iter()
                    .position(|t| t.same_without_label(new.kind, new.label.as_ref(), &new.piles))
            });
        let Some(i) = old else {
            new.id = self.tabs.iter().map(|t| t.id).max().unwrap_or(0) + 1;
            self.tabs.push(new);
            return self.tabs.len() - 1;
        };
        let old = &mut self.tabs[i];
        new.id = old.id;
        // Do not downgrade a known Currency/Grid tab to Special when a tooltip
        // hid part of its frame.
        if new.kind == Kind::Special && old.kind != Kind::Special {
            new.kind = old.kind;
        }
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
        new.name = old.name.take();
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
        if !rates.exalted_per_divine.is_finite()
            || rates.exalted_per_divine <= 0.0
            || (self.tabs.is_empty() && self.items.is_empty())
        {
            return;
        }
        let exalted = self.total(rates);
        let divine = exalted / rates.exalted_per_divine;
        if !exalted.is_finite() || !divine.is_finite() {
            return;
        }
        let day = Day {
            date: date.into(),
            exalted,
            divine,
        };
        if let Some(d) = self.history.iter_mut().find(|d| d.date == date) {
            *d = day;
        } else {
            self.history.push(day);
            self.history.sort_by(|a, b| a.date.cmp(&b.date));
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
        // NaN or infinite rates must never pollute history with null JSON values.
        let mut bad = r.clone();
        bad.exalted_per_divine = f64::NAN;
        s.note("2026-12-26", &bad);
        bad.exalted_per_divine = f64::INFINITY;
        s.note("2026-12-26", &bad);
        assert_eq!(s.history.len(), 2);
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
            name: None,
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

    #[test]
    fn tooltip_kind_fallback_or_missing_label_does_not_duplicate_tab() {
        let mut s = Stash::default();
        let essences = &[
            ("essence-a", 4),
            ("essence-b", 2),
            ("essence-c", 5),
            ("essence-d", 1),
        ];
        // Initial clean count of a Grid tab.
        assert_eq!(s.put(tab(Kind::Grid, label(2), essences)), 0);
        // Same label detected as Special (e.g. tooltip hid grid borders) updates in place.
        assert_eq!(s.put(tab(Kind::Special, label(2), &essences[..2])), 0);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.tabs[0].kind, Kind::Grid);

        // Tooltip covered the tab header (label = None), but the visible stacks match.
        assert_eq!(s.put(tab(Kind::Grid, None, &essences[..3])), 0);
        assert_eq!(s.tabs.len(), 1);
        assert!(s.tabs[0].label.is_some());

        // Reverse order: nameless count first, then clean labeled count upgrades it.
        let mut s2 = Stash::default();
        assert_eq!(s2.put(tab(Kind::Grid, None, &essences[..3])), 0);
        assert_eq!(s2.put(tab(Kind::Grid, label(5), essences)), 0);
        assert_eq!(s2.tabs.len(), 1);
        assert!(s2.tabs[0].label.is_some());
    }
}
