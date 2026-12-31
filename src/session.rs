//! What happened since the player sat down: maps, time, levels and income.
//!
//! Maps and levels come from the log the game itself writes. It is read only
//! with the player's consent, only when its tabs are open or a waystone or
//! the stash is checked, and only system lines are looked at: chat is skipped and nothing is stored or sent.
//!
//! Times are local seconds, the way the log has them.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::ninja::Rates;
use crate::stash::{Counted, Shot};
use crate::trade::{self, seconds};

/// A restart after a crash continues the session, a longer break ends it.
pub const BREAK: u64 = 30 * 60;
/// Enough for dozens of hours of play; the file itself never stops growing.
const TAIL: u64 = 8 * 1024 * 1024;
/// Shorter visits are misclicks and boss doors, not map runs.
pub const SHORT: u64 = 60;

#[derive(Clone, Debug, PartialEq)]
struct Visit {
    id: String,
    name: String,
    level: u32,
    seed: String,
    from: u64,
    /// `None` while the player is still there.
    to: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Map,
    Safe,
    Other,
}

fn place(id: &str) -> Place {
    if id.starts_with("Map") {
        Place::Map
    } else if id.starts_with("Hideout") || id.to_ascii_lowercase().ends_with("town") {
        Place::Safe
    } else {
        Place::Other
    }
}

struct Death {
    at: u64,
    name: String,
    /// Index of the visit. The order of lines decides: stepping out in the
    /// same second must not move a death to the hideout.
    visit: Option<usize>,
}

/// Everything the log says about the current session.
#[derive(Default)]
struct Log {
    start: Option<u64>,
    /// The log was read from the beginning of the current session.
    whole: bool,
    /// Beginning and end of the sessions before that are there as a whole.
    earlier: Vec<(u64, u64)>,
    /// When the session before this one was over.
    before: Option<u64>,
    /// Timestamp of the latest line, parsed only when needed.
    last: String,
    closed: bool,
    visits: Vec<Visit>,
    levels: Vec<(u64, String, u32)>,
    deaths: Vec<Death>,
    /// The game announces everyone who comes and goes, except the player.
    others: HashSet<String>,
}

impl Log {
    fn line(&mut self, line: &str) {
        // The game ends lines with "\r\n".
        let line = line.trim_end();
        let Some(stamp) = line.get(..19).filter(|s| stamped(s)) else {
            return;
        };
        if !line.contains("] ") && line.contains("LOG FILE OPENING") {
            self.opened(stamp);
        }
        stamp.clone_into(&mut self.last);
        if self.start.is_none() {
            self.start = seconds(stamp);
        }
        let Some((_, rest)) = line.split_once("] ") else {
            return;
        };
        if let Some(text) = rest.strip_prefix(": ") {
            self.announced(stamp, text);
        } else if let Some(r) = rest.strip_prefix("Generating level ") {
            self.entered(stamp, r);
        } else if let Some(name) = rest.strip_prefix("[SCENE] Set Source [") {
            // The map's name comes right after it is generated.
            if let Some(v) = self.visits.last_mut()
                && v.name.is_empty()
                && !name.starts_with('(')
            {
                v.name = name.trim_end().trim_end_matches(']').to_owned();
            }
        } else if rest.starts_with("Closing game") {
            self.closed = true;
        }
    }

    fn opened(&mut self, stamp: &str) {
        let (now, last) = (seconds(stamp), seconds(&self.last));
        self.leave(last);
        self.closed = false;
        let Some(now) = now else { return };
        if last.is_some_and(|last| now.saturating_sub(last) <= BREAK) {
            return;
        }
        if let (Some(start), Some(last), true) = (self.start, last, self.whole) {
            self.earlier.push((start, last.max(start)));
        }
        (self.start, self.before, self.whole) = (Some(now), last, true);
    }

    fn leave(&mut self, at: Option<u64>) {
        if let Some(v) = self.visits.last_mut()
            && v.to.is_none()
        {
            v.to = Some(at.unwrap_or(v.from).max(v.from));
        }
    }

    /// `75 area "MapDeserted" with seed 3639587797`
    fn entered(&mut self, stamp: &str, text: &str) {
        let mut quoted = text.split('"');
        let (Some(level), Some(id), Some(seed)) = (quoted.next(), quoted.next(), quoted.next())
        else {
            return;
        };
        let level = level.split(' ').next().and_then(|l| l.parse().ok());
        let (Some(level), Some(from)) = (level, seconds(stamp)) else {
            return;
        };
        self.leave(Some(from));
        self.visits.push(Visit {
            id: id.to_owned(),
            name: String::new(),
            level,
            seed: seed.rsplit(' ').next().unwrap_or_default().to_owned(),
            from,
            to: None,
        });
    }

    fn announced(&mut self, stamp: &str, text: &str) {
        let Some((name, what)) = text.split_once(' ') else {
            return;
        };
        let what = what.trim_end();
        let starts = |list: &[&str]| list.iter().any(|p| what.starts_with(p));
        if starts(&["присоединил", "покинул", "has joined", "has left"]) {
            self.others.insert(name.to_owned());
        } else if starts(&["был повержен", "была повержена", "has been slain"])
        {
            if let Some(t) = seconds(stamp) {
                self.deaths.push(Death {
                    at: t,
                    name: name.to_owned(),
                    visit: self.visits.len().checked_sub(1),
                });
            }
        } else if what.starts_with('(')
            && let Some((_, after)) = what.split_once(") ")
            && (after.starts_with("достигает ") || after.starts_with("is now level "))
            && let Some(level) = after.split(' ').find_map(|w| w.parse().ok())
            && let Some(t) = seconds(stamp)
        {
            self.levels.push((t, name.to_owned(), level));
        }
    }

    fn mine(&self, name: &str) -> bool {
        !self.others.contains(name)
    }

    /// Own deaths and where they happened.
    fn my_deaths(&self) -> impl Iterator<Item = (u64, Option<&Visit>)> {
        self.deaths
            .iter()
            .filter(|d| self.mine(&d.name))
            .map(|d| (d.at, d.visit.map(|i| &self.visits[i])))
    }

    /// Every map in the log, earlier sessions included.
    fn map_runs(&self, now: u64) -> Vec<MapRun> {
        let end = self.end(now);
        let mut runs: Vec<MapRun> = vec![];
        let mut home = None;
        for v in &self.visits {
            if place(&v.id) != Place::Map {
                home = (place(&v.id) == Place::Safe).then(|| home.unwrap_or(v.from));
                continue;
            }
            let time = v.to.unwrap_or(end).saturating_sub(v.from);
            let open = v.to.is_none() && end >= now;
            let came_from = home.take();
            let same = |r: &&mut MapRun| r.id == v.id && r.seed == v.seed;
            if let Some(r) = runs.iter_mut().find(same) {
                r.time += time;
                r.now = open;
                continue;
            }
            runs.push(MapRun {
                id: v.id.clone(),
                seed: v.seed.clone(),
                name: if v.name.is_empty() { &v.id } else { &v.name }.clone(),
                level: v.level,
                from: v.from,
                home: came_from.unwrap_or(v.from),
                time,
                deaths: 0,
                now: open,
            });
        }
        for (_, v) in self.my_deaths() {
            if let Some(v) = v
                && let Some(r) = runs.iter_mut().find(|r| r.id == v.id && r.seed == v.seed)
            {
                r.deaths += 1;
            }
        }
        runs
    }

    /// When the session ended, or `now` if it is still going on.
    fn end(&self, now: u64) -> u64 {
        let last = seconds(&self.last).unwrap_or(now);
        if self.closed || now.saturating_sub(last) > BREAK {
            last
        } else {
            now.max(last)
        }
    }

    fn stats(&self, since: u64, now: u64) -> Option<Stats> {
        let start = self.start?.max(since);
        Some(self.between(start, self.end(now).max(start), now))
    }

    /// Every session that is in the log as a whole, the current one last. The
    /// player may have split them by starting over at some of `cuts`.
    fn sessions(&self, cuts: &[u64], now: u64) -> Vec<Stats> {
        let current = self.start.map(|s| (s, self.end(now).max(s), self.whole));
        let earlier = self.earlier.iter().map(|(from, to)| (*from, *to, true));
        let mut out = vec![];
        for (start, end, whole) in earlier.chain(current) {
            let inside = |c: &u64| start < *c && *c < end;
            let mut at: Vec<u64> = cuts.iter().copied().filter(inside).collect();
            at.sort_unstable();
            at.dedup();
            at.push(end);
            let (mut from, mut known) = (start, whole);
            for to in at {
                if known {
                    out.push(self.between(from, to, now));
                }
                (from, known) = (to, true);
            }
        }
        out
    }

    fn between(&self, start: u64, end: u64, now: u64) -> Stats {
        let mut s = Stats {
            start,
            total: end.saturating_sub(start),
            ..Stats::default()
        };
        let mut seeds: Vec<(&str, &str)> = vec![];
        for v in &self.visits {
            let (from, to) = (v.from.max(start), v.to.unwrap_or(end).min(end));
            if to <= from {
                continue;
            }
            let time = to - from;
            match place(&v.id) {
                Place::Safe => s.safe += time,
                Place::Other => s.other += time,
                Place::Map => {
                    s.maps += time;
                    // Back through the portal is still the same run.
                    let key = (v.id.as_str(), v.seed.as_str());
                    let i = seeds.iter().position(|k| *k == key).unwrap_or_else(|| {
                        seeds.push(key);
                        s.runs.push(Run {
                            name: if v.name.is_empty() { &v.id } else { &v.name }.clone(),
                            level: v.level,
                            from,
                            time: 0,
                            deaths: 0,
                            now: false,
                        });
                        seeds.len() - 1
                    });
                    s.runs[i].time += time;
                    s.runs[i].now = v.to.is_none() && end >= now;
                }
            }
        }
        for (_, v) in self.my_deaths().filter(|d| (start..=end).contains(&d.0)) {
            s.deaths += 1;
            let key = v.map(|v| (v.id.as_str(), v.seed.as_str()));
            if let Some(i) = seeds.iter().position(|k| Some(*k) == key) {
                s.runs[i].deaths += 1;
            }
        }
        s.runs.retain(|r| r.now || r.time >= SHORT || r.deaths > 0);
        for (t, name, level) in self
            .levels
            .iter()
            .filter(|(t, n, _)| (start..=end).contains(t) && self.mine(n))
        {
            match s.levels.iter_mut().find(|l| l.name == *name) {
                Some(l) => (l.to, l.at) = (*level, *t),
                None => s.levels.push(Levels {
                    name: name.clone(),
                    from: level.saturating_sub(1),
                    to: *level,
                    at: *t,
                }),
            }
        }
        s
    }
}

/// `2026/12/25 09:21:59`; a few log lines are continuations without one.
fn stamped(s: &str) -> bool {
    let b = s.as_bytes();
    b[0].is_ascii_digit() && b[4] == b'/' && b[10] == b' ' && b[13] == b':'
}

#[derive(Debug, PartialEq)]
pub struct Run {
    pub name: String,
    pub level: u32,
    pub from: u64,
    pub time: u64,
    pub deaths: u32,
    /// The player is there right now.
    pub now: bool,
}

/// One map whatever session it belongs to.
#[derive(Debug, PartialEq)]
pub struct MapRun {
    pub id: String,
    pub seed: String,
    pub name: String,
    pub level: u32,
    pub from: u64,
    /// In the hideout or a town since then, up to entering the map.
    pub home: u64,
    pub time: u64,
    pub deaths: u32,
    pub now: bool,
}

#[derive(Debug, PartialEq)]
pub struct Levels {
    pub name: String,
    pub from: u32,
    pub to: u32,
    pub at: u64,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub start: u64,
    pub total: u64,
    pub maps: u64,
    pub safe: u64,
    pub other: u64,
    pub runs: Vec<Run>,
    pub levels: Vec<Levels>,
    pub deaths: usize,
}

impl Stats {
    fn done(&self) -> impl Iterator<Item = u64> + '_ {
        self.runs.iter().filter(|r| !r.now).map(|r| r.time)
    }

    pub fn finished(&self) -> usize {
        self.done().count()
    }

    pub fn average(&self) -> Option<u64> {
        let n = self.finished() as u64;
        (n > 0).then(|| self.done().sum::<u64>() / n)
    }

    pub fn fastest(&self) -> Option<u64> {
        self.done().min()
    }
}

/// A manual investment recorded by the player during the session (e.g. trial
/// fragments, tablets, scarabs/maps bought outside a counted currency tab).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expense {
    pub amount: f64,
    pub currency: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub time: u64,
}

/// Difference between two counts of the currency tab.
#[derive(Debug, PartialEq)]
pub struct Income {
    /// Net profit in exalted orbs (stash delta minus manual session expenses).
    pub exalted: f64,
    /// Manual session expenses in exalted orbs (positive).
    pub expenses: f64,
    /// Of this session, between the two counts.
    pub seconds: u64,
    /// Finished maps inside this income window.
    pub maps: usize,
    /// Times of the oldest and the latest count the tabs are compared with,
    /// if the oldest was before this session.
    pub since: Option<(u64, u64)>,
    /// There was play before this session that nobody has counted.
    unseen: bool,
    /// `(currency id, change, worth in exalted)`, the most valuable first.
    pub parts: Vec<(String, i64, f64)>,
}

impl Income {
    /// Both counts use today's rates, so a moving market is not an income.
    fn between(a: &Shot, b: &Shot, rates: &Rates) -> Self {
        let count = |s: &Shot, id: &str| -> i64 {
            s.counts
                .iter()
                .filter(|(i, _)| i == id)
                .map(|(_, n)| i64::from(*n))
                .sum()
        };
        let mut ids: Vec<&String> = a.counts.iter().chain(&b.counts).map(|(i, _)| i).collect();
        ids.sort();
        ids.dedup();
        let mut parts: Vec<_> = ids
            .into_iter()
            .map(|id| (id, count(b, id) - count(a, id)))
            .filter(|(_, d)| *d != 0)
            .map(|(id, d)| {
                let worth = rates.exalted(id).unwrap_or(0.0) * d as f64;
                (id.clone(), d, worth)
            })
            .collect();
        parts.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
        Self {
            exalted: parts.iter().map(|p| p.2).sum(),
            expenses: 0.0,
            seconds: b.time.saturating_sub(a.time),
            maps: 0,
            since: None,
            unseen: false,
            parts,
        }
    }

    /// What has come and what has gone, both positive.
    pub fn both_ways(&self) -> (f64, f64) {
        let sum = |sign: f64| -> f64 { self.parts.iter().map(|p| (p.2 * sign).max(0.0)).sum() };
        (sum(1.0), sum(-1.0))
    }

    /// Meaningless for a few minutes, so only after ten.
    pub fn per_hour(&self) -> Option<f64> {
        (self.seconds >= 600 && !self.unseen).then_some(self.exalted * 3600.0 / self.seconds as f64)
    }

    /// Average net profit per finished map inside this income window.
    pub fn per_map(&self) -> Option<f64> {
        (self.maps > 0 && !self.unseen).then_some(self.exalted / self.maps as f64)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// The player pressed "start over" at this local time.
    since: u64,
    /// First count of the currency tab, before there were others.
    #[serde(skip_serializing)]
    base: Option<Shot>,
    /// What every tab is compared with, by the tab's id.
    pub bases: Vec<(u64, Shot)>,
    /// Manual expenses deducted from this session's net income.
    pub expenses: Vec<Expense>,
    /// When the first of them was chosen, which was in this session.
    began: u64,
    #[serde(skip)]
    log: Log,
    #[serde(skip)]
    offset: u64,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    read: Option<Instant>,
    #[serde(skip)]
    pub error: Option<String>,
}

impl Session {
    /// Picks up what the game has written since the last time. False if that
    /// was a moment ago.
    pub fn refresh(&mut self, game_dir: &str) -> bool {
        if self
            .read
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return false;
        }
        self.read = Some(Instant::now());
        let path = Path::new(game_dir).join("logs").join("Client.txt");
        if path != self.path {
            self.path = path;
            self.offset = 0;
            self.log = Log::default();
        }
        self.error = self.append().err().map(|e| e.to_string());
        true
    }

    fn append(&mut self) -> io::Result<()> {
        let mut f = File::open(&self.path)?;
        let len = f.metadata()?.len();
        if len < self.offset {
            self.offset = 0;
            self.log = Log::default();
        }
        let from = self.offset.max(len.saturating_sub(TAIL));
        if from > self.offset {
            // Skipped unread log bytes: drop stale open visits and bounds.
            self.log = Log::default();
        }
        f.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::with_capacity((len - from) as usize);
        f.take(TAIL).read_to_end(&mut buf)?;
        // The game may be in the middle of writing the last line.
        let whole = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        for l in buf[..whole].split(|b| *b == b'\n') {
            if let Ok(l) = std::str::from_utf8(l) {
                self.log.line(l);
            }
        }
        self.offset = from + whole as u64;
        Ok(())
    }

    pub fn map_runs(&self) -> Vec<MapRun> {
        self.log.map_runs(local_now())
    }

    pub fn stats(&self) -> Option<Stats> {
        self.log.stats(self.since, local_now())
    }

    /// All sessions the log still knows, see `Log::sessions`.
    pub fn sessions(&self, mut cuts: Vec<u64>) -> Vec<Stats> {
        cuts.push(self.since);
        self.log.sessions(&cuts, local_now())
    }

    pub fn upgraded(mut self) -> Self {
        self.bases.extend(self.base.take().map(|b| (1, b)));
        if self.began == 0 {
            self.began = self.bases.iter().map(|b| b.1.time).min().unwrap_or(0);
        }
        self
    }

    pub fn start(&self) -> u64 {
        self.log.start.unwrap_or(0).max(self.since)
    }

    pub fn forget(&mut self) {
        self.bases.clear();
        self.expenses.clear();
        self.began = 0;
    }

    fn expense_active(&self, e: &Expense, now_unix: u64) -> bool {
        if e.time == 0 {
            return false;
        }
        let start = self.start();
        if start > 0 {
            local(e.time) >= start
        } else {
            now_unix.saturating_sub(e.time) <= 12 * 3600
        }
    }

    fn prune_expenses(&mut self, now_unix: u64) {
        let start = self.start();
        self.expenses.retain(|e| {
            e.time > 0
                && if start > 0 {
                    local(e.time) >= start
                } else {
                    now_unix.saturating_sub(e.time) <= 12 * 3600
                }
        });
    }

    pub fn add_expense(&mut self, amount: f64, currency: &str, note: String) {
        if !amount.is_finite() || amount <= 0.0 {
            return;
        }
        let mut now_unix = trade::now();
        // Guard against 1-second rounding jitter right after `start_over()`.
        let start = self.start();
        if start > 0 {
            let loc = local(now_unix);
            if loc < start {
                now_unix = now_unix.saturating_add(start - loc);
            }
        }
        self.prune_expenses(now_unix);
        self.expenses.push(Expense {
            amount,
            currency: currency.to_owned(),
            note: note.trim().to_owned(),
            time: now_unix,
        });
    }

    pub fn remove_expense(&mut self, index: usize) {
        if index < self.expenses.len() {
            self.expenses.remove(index);
        }
    }

    /// Manual expenses belonging to the current session, paired with their
    /// original index in `self.expenses` for removal.
    pub fn active_expenses(&self) -> Vec<(usize, &Expense)> {
        let now_unix = trade::now();
        self.expenses
            .iter()
            .enumerate()
            .filter(|(_, e)| self.expense_active(e, now_unix))
            .collect()
    }

    pub fn expenses_exalted(&self, rates: &Rates) -> f64 {
        self.active_expenses()
            .into_iter()
            .filter_map(|(_, e)| {
                let v = e.amount * rates.exalted(&e.currency)?;
                v.is_finite().then_some(v)
            })
            .sum()
    }

    /// A fresh count of a tab. The first one of a session is compared with the
    /// last one `before` it: by then the income may already be in the stash.
    pub fn counted(&mut self, tab: u64, shot: &Shot, before: Option<Shot>) {
        let stale_bases = self.began > 0
            && (local(self.began) < self.start()
                || (self.log.start.is_none() && shot.time.saturating_sub(self.began) > 12 * 3600));
        if stale_bases {
            self.bases.clear();
            self.began = 0;
        }
        self.prune_expenses(shot.time);
        if self.bases.is_empty() {
            self.began = shot.time;
        }
        if self.bases.iter().all(|(id, _)| *id != tab) {
            let base = before.unwrap_or_else(|| shot.clone());
            self.bases.push((tab, base));
        }
    }

    /// Seconds of play between that local time and this session.
    fn unseen(&self, from: u64) -> u64 {
        let Some(start) = self.log.start else {
            return u64::MAX;
        };
        let restarted = self.since.saturating_sub(from.max(start));
        let earlier = match self.log.before {
            _ if from >= start => 0,
            Some(end) => end.saturating_sub(from),
            None => u64::MAX,
        };
        restarted.saturating_add(earlier)
    }

    /// A misread number was corrected before the second count.
    pub fn corrected(&mut self, tab: u64, shot: &Shot) {
        let same = |b: &&mut (u64, Shot)| b.0 == tab && b.1.time == shot.time;
        if let Some((_, b)) = self.bases.iter_mut().find(same) {
            b.counts.clone_from(&shot.counts);
        }
    }

    /// Every tab is compared with itself: one that was counted for the first
    /// time is not an income.
    pub fn income(&self, tabs: &[Counted], rates: &Rates) -> Option<Income> {
        if local(self.began) < self.start() {
            // Of the session before: nothing has been counted in this one.
            return None;
        }
        let mut sum: Option<(Shot, Shot)> = None;
        let mut latest = 0;
        for t in tabs {
            let Some((_, base)) = self.bases.iter().find(|(id, _)| *id == t.id) else {
                continue;
            };
            if t.time <= base.time {
                continue;
            }
            let now = t.shot();
            latest = base.time.max(latest);
            match &mut sum {
                None => sum = Some((base.clone(), now)),
                Some((a, b)) => {
                    a.add(base);
                    b.add(&now);
                    a.time = a.time.min(base.time);
                    b.time = b.time.max(now.time);
                }
            }
        }
        let (a, b) = sum?;
        let mut i = Income::between(&a, &b, rates);
        let exp = self.expenses_exalted(rates);
        i.expenses = exp;
        i.exalted -= exp;
        let (from, to, start) = (local(a.time), local(b.time), self.start());
        if from < start {
            i.since = Some((a.time, latest));
            i.seconds = to.saturating_sub(start);
            i.unseen = self.unseen(from) > 600;
        }
        let win_start = from.max(start);
        if to > win_start && self.log.start.is_some() {
            i.maps = self.log.between(win_start, to, to).finished();
        }
        Some(i)
    }

    pub fn start_over(&mut self) {
        self.since = local_now();
        self.forget();
    }
}

pub fn local_now() -> u64 {
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let text = format!(
        "{}/{}/{} {}:{}:{}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    seconds(&text).unwrap_or(0)
}

/// Unix time to local seconds.
pub fn local(unix: u64) -> u64 {
    // Time zones differ by whole minutes; the rest is the clock ticking.
    let shift = local_now() as i64 - trade::now() as i64;
    let shift = (shift as f64 / 60.0).round() as i64 * 60;
    unix.saturating_add_signed(shift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stash::Pile;
    use crate::tabs::Kind;

    fn log(lines: &str) -> Log {
        let mut l = Log::default();
        for s in lines.lines() {
            l.line(&format!("{}\r", s.trim_start()));
        }
        l
    }

    fn at(time: &str) -> u64 {
        seconds(&format!("2026/12/25 {time}")).unwrap()
    }

    const EVENING: &str = r#"
        2026/12/24 23:00:00 1 a [INFO Client 1] Closing game gracefully
        2026/12/25 08:00:00 ***** LOG FILE OPENING *****
        2026/12/25 08:01:00 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
        2026/12/25 08:01:01 1 a [INFO Client 2] [SCENE] Set Source [(null)]
        2026/12/25 08:01:01 1 a [INFO Client 2] [SCENE] Set Source [Убежище]
        2026/12/25 08:01:02 1 a [INFO Client 2] [SCENE] Set Source [Атлас]
        2026/12/25 08:10:00 1 a [DEBUG Client 2] Generating level 75 area "MapMesa" with seed 777
        2026/12/25 08:10:01 1 a [INFO Client 2] [SCENE] Set Source [Плоскогорье]
        2026/12/25 08:11:00 1 a [INFO Client 2] : Друг присоединился.
        2026/12/25 08:12:00 1 a [INFO Client 2] : Герой (Хрономант) достигает 80 уровня
        2026/12/25 08:12:30 1 a [INFO Client 2] : Друг (Дуэлянт) достигает 36 уровня
        2026/12/25 08:13:00 1 a [INFO Client 2] : Герой был повержен.
        2026/12/25 08:13:10 1 a [INFO Client 2] : Друг был повержен.
        2026/12/25 08:13:20 1 a [INFO Client 2] #Шутник: : Герой был повержен.
        2026/12/25 08:14:00 1 a [DEBUG Client 2] Generating level 65 area "HideoutFelled" with seed 1
        2026/12/25 08:15:00 1 a [DEBUG Client 2] Generating level 75 area "MapMesa" with seed 777
        2026/12/25 08:17:00 1 a [DEBUG Client 2] Generating level 32 area "G2_town" with seed 1
        2026/12/25 08:18:00 1 a [DEBUG Client 2] Generating level 74 area "MapHive" with seed 5
        2026/12/25 08:18:20 1 a [DEBUG Client 2] Generating level 72 area "Sanctum_1_Foyer_1" with seed 9
        2026/12/25 08:20:20 1 a [DEBUG Client 2] Generating level 74 area "MapHive" with seed 6
        2026/12/25 08:20:21 1 a [INFO Client 2] : Герой (Хрономант) достигает 81 уровня"#;

    #[test]
    fn reads_a_session() {
        let l = log(EVENING);
        let s = l.stats(0, at("08:22:20")).unwrap();
        assert_eq!((s.start, s.total), (at("08:00:00"), 22 * 60 + 20));
        assert_eq!(s.maps, 4 * 60 + 2 * 60 + 20 + 2 * 60);
        assert_eq!(s.safe, 9 * 60 + 60 + 60);
        assert_eq!(s.other, 2 * 60);
        // One run through two portals, one misclick, one still going on.
        let runs: Vec<_> = s.runs.iter().map(|r| (&*r.name, r.time, r.now)).collect();
        assert_eq!(runs, [("Плоскогорье", 360, false), ("MapHive", 120, true)]);
        assert_eq!(
            (s.finished(), s.average(), s.fastest()),
            (1, Some(360), Some(360))
        );
        assert_eq!(s.deaths, 1);
        assert_eq!((s.runs[0].deaths, s.runs[1].deaths), (1, 0));
        let up = Levels {
            name: "Герой".into(),
            from: 79,
            to: 81,
            at: at("08:20:21"),
        };
        assert_eq!(s.levels, [up]);
    }

    #[test]
    fn starting_over_cuts_the_past() {
        let l = log(EVENING);
        let s = l.stats(at("08:16:00"), at("08:22:20")).unwrap();
        assert_eq!(s.start, at("08:16:00"));
        assert_eq!(s.runs[0].time, 60);
        assert_eq!(s.deaths, 0);
        assert_eq!((s.levels[0].from, s.levels[0].to), (80, 81));
    }

    #[test]
    fn a_crash_does_not_end_the_session() {
        let more = |t: &str| format!("{EVENING}\n2026/12/25 {t} ***** LOG FILE OPENING *****");
        let l = log(&more("08:30:00"));
        let s = l.stats(0, at("08:31:00")).unwrap();
        assert_eq!(s.start, at("08:00:00"));
        // The map ended with the last line written, not with the restart.
        assert!(!s.runs.iter().any(|r| r.now));
        let l = log(&more("09:30:00"));
        let s = l.stats(0, at("09:31:00")).unwrap();
        assert_eq!((s.start, s.runs.len(), s.deaths), (at("09:30:00"), 0, 0));
    }

    #[test]
    fn a_closed_game_stops_the_clock() {
        let l = log(&format!(
            "{EVENING}\n2026/12/25 08:25:00 1 a [INFO Client 2] Closing game gracefully"
        ));
        let s = l.stats(0, at("08:29:00")).unwrap();
        assert_eq!(s.total, 25 * 60);
        assert!(!s.runs[1].now);
    }

    #[test]
    fn every_map_is_listed_with_its_deaths() {
        let l = log(&format!(
            "{EVENING}
            2026/12/25 08:23:00 1 a [INFO Client 2] : Герой был повержен.
            2026/12/25 08:23:00 1 a [DEBUG Client 2] Generating level 65 area \"HideoutFelled\" with seed 1
            2026/12/25 08:23:00 1 a [INFO Client 2] : Друг был повержен.
            2026/12/26 10:00:00 ***** LOG FILE OPENING *****
            2026/12/26 10:01:00 1 a [DEBUG Client 2] Generating level 65 area \"HideoutFelled\" with seed 1
            2026/12/26 10:05:00 1 a [DEBUG Client 2] Generating level 79 area \"MapMesa\" with seed 8"
        ));
        let now = seconds("2026/12/26 10:06:00").unwrap();
        let runs = l.map_runs(now);
        let short: Vec<_> = runs.iter().map(|r| (&*r.seed, r.deaths, r.now)).collect();
        assert_eq!(
            short,
            [
                ("777", 1, false),
                ("5", 0, false),
                ("6", 1, false),
                ("8", 0, true)
            ]
        );
        assert_eq!(
            (runs[0].from, runs[0].home),
            (at("08:10:00"), at("08:01:00"))
        );
        // Straight from the trial, not from the hideout.
        assert_eq!(runs[2].home, runs[2].from);
        // Yesterday's maps stay in the list and out of today's session.
        let s = l.stats(0, now).unwrap();
        assert_eq!((s.runs.len(), s.deaths, s.levels.len()), (1, 0, 0));
    }

    fn tab(id: u64, time: u64, counts: &[(&str, u32)]) -> Counted {
        let one = |(id, count): &(&str, u32)| Pile {
            ids: vec![(*id).into()],
            count: *count,
            ..Pile::default()
        };
        Counted {
            id,
            kind: Kind::Grid,
            label: None,
            name: None,
            time,
            piles: counts.iter().map(one).collect(),
        }
    }

    #[test]
    fn income_is_the_difference_of_two_counts() {
        let rates = Rates {
            exalted_per_divine: 100.0,
            divine: [("chaos".to_owned(), 0.05), ("divine".into(), 1.0)].into(),
            ..Rates::default()
        };
        let mut s = Session::default();
        let now = trade::now();
        let first = tab(1, now, &[("chaos", 10), ("aug", 3)]);
        s.counted(1, &first.shot(), None);
        assert_eq!(s.income(&[first], &rates), None);
        // Corrected before the second count: the baseline follows.
        let first = tab(1, now, &[("chaos", 14), ("aug", 3)]);
        s.corrected(1, &first.shot());
        let second = tab(1, now + 1800, &[("chaos", 10), ("divine", 1)]);
        s.counted(1, &second.shot(), None);
        s.corrected(1, &second.shot());
        let i = s.income(std::slice::from_ref(&second), &rates).unwrap();
        assert_eq!(i.exalted, 80.0);
        assert_eq!(i.both_ways(), (100.0, 20.0));
        assert_eq!(i.per_hour(), Some(160.0));
        let parts: Vec<_> = i.parts.iter().map(|p| (&*p.0, p.1)).collect();
        assert_eq!(parts, [("divine", 1), ("chaos", -4), ("aug", -3)]);
        let soon = tab(1, now + 60, &[("chaos", 20)]);
        assert_eq!(s.income(&[soon], &rates).unwrap().per_hour(), None);
        // Another tab seen for the first time is no income, later it is; what
        // was moved between the two cancels out.
        let other = tab(2, now + 1900, &[("divine", 5)]);
        s.counted(2, &other.shot(), None);
        let both = [second, other];
        assert_eq!(s.income(&both, &rates).unwrap().exalted, 80.0);
        let moved = [
            tab(1, now + 3600, &[("chaos", 10)]),
            tab(2, now + 3700, &[("divine", 6)]),
        ];
        let i = s.income(&moved, &rates).unwrap();
        assert_eq!((i.exalted, i.seconds), (80.0, 3700));
    }

    #[test]
    fn earlier_sessions_are_found_in_the_log() {
        let all = |l: &Log, cuts: &[u64], now: u64| -> Vec<_> {
            let s = l.sessions(cuts, now);
            let one = |s: &Stats| (s.start, s.total, s.runs.len(), s.deaths);
            s.iter().map(one).collect()
        };
        let mut l = log(EVENING);
        // How long the one of the day before was nobody knows: its beginning
        // is not in the log.
        let first = (at("08:00:00"), 1340, 2, 1);
        assert_eq!(all(&l, &[], at("08:22:20")), [first]);
        for s in [
            "2026/12/25 08:21:30 1 a [INFO Client 1] Closing game gracefully",
            // Back in time for the same session, and then out for lunch.
            "2026/12/25 08:40:00 ***** LOG FILE OPENING *****",
            "2026/12/25 08:50:00 1 a [INFO Client 1] Closing game gracefully",
            "2026/12/25 14:00:00 ***** LOG FILE OPENING *****",
            r#"2026/12/25 14:01:00 1 a [DEBUG Client 2] Generating level 75 area "MapMesa" with seed 8"#,
        ] {
            l.line(s);
        }
        let first = (at("08:00:00"), 50 * 60, 2, 1);
        let second = (at("14:00:00"), 600, 1, 0);
        assert_eq!(all(&l, &[], at("14:10:00")), [first, second]);
        // The player started over between the two maps.
        let cut = at("08:17:30");
        let parts = [
            (at("08:00:00"), 17 * 60 + 30, 1, 1),
            (cut, 32 * 60 + 30, 1, 0),
            second,
        ];
        assert_eq!(all(&l, &[cut, first.0, cut], at("14:10:00")), parts);
    }

    #[test]
    fn the_first_count_of_a_session_is_compared_with_the_last_one() {
        let rates = Rates {
            exalted_per_divine: 350.0,
            divine: [("chaos".to_owned(), 0.04)].into(),
            ..Rates::default()
        };
        let now = trade::now();
        let hour = 3600;
        let old = tab(1, now - 10 * hour, &[("chaos", 17), ("exalted", 23)]);
        let new = tab(1, now, &[("chaos", 20), ("exalted", 34)]);
        let session = |ended: u64| {
            let mut s = Session::default();
            s.log.start = Some(local(now - hour));
            s.log.before = Some(local(ended));
            s.counted(1, &new.shot(), Some(old.shot()));
            s
        };
        // The game was closed right after the count.
        let s = session(now - 10 * hour + 60);
        let i = s.income(std::slice::from_ref(&new), &rates).unwrap();
        assert_eq!((i.exalted, i.since), (53.0, Some((old.time, old.time))));
        assert_eq!((i.seconds, i.per_hour()), (hour, Some(53.0)));
        // Two more hours of play that were not counted: no idea how fast.
        let s = session(now - 8 * hour);
        let i = s.income(std::slice::from_ref(&new), &rates).unwrap();
        assert_eq!((i.exalted, i.per_hour()), (53.0, None));
        // The next count belongs to the same session and keeps the base, also
        // after the program was closed and opened.
        let saved = serde_json::to_string(&s).unwrap();
        let mut s = serde_json::from_str::<Session>(&saved).unwrap().upgraded();
        s.log.start = Some(local(now - hour));
        let later = tab(1, now + 60, &[("chaos", 21), ("exalted", 34)]);
        s.counted(1, &later.shot(), Some(new.shot()));
        let i = s.income(std::slice::from_ref(&later), &rates).unwrap();
        assert_eq!(i.exalted, 67.0);
        // Tabs may have been counted at different times.
        let other = tab(2, now + 90, &[("exalted", 5)]);
        s.counted(2, &other.shot(), Some(tab(2, now - 60, &[]).shot()));
        let i = s.income(&[later, other], &rates).unwrap();
        assert_eq!((i.exalted, i.since), (72.0, Some((old.time, now - 60))));
        // A new session starts from there, and has nothing until the count.
        s.log.start = Some(local(now + 5 * hour));
        assert_eq!(s.income(std::slice::from_ref(&new), &rates), None);
        let last = tab(1, now + 6 * hour, &[("chaos", 22), ("exalted", 34)]);
        s.counted(1, &last.shot(), Some(new.shot()));
        assert_eq!(s.income(&[last], &rates).unwrap().exalted, 28.0);
    }

    #[test]
    fn reads_only_what_is_new() {
        let dir = std::env::temp_dir().join(format!("poe2lo-log-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs").join("Client.txt");
        let text = EVENING.trim_start().replace("        ", "");
        let (a, b) = text.split_at(text.find("08:18:00").unwrap() + 30);
        std::fs::write(&file, a).unwrap();
        let mut s = Session::default();
        s.refresh(dir.to_str().unwrap());
        assert_eq!(s.log.visits.len(), 5);
        std::fs::write(&file, format!("{a}{b}\n")).unwrap();
        s.read = None;
        s.refresh(dir.to_str().unwrap());
        assert_eq!((s.log.visits.len(), s.log.levels.len()), (8, 3));
        // The player emptied the file.
        std::fs::write(&file, "").unwrap();
        s.read = None;
        s.refresh(dir.to_str().unwrap());
        assert!(s.log.visits.is_empty() && s.error.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
        s.read = None;
        s.refresh(dir.to_str().unwrap());
        assert!(s.error.is_some());
    }

    #[test]
    fn clock_rollback_chat_opening_and_duplicate_piles_are_handled() {
        // 1. Clock rollback during a session does not underflow.
        let mut l = Log::default();
        l.line("2026/12/25 02:30:00 ***** LOG FILE OPENING *****");
        l.line("2026/12/25 01:45:00 1 a [INFO Client 1] Generating level 65 area \"Hideout\" with seed 1");
        l.line("2026/12/25 05:00:00 ***** LOG FILE OPENING *****");
        let sessions = l.sessions(&[], seconds("2026/12/25 05:10:00").unwrap());
        assert_eq!(sessions[0].total, 0);

        // 2. Chat line containing "LOG FILE OPENING" does not close an active map visit.
        let mut l = Log::default();
        l.line("2026/12/25 10:00:00 ***** LOG FILE OPENING *****");
        l.line(
            "2026/12/25 10:01:00 1 a [INFO Client 1] Generating level 79 area \"MapA\" with seed 7",
        );
        l.line("2026/12/25 10:02:00 2 a [INFO Client 1] #Global: ***** LOG FILE OPENING *****");
        l.line("2026/12/25 10:05:00 3 a [INFO Client 1] Generating level 65 area \"Hideout\" with seed 2");
        let s = l.stats(0, seconds("2026/12/25 10:06:00").unwrap()).unwrap();
        assert_eq!(s.runs.len(), 1);
        assert_eq!(s.runs[0].time, 240);

        // 3. Duplicate currency IDs in a single tab Shot are summed, not dropped.
        let rates = Rates {
            exalted_per_divine: 100.0,
            divine: [("exalted".into(), 0.01)].into(),
            ..Rates::default()
        };
        let a = Shot {
            time: 0,
            counts: vec![("exalted".into(), 5), ("exalted".into(), 2)],
        };
        let b = Shot {
            time: 600,
            counts: vec![("exalted".into(), 5), ("exalted".into(), 10)],
        };
        assert_eq!(Income::between(&a, &b, &rates).exalted, 8.0);
    }

    #[test]
    fn expenses_deduct_from_net_income_and_survive_first_count() {
        let rates = Rates {
            exalted_per_divine: 400.0,
            divine: [("chaos".into(), 0.05), ("exalted".into(), 0.0025)].into(),
            ..Rates::default()
        };
        let mut s = Session::default();
        let now = trade::now();
        let make_tab = |time: u64, ex: u32| Counted {
            id: 1,
            kind: Kind::Currency,
            label: None,
            name: None,
            time,
            piles: vec![Pile {
                ids: vec!["exalted".into()],
                count: ex,
                check: false,
                cells: 1,
            }],
        };
        // Pre-snapshot expense added right after start_over() must survive the first count.
        s.start_over();
        s.add_expense(5.0, "chaos", "фрагменты".into()); // 5 * 20 = 100 ex
        // Stale expense from yesterday must be ignored and pruned.
        s.expenses.push(Expense {
            amount: 99.0,
            currency: "divine".into(),
            note: "вчера".into(),
            time: now.saturating_sub(24 * 3600),
        });
        assert_eq!(s.active_expenses().len(), 1);
        let t1 = make_tab(now, 100);
        let t2 = make_tab(now + 1200, 300);
        s.counted(1, &t1.shot(), None);
        assert_eq!(s.expenses.len(), 1);
        let inc = s.income(&[t2], &rates).unwrap();
        assert!((inc.expenses - 100.0).abs() < 0.01);
        assert!((inc.exalted - 100.0).abs() < 0.01);
        assert!(inc.per_map().is_none());
        s.forget();
        assert!(s.expenses.is_empty());
    }

    #[test]
    fn per_map_counts_only_finished_maps_inside_income_window() {
        let rates = Rates {
            exalted_per_divine: 100.0,
            divine: [("exalted".into(), 0.01)].into(),
            ..Rates::default()
        };
        let now = trade::now();
        let loc_now = local(now);
        let mut s = Session::default();
        s.log.start = Some(loc_now - 3600);
        // Map 1 finished BEFORE first stash snapshot (must NOT be counted).
        s.log.visits.push(Visit {
            id: "MapA".into(),
            seed: "1".into(),
            name: "MapA".into(),
            level: 79,
            from: loc_now - 3000,
            to: Some(loc_now - 2600),
        });
        // Map 2 finished INSIDE snapshot window [now-2000, now-600].
        s.log.visits.push(Visit {
            id: "MapB".into(),
            seed: "2".into(),
            name: "MapB".into(),
            level: 79,
            from: loc_now - 1800,
            to: Some(loc_now - 1400),
        });
        // Map 3 finished INSIDE snapshot window [now-2000, now-600].
        s.log.visits.push(Visit {
            id: "MapC".into(),
            seed: "3".into(),
            name: "MapC".into(),
            level: 79,
            from: loc_now - 1200,
            to: Some(loc_now - 800),
        });
        // Map 4 finished AFTER second stash snapshot (must NOT be counted).
        s.log.visits.push(Visit {
            id: "MapD".into(),
            seed: "4".into(),
            name: "MapD".into(),
            level: 79,
            from: loc_now - 500,
            to: Some(loc_now - 100),
        });
        let t1 = tab(1, now - 2000, &[("exalted", 10)]);
        let t2 = tab(1, now - 600, &[("exalted", 110)]);
        s.counted(1, &t1.shot(), None);
        let inc = s.income(&[t2], &rates).unwrap();
        assert_eq!(inc.maps, 2);
        assert!((inc.per_map().unwrap() - 50.0).abs() < 0.01);
    }
}
