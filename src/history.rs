//! Past sessions: when, how long, how many maps and what came of it.
//!
//! Everything but the income can be read from the game's log again, so what
//! happened while the program was closed is filled in later.

use serde::{Deserialize, Serialize};

use crate::ninja::Rates;
use crate::session::{BREAK, Stats};

/// A look into the game, not a session, unless there was a map or an income.
const BRIEF: u64 = 5 * 60;
const KEEP: usize = 300;

/// An income with the prices of that day: next week they are different.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Earned {
    pub exalted: f64,
    /// Prices in exalted orbs.
    chaos: f64,
    divine: f64,
}

impl Earned {
    /// `None` until the rates are known.
    pub fn new(exalted: f64, rates: &Rates) -> Option<Self> {
        let divine = rates.exalted_per_divine;
        (divine > 0.0).then(|| Self {
            exalted,
            chaos: rates.exalted("chaos").unwrap_or(0.0),
            divine,
        })
    }

    pub fn rates(&self) -> Rates {
        Rates {
            exalted_per_divine: self.divine,
            divine: [("chaos".to_owned(), self.chaos / self.divine)].into(),
            ..Rates::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    /// Local seconds, the way the log has them.
    pub start: u64,
    pub played: u64,
    pub maps: usize,
    pub in_maps: u64,
    pub deaths: usize,
    pub earned: Option<Earned>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// The oldest first.
    pub sessions: Vec<Past>,
}

impl History {
    pub fn starts(&self) -> Vec<u64> {
        self.sessions.iter().map(|p| p.start).collect()
    }

    /// Takes over what the log says about `all` sessions and what the one that
    /// began at `current` has earned. Returns whether that is worth saving:
    /// the running clock alone is not.
    pub fn follow(&mut self, all: &[Stats], current: u64, earned: Option<Earned>) -> bool {
        let mut worth = false;
        for s in all {
            let mut new = Past {
                start: s.start,
                played: s.total,
                maps: s.finished(),
                in_maps: s.maps,
                deaths: s.deaths,
                earned: None,
            };
            let now = s.start == current;
            match self.sessions.iter_mut().find(|p| p.start == s.start) {
                Some(old) => {
                    new.earned.clone_from(&old.earned);
                    worth |= (new.maps, new.deaths) != (old.maps, old.deaths);
                    worth |= !now && new != *old;
                    *old = new;
                }
                None => {
                    let brief = new.played < BRIEF && new.maps == 0;
                    if !brief || now && earned.is_some() {
                        self.sessions.push(new);
                        worth = true;
                    }
                }
            }
        }
        self.sessions.sort_by_key(|p| p.start);
        if earned.is_some()
            && let Some(p) = self.current(current)
            && p.earned != earned
        {
            p.earned = earned;
            worth = true;
        }
        let extra = self.sessions.len().saturating_sub(KEEP);
        self.sessions.drain(..extra);
        worth
    }

    /// In a very long session the log no longer reaches back to its start, and
    /// `current` is somewhere in the middle of it.
    fn current(&mut self, current: u64) -> Option<&mut Past> {
        let p = self.sessions.iter_mut().rfind(|p| p.start <= current)?;
        (p.start == current || p.start.saturating_add(p.played).saturating_add(BREAK) >= current)
            .then_some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(start: u64, total: u64, deaths: usize) -> Stats {
        Stats {
            start,
            total,
            deaths,
            ..Stats::default()
        }
    }

    fn earned(exalted: f64) -> Option<Earned> {
        let rates = Rates {
            exalted_per_divine: 350.0,
            divine: [("chaos".to_owned(), 0.04)].into(),
            ..Rates::default()
        };
        Earned::new(exalted, &rates)
    }

    #[test]
    fn a_session_is_kept_with_its_income() {
        const HOUR: u64 = 3600;
        let mut h = History::default();
        assert!(!h.follow(&[stats(100, 60, 0)], 100, None), "only a look");
        assert!(h.sessions.is_empty());
        assert!(h.follow(&[stats(100, HOUR, 0)], 100, None));
        // The clock alone is not worth a write, a count is.
        assert!(!h.follow(&[stats(100, HOUR + 5, 0)], 100, None));
        assert!(h.follow(&[stats(100, HOUR + 10, 0)], 100, earned(63.0)));
        assert!(!h.follow(&[stats(100, HOUR + 20, 0)], 100, earned(63.0)));
        // The next session has not been counted yet: the old one keeps its
        // income, and its length is known now.
        let start = 10 * HOUR;
        let all = [stats(100, 2 * HOUR, 1), stats(start, HOUR, 0)];
        assert!(h.follow(&all, start, None));
        let of = |h: &History| -> Vec<_> {
            let one = |p: &Past| (p.start, p.played, p.deaths, p.earned.clone());
            h.sessions.iter().map(one).collect()
        };
        let old = (100, 2 * HOUR, 1, earned(63.0));
        assert_eq!(of(&h), [old.clone(), (start, HOUR, 0, None)]);
        // The log does not reach back that far any more.
        let middle = start + HOUR + 60;
        assert!(h.follow(&[], middle, earned(-20.0)));
        assert_eq!(of(&h), [old, (start, HOUR, 0, earned(-20.0))]);
        let back: History = serde_json::from_str(&serde_json::to_string(&h).unwrap()).unwrap();
        assert_eq!(back.sessions, h.sessions);
        let r = back.sessions[0].earned.as_ref().unwrap().rates();
        assert!((r.exalted("chaos").unwrap() - 14.0).abs() < 1e-9);
        assert_eq!(Earned::new(1.0, &Rates::default()), None);
    }
}
