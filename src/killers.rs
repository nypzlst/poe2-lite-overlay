//! What kills the player: deaths on maps next to the modifiers of the
//! waystones that opened them.
//!
//! The log knows the map and the deaths but not the waystone, so a map gets
//! the last waystone checked in the hideout before entering it.
//!
//! A waystone has half a dozen modifiers and there are over thirty of them:
//! after thirty maps some innocent one always looks guilty. So a modifier is
//! accused only when shuffling the same deaths between the same maps rarely
//! gives anything as striking.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::maps::Danger;
use crate::session::{MapRun, SHORT, local_now};

/// Area level of a map is the level of its waystone and this much more.
pub const AREA: u32 = 64;
/// Some areas on the atlas raise the level of their monsters a little.
const RAISED: u32 = 2;
/// A waystone checked long before the map was hardly the one put in.
const FRESH: u64 = 60 * 60;
const STONES: usize = 40;
const RUNS: usize = 300;
/// How often chance alone may look as bad before it is called a suspicion.
const LIMIT: f64 = 0.05;
const ROUNDS: u32 = 2000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stone {
    /// Local time of the check.
    pub time: u64,
    pub title: String,
    /// Level of the area it opens.
    pub level: u32,
    /// `None` when it was not identified.
    pub mods: Option<Vec<Danger>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Past {
    pub id: String,
    pub seed: String,
    pub name: String,
    pub level: u32,
    pub from: u64,
    pub time: u64,
    pub deaths: u32,
    pub now: bool,
    pub stone: Option<Stone>,
}

impl Past {
    /// Modifiers and whether the player died, if the run can be learned from.
    fn lesson(&self) -> Option<Lesson<'_>> {
        let mods = self.stone.as_ref()?.mods.as_ref()?;
        let over = !self.now && (self.time >= SHORT || self.deaths > 0);
        over.then_some(Lesson {
            level: self.level,
            mods,
            died: self.deaths > 0,
        })
    }
}

#[derive(Clone, Copy)]
struct Lesson<'a> {
    level: u32,
    mods: &'a [Danger],
    died: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub danger: Danger,
    pub maps: u32,
    pub died: u32,
    pub other_maps: u32,
    pub other_died: u32,
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub maps: usize,
    pub died: usize,
    /// With the probability that chance alone looks as bad.
    pub suspects: Vec<(Fact, f64)>,
    /// The rest, the most suspicious first. Nothing is proven here.
    pub facts: Vec<Fact>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Diary {
    /// Earlier maps are not counted: nobody was checking waystones then.
    since: u64,
    checked: Vec<Stone>,
    pub runs: Vec<Past>,
    #[serde(skip)]
    verdict: Option<Arc<Verdict>>,
}

impl Diary {
    pub fn check(&mut self, s: Stone) {
        if self.since == 0 {
            self.since = s.time;
        }
        // The same waystone again, perhaps with an orb used on it.
        let used = |c: &Stone| self.runs.iter().any(|r| r.stone.as_ref() == Some(c));
        let keep: Vec<bool> = self
            .checked
            .iter()
            .map(|c| c.title != s.title || c.level != s.level || c.mods != s.mods || used(c))
            .collect();
        let mut keep = keep.into_iter();
        self.checked.retain(|_| keep.next().unwrap_or(true));
        self.checked.push(s);
        let extra = self.checked.len().saturating_sub(STONES);
        self.checked.drain(..extra);
    }

    /// Takes over what the log says. True if there is something to save.
    pub fn follow(&mut self, runs: Vec<MapRun>) -> bool {
        if self.since == 0 {
            return false;
        }
        let mut changed = false;
        for p in self.runs.iter_mut().filter(|p| p.now) {
            if !runs.iter().any(|r| r.id == p.id && r.seed == p.seed) {
                p.now = false;
                changed = true;
            }
        }
        for r in runs.into_iter().filter(|r| r.from >= self.since) {
            let known = self
                .runs
                .iter_mut()
                .find(|p| p.id == r.id && p.seed == r.seed);
            if let Some(p) = known {
                let time = p.time.max(r.time);
                let deaths = p.deaths.max(r.deaths);
                let meaningful = (p.now, p.deaths) != (r.now, deaths) || p.name != r.name;
                if meaningful || time != p.time {
                    p.time = time;
                    p.now = r.now;
                    p.deaths = deaths;
                    p.name = r.name;
                    // While a map is still running, elapsed time ticks alone
                    // do not alter verdicts and must not flush `maps.json`
                    // every 5 seconds.
                    if meaningful || !p.now {
                        changed = true;
                    }
                }
                continue;
            }
            changed = true;
            let stone = self.last_checked(&r);
            self.runs.push(Past {
                id: r.id,
                seed: r.seed,
                name: r.name,
                level: r.level,
                from: r.from,
                time: r.time,
                deaths: r.deaths,
                now: r.now,
                stone,
            });
        }
        let extra = self.runs.len().saturating_sub(RUNS);
        if let Some(last) = self.runs.drain(..extra).next_back() {
            self.since = last.from + 1;
        }
        if changed {
            self.verdict = None;
        }
        changed
    }

    fn last_checked(&self, r: &MapRun) -> Option<Stone> {
        let home = r.home.max(r.from.saturating_sub(FRESH));
        self.checked
            .iter()
            .filter(|s| fits(s, r.level) && (home..=r.from).contains(&s.time))
            .filter(|s| !self.runs.iter().any(|p| p.stone.as_ref() == Some(s)))
            .max_by_key(|s| (s.level, s.time))
            .cloned()
    }

    /// Waystones that could have opened this map, for setting it right.
    pub fn choices(&self, run: usize) -> Vec<Stone> {
        let r = &self.runs[run];
        let fit = self.checked.iter().rev();
        let mut list: Vec<Stone> = fit
            .filter(|s| fits(s, r.level) && s.time <= r.from)
            .take(8)
            .cloned()
            .collect();
        if let Some(s) = r.stone.as_ref().filter(|s| !list.contains(s)) {
            list.push(s.clone());
        }
        list
    }

    pub fn assign(&mut self, run: usize, stone: Option<Stone>) {
        // A waystone opens one map only.
        for r in &mut self.runs {
            if stone.is_some() && r.stone == stone {
                r.stone = None;
            }
        }
        self.runs[run].stone = stone;
        self.verdict = None;
    }

    pub fn clear(&mut self) {
        *self = Self {
            since: local_now(),
            ..Self::default()
        };
    }

    pub fn verdict(&mut self) -> Arc<Verdict> {
        let runs = &self.runs;
        self.verdict
            .get_or_insert_with(|| {
                let lessons: Vec<_> = runs.iter().filter_map(Past::lesson).collect();
                Arc::new(judge(&lessons, ROUNDS))
            })
            .clone()
    }
}

fn fits(s: &Stone, level: u32) -> bool {
    (s.level..=s.level + RAISED).contains(&level)
}

/// Harder maps kill more often whatever is written on the waystone, so maps
/// are compared within the game's own steps: white, yellow, red.
fn step(level: u32) -> u32 {
    level.saturating_sub(AREA + 1) / 5
}

/// Runs that are alike apart from the modifier in question.
type Group = ((u32, Vec<bool>), Vec<usize>);

struct Tally {
    /// Runs with this modifier.
    runs: Vec<usize>,
    expected: f64,
    spread: f64,
}

impl Tally {
    /// How far the deaths are above what the other modifiers explain.
    fn score(&self, died: &[bool]) -> f64 {
        let n = self.runs.iter().filter(|r| died[**r]).count();
        if n < 2 || self.runs.len() < 3 || self.spread < 1e-9 {
            return 0.0;
        }
        (n as f64 - self.expected) / self.spread
    }
}

fn judge(lessons: &[Lesson<'_>], rounds: u32) -> Verdict {
    let mut mods: Vec<&Danger> = vec![];
    let mut has: Vec<Vec<usize>> = vec![];
    for (i, l) in lessons.iter().enumerate() {
        for d in l.mods {
            let same = |m: &&Danger| m.id == d.id || m.text == d.text;
            let at = mods.iter().position(same).unwrap_or_else(|| {
                mods.push(d);
                has.push(vec![]);
                mods.len() - 1
            });
            if has[at].last() != Some(&i) {
                has[at].push(i);
            }
        }
    }
    let died: Vec<bool> = lessons.iter().map(|l| l.died).collect();
    let all_died = died.iter().filter(|d| **d).count();
    let fact = |m: usize| {
        let with = has[m].iter().filter(|r| died[**r]).count();
        Fact {
            danger: mods[m].clone(),
            maps: has[m].len() as u32,
            died: with as u32,
            other_maps: (lessons.len() - has[m].len()) as u32,
            other_died: (all_died - with) as u32,
        }
    };

    let mut accused: Vec<(usize, f64)> = vec![];
    let mut scores;
    loop {
        // What is already explained must not cast a shadow on the rest.
        let mut groups: Vec<Group> = vec![];
        for (i, l) in lessons.iter().enumerate() {
            let marks = accused.iter().map(|(m, _)| has[*m].contains(&i)).collect();
            let key = (step(l.level), marks);
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.1.push(i),
                None => groups.push((key, vec![i])),
            }
        }
        let tallies: Vec<Tally> = has.iter().map(|h| tally(h, &groups, &died)).collect();
        scores = tallies.iter().map(|t| t.score(&died)).collect::<Vec<_>>();
        for (m, _) in &accused {
            scores[*m] = 0.0;
        }
        let best = (0..mods.len()).max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
        let Some(best) = best.filter(|b| scores[*b] > 0.0 && accused.len() < 3) else {
            break;
        };
        let chance = by_chance(scores[best], &tallies, &groups, &died, rounds);
        if chance > LIMIT {
            break;
        }
        accused.push((best, chance));
    }
    let mut rest: Vec<usize> = (0..mods.len()).filter(|m| scores[*m] > 0.0).collect();
    rest.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    Verdict {
        maps: lessons.len(),
        died: all_died,
        suspects: accused.iter().map(|(m, c)| (fact(*m), *c)).collect(),
        facts: rest.into_iter().map(fact).collect(),
    }
}

fn tally(runs: &[usize], groups: &[Group], died: &[bool]) -> Tally {
    let (mut expected, mut var) = (0.0, 0.0);
    for (_, g) in groups {
        let n = g.len() as f64;
        let with = g.iter().filter(|r| runs.contains(r)).count() as f64;
        let d = g.iter().filter(|r| died[**r]).count() as f64;
        expected += with * d / n;
        if n > 1.0 {
            var += with * (n - with) * d * (n - d) / (n * n * (n - 1.0));
        }
    }
    Tally {
        runs: runs.to_vec(),
        expected,
        spread: var.sqrt(),
    }
}

/// Share of random reshuffles where some modifier looks at least as bad.
fn by_chance(score: f64, tallies: &[Tally], groups: &[Group], died: &[bool], rounds: u32) -> f64 {
    // Always the same sequence, so that the answer does not flicker.
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut died = died.to_vec();
    let mut hits = 0;
    for _ in 0..rounds {
        for (_, g) in groups {
            for i in (1..g.len()).rev() {
                died.swap(g[i], g[below(i + 1)]);
            }
        }
        if tallies.iter().any(|t| t.score(&died) >= score - 1e-9) {
            hits += 1;
        }
    }
    f64::from(hits + 1) / f64::from(rounds + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Lang;
    use crate::maps;

    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 8) as usize % n
        }

        fn percent(&mut self, p: usize) -> bool {
            self.below(100) < p
        }
    }

    /// Modifiers of real waystones from the trade site.
    fn stones() -> Vec<Vec<Danger>> {
        let known: Vec<Danger> = maps::known(Lang::Ru).collect();
        include_str!("../tests/fixtures/waystones_ru.txt")
            .split("\n\n")
            .filter(|t| !t.contains("Неопознано"))
            .map(|t| {
                let lines: Vec<String> = t.lines().map(maps::masked).collect();
                let has = |d: &&Danger| lines.contains(&d.text);
                known.iter().filter(has).cloned().collect()
            })
            .collect()
    }

    /// Plays `n` maps; `killer` raises the chance to die from `base` to `bad`.
    fn play<'a>(
        dice: &mut Dice,
        stones: &'a [Vec<Danger>],
        n: usize,
        killer: Option<&Danger>,
        (base, bad): (usize, usize),
    ) -> Vec<Lesson<'a>> {
        (0..n)
            .map(|_| {
                let mods = &stones[dice.below(stones.len())];
                let hit = killer.is_some_and(|k| maps::is_marked(mods, k));
                Lesson {
                    level: 75 + dice.below(5) as u32,
                    mods,
                    died: dice.percent(if hit { bad } else { base }),
                }
            })
            .collect()
    }

    #[test]
    fn finds_the_killer_and_spares_the_innocent() {
        let stones = stones();
        let known: Vec<Danger> = maps::known(Lang::Ru).collect();
        let mut dice = Dice(7);
        let (mut found, mut framed, mut nobody) = (0, 0, 0);
        const GAMES: usize = 60;
        for _ in 0..GAMES {
            let k = &known[dice.below(known.len())];
            let v = judge(&play(&mut dice, &stones, 80, Some(k), (10, 80)), 200);
            found += usize::from(v.suspects.iter().any(|(f, _)| f.danger.text == k.text));
            let v = judge(&play(&mut dice, &stones, 80, None, (25, 25)), 200);
            framed += usize::from(!v.suspects.is_empty());
            let v = judge(&play(&mut dice, &stones, 80, None, (0, 0)), 200);
            nobody += v.suspects.len() + v.facts.len();
        }
        assert!(found * 10 >= GAMES * 7, "found {found} of {GAMES}");
        assert!(framed * 10 <= GAMES, "framed {framed} of {GAMES}");
        assert_eq!(nobody, 0);
    }

    #[test]
    fn harder_maps_do_not_frame_their_modifiers() {
        let bad = Danger {
            id: "a".into(),
            text: "a".into(),
        };
        let (with, none) = (vec![bad], vec![]);
        // Everyone dies on red maps, and only those have the modifier.
        let mut l = vec![];
        for i in 0..40 {
            let red = i % 2 == 0;
            let mods: &[Danger] = if red && i % 8 != 0 { &with } else { &none };
            let died = if red { i % 3 != 0 } else { i == 1 };
            l.push(Lesson {
                level: if red { 78 } else { 66 },
                mods,
                died,
            });
        }
        assert!(judge(&l, 500).suspects.is_empty());
    }

    fn run(seed: u32, from: u64, home: u64, level: u32, deaths: u32) -> MapRun {
        MapRun {
            id: "MapMesa".into(),
            seed: seed.to_string(),
            name: "Плоскогорье".into(),
            level,
            from,
            home,
            time: 300,
            deaths,
            now: false,
        }
    }

    fn stone(time: u64, title: &str, level: u32) -> Stone {
        Stone {
            time,
            title: title.into(),
            level,
            mods: Some(vec![]),
        }
    }

    fn titles(d: &Diary) -> Vec<Option<&str>> {
        d.runs
            .iter()
            .map(|r| r.stone.as_ref().map(|s| &*s.title))
            .collect()
    }

    #[test]
    fn a_map_gets_the_last_waystone_checked_in_the_hideout() {
        let mut d = Diary::default();
        // Nothing was checked yet: maps from the past are of no interest.
        assert!(!d.follow(vec![run(1, 500, 100, 79, 0)]));
        for s in [
            stone(1000, "А", 79),
            stone(1010, "Б", 79),
            stone(1020, "Низкий", 70),
            stone(1500, "С карты", 79),
        ] {
            d.check(s);
        }
        let all = || {
            vec![
                run(1, 500, 100, 79, 0),
                run(2, 1100, 900, 79, 0),
                // Went back in at once, without a look at a waystone.
                run(3, 2000, 1900, 79, 2),
            ]
        };
        assert!(d.follow(all()));
        assert_eq!(titles(&d), [Some("Б"), None]);
        assert!(!d.follow(all()), "nothing new");

        // The player says which one it was.
        let names: Vec<_> = d.choices(1).into_iter().map(|s| s.title).collect();
        assert_eq!(names, ["С карты", "Б", "А"]);
        d.assign(1, Some(stone(1010, "Б", 79)));
        assert_eq!(titles(&d), [None, Some("Б")]);

        // Raised by one level, and an exact match is better than a raised one.
        d.check(stone(3000, "Ниже", 78));
        d.follow(vec![run(4, 3100, 2900, 79, 0)]);
        d.check(stone(4000, "Ровно", 79));
        d.check(stone(4010, "Ниже 2", 78));
        d.follow(vec![run(5, 4100, 3900, 79, 0)]);
        assert_eq!(titles(&d)[2..], [Some("Ниже"), Some("Ровно")]);

        // Too long ago.
        d.check(stone(5000, "Давно", 79));
        d.follow(vec![run(6, 9000, 4900, 79, 0)]);
        assert_eq!(titles(&d)[4], None);
    }

    #[test]
    fn a_death_after_coming_back_still_counts() {
        let mut d = Diary::default();
        d.check(stone(1000, "А", 79));
        let mut r = run(1, 1100, 900, 79, 0);
        r.now = true;
        d.follow(vec![r]);
        assert_eq!(d.verdict().maps, 0, "not over yet");
        d.follow(vec![run(1, 1100, 900, 79, 1)]);
        let v = d.verdict();
        assert_eq!((v.maps, v.died), (1, 1));
        // The log was cut: what is known stays known.
        d.follow(vec![]);
        assert_eq!(d.runs[0].deaths, 1);
        let text = serde_json::to_string(&d).unwrap();
        let back: Diary = serde_json::from_str(&text).unwrap();
        assert_eq!(back.runs, d.runs);
    }

    #[test]
    fn an_unidentified_waystone_teaches_nothing() {
        let mut d = Diary::default();
        d.check(stone(1000, "А", 79));
        d.check(Stone {
            mods: None,
            ..stone(1010, "Путевой камень", 79)
        });
        d.follow(vec![run(1, 1100, 900, 79, 1)]);
        assert_eq!(titles(&d), [Some("Путевой камень")]);
        assert_eq!(d.verdict().maps, 0);
    }

    #[test]
    fn reentered_map_crossing_short_updates_verdict() {
        let mut d = Diary::default();
        d.check(stone(1000, "А", 79));
        // Left early (< SHORT) without dying: not a lesson yet.
        assert!(d.follow(vec![MapRun {
            time: SHORT - 1,
            ..run(1, 1100, 900, 79, 0)
        }]));
        assert_eq!(d.verdict().maps, 0);
        // Re-entered via portal and cleared (>= SHORT) without dying: must invalidate cache.
        assert!(d.follow(vec![MapRun {
            time: SHORT + 60,
            ..run(1, 1100, 900, 79, 0)
        }]));
        assert_eq!(d.verdict().maps, 1);
    }

    #[test]
    #[ignore = "prints how often the verdict is right"]
    fn odds() {
        let stones = stones();
        let known: Vec<Danger> = maps::known(Lang::Ru).collect();
        let mut dice = Dice(11);
        for (name, odds, guilty) in [
            ("strong 10->80", (10, 80), true),
            ("medium 15->60", (15, 60), true),
            ("nobody 25", (25, 25), false),
        ] {
            const GAMES: usize = 200;
            let mut table = vec![[0; 4]; 5];
            for _ in 0..GAMES {
                let k = guilty.then(|| &known[dice.below(known.len())]);
                let l = play(&mut dice, &stones, 100, k, odds);
                let mut ever = false;
                for n in (10..=100).step_by(2) {
                    let v = judge(&l[..n], 200);
                    let is = |f: &Fact| k.is_some_and(|k| f.danger.text == k.text);
                    ever |= v.suspects.iter().any(|(f, _)| !is(f));
                    if let Some(row) = [20, 30, 50, 80, 100].iter().position(|x| *x == n) {
                        table[row][0] += usize::from(v.suspects.iter().any(|(f, _)| is(f)));
                        table[row][1] += usize::from(v.suspects.iter().any(|(f, _)| !is(f)));
                        table[row][2] += usize::from(ever);
                    }
                }
            }
            for (n, t) in [20, 30, 50, 80, 100].iter().zip(table) {
                let p = |x: usize| x * 100 / GAMES;
                println!(
                    "{name} | {n} maps: right {}% wrong {}% ever wrong {}%",
                    p(t[0]),
                    p(t[1]),
                    p(t[2])
                );
            }
        }
    }
}
