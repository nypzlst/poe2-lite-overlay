//! The build guide the player follows: files of the game's own build planner
//! and what the author has changed since the player set the build up.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::names::{self, Names};
use crate::text;

const FILE: &str = "guides.json";
/// Real files take about ten kilobytes.
const MAX_BYTES: u64 = 1 << 20;
const MAX_FILES: usize = 60;
const MAX_ENTRIES: usize = 300;
const SCAN: Duration = Duration::from_secs(2);
/// Variants of a guide are downloaded together; only a later file is news.
const LATER: u64 = 10 * 60;

// ---------------------------------------------------------------- file

/// The game accepts a bare id wherever nothing else is said about it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Id(String),
    Full {
        id: String,
        #[serde(default)]
        weapon_set: Option<serde_json::Value>,
        #[serde(default)]
        additional_text: Option<String>,
        #[serde(default)]
        support_skills: Option<Vec<Entry>>,
    },
}

impl Entry {
    fn id(&self) -> &str {
        match self {
            Self::Id(id) | Self::Full { id, .. } => id,
        }
    }
}

#[derive(Deserialize)]
struct RawSlot {
    #[serde(default)]
    inventory_id: Option<String>,
    #[serde(default)]
    unique_name: Option<String>,
    #[serde(default)]
    additional_text: Option<String>,
    #[serde(default)]
    slot_x: u32,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    passives: Option<Vec<Entry>>,
    #[serde(default)]
    skills: Option<Vec<Entry>>,
    #[serde(default)]
    inventory_slots: Option<Vec<RawSlot>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub gem: String,
    pub supports: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worn {
    pub slot: String,
    /// Flasks share a slot, and so do charms: which of them it is.
    pub cell: u32,
    pub unique: Option<String>,
    pub base: String,
    pub mods: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guide {
    pub name: String,
    pub author: String,
    pub link: String,
    /// Passive id -> weapon sets it is taken for.
    pub passives: HashMap<String, Vec<String>>,
    pub skills: Vec<Skill>,
    pub slots: Vec<Worn>,
}

/// Colours and the like: `<rgb(1,2,3)>{text}` -> `text`.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            '{' | '}' | '\r' => {}
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// `3. +17 to Intelligence` -> `+17 to Intelligence`.
fn numbered(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = rest.strip_prefix(['.', ')'])?;
    (rest.len() + 1 < line.len() && rest.starts_with(' ')).then(|| rest.trim())
}

impl Worn {
    fn new(r: RawSlot) -> Option<Self> {
        let text = plain(&r.additional_text.unwrap_or_default());
        let unique = r.unique_name.filter(|u| !u.trim().is_empty());
        let (mut mods, mut rest) = (vec![], vec![]);
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match numbered(l) {
                Some(m) => mods.push(m.to_owned()),
                None => rest.push(l),
            }
        }
        // The first line in front of a list of modifiers is the base.
        let base = if unique.is_none() && !mods.is_empty() && !rest.is_empty() {
            rest.remove(0).to_owned()
        } else {
            String::new()
        };
        Some(Self {
            slot: r.inventory_id?,
            cell: r.slot_x,
            unique,
            base,
            mods,
            note: rest.join(" "),
        })
    }

    fn keys(&self) -> HashSet<String> {
        self.mods.iter().map(|m| text::parse_line(m).key).collect()
    }
}

impl Guide {
    pub fn parse(text: &str) -> Option<Self> {
        let raw: Raw = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let mut passives: HashMap<String, Vec<String>> = HashMap::new();
        for p in raw.passives.unwrap_or_default() {
            let set = match &p {
                Entry::Full {
                    weapon_set: Some(s),
                    ..
                } => s.to_string(),
                _ => String::new(),
            };
            let sets = passives.entry(p.id().to_owned()).or_default();
            sets.push(set);
            sets.sort();
        }
        let skills = raw.skills.unwrap_or_default().into_iter();
        let skills: Vec<Skill> = skills
            .map(|s| {
                let gem = names::tail(s.id()).to_owned();
                let (supports, note) = match s {
                    Entry::Full {
                        support_skills,
                        additional_text,
                        ..
                    } => (support_skills, additional_text),
                    Entry::Id(_) => (None, None),
                };
                let supports = supports.unwrap_or_default();
                Skill {
                    gem,
                    supports: supports
                        .iter()
                        .map(|x| names::tail(x.id()).to_owned())
                        .collect(),
                    note: plain(&note.unwrap_or_default()).trim().to_owned(),
                }
            })
            .collect();
        let slots = raw.inventory_slots.unwrap_or_default().into_iter();
        let slots: Vec<Worn> = slots.filter_map(Worn::new).collect();
        let sane = skills.len() <= MAX_ENTRIES
            && slots.len() <= MAX_ENTRIES
            && skills.iter().all(|s| s.supports.len() <= MAX_ENTRIES);
        let any = !(skills.is_empty() && slots.is_empty() && passives.is_empty());
        (sane && any).then(|| Self {
            name: plain(&raw.name.unwrap_or_default()).trim().to_owned(),
            author: plain(&raw.author.unwrap_or_default()).trim().to_owned(),
            link: raw.link.unwrap_or_default().trim().to_owned(),
            passives,
            skills,
            slots,
        })
    }

    pub fn gems(&self) -> impl Iterator<Item = &str> {
        self.skills
            .iter()
            .flat_map(|s| [&s.gem].into_iter().chain(&s.supports))
            .map(String::as_str)
    }

    /// Only a plain https address may be handed over to Windows.
    pub fn page(&self) -> Option<&str> {
        let ok = self.link.starts_with("https://")
            && self.link.len() < 500
            && self
                .link
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=%".contains(c));
        ok.then_some(self.link.as_str())
    }

    /// Versions and variants of one guide share its page.
    fn related(&self, o: &Self) -> bool {
        self.link == o.link && (!self.link.is_empty() || self.name == o.name)
    }

    /// Same content whatever the file looks like.
    pub fn same(&self, o: &Self) -> bool {
        (&self.passives, &self.skills, &self.slots) == (&o.passives, &o.skills, &o.slots)
    }

    /// How much of the build the two have in common.
    fn likeness(&self, o: &Self) -> usize {
        let set = |g: &Self| -> HashSet<String> {
            let gems = g.skills.iter().flat_map(|s| {
                let of = |x: &String| format!("{}/{x}", s.gem);
                s.supports.iter().map(of).chain([s.gem.clone()])
            });
            let worn = g.slots.iter().flat_map(|w| {
                let u = w.unique.iter().map(|u| format!("{}/{u}", w.slot));
                u.collect::<Vec<_>>()
            });
            gems.chain(worn).chain(g.passives.keys().cloned()).collect()
        };
        let (a, b) = (set(self), set(o));
        1000 * a.intersection(&b).count() / a.union(&b).count().max(1)
    }
}

// ---------------------------------------------------------------- changes

/// One thing to do, with a stable key so that it can be ticked off.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub key: String,
    pub text: String,
    /// The same names in English, as on the author's page.
    pub hint: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub title: String,
    pub hint: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub skills: Vec<Block>,
    pub gear: Vec<Block>,
    pub tree: Vec<Block>,
    /// Slots where only the numbers are different.
    pub numbers: Vec<String>,
}

impl Changes {
    pub fn steps(&self) -> impl Iterator<Item = &Step> {
        let all = self.skills.iter().chain(&self.gear).chain(&self.tree);
        all.flat_map(|b| &b.steps)
    }
}

pub fn slot_name(id: &str) -> &str {
    match id {
        "Weapon1" => "Оружие",
        "Offhand1" => "Вторая рука",
        "Weapon2" => "Оружие, второй набор",
        "Offhand2" => "Вторая рука, второй набор",
        "Helm1" => "Шлем",
        "BodyArmour1" => "Нагрудник",
        "Gloves1" => "Перчатки",
        "Boots1" => "Сапоги",
        "Amulet1" => "Амулет",
        "Belt1" => "Пояс",
        "Ring1" => "Левое кольцо",
        "Ring2" => "Правое кольцо",
        "Ring3" => "Третье кольцо",
        "Flask1" => "Флаконы",
        "Charm1" => "Обереги",
        other => other,
    }
}

struct Paired<'a, T> {
    both: Vec<(&'a T, &'a T)>,
    gone: Vec<&'a T>,
    fresh: Vec<&'a T>,
}

/// Matches things of two lists, the most similar first. `None` is "never".
fn pair<'a, T>(
    old: &'a [T],
    new: &'a [T],
    score: impl Fn(&T, &T) -> Option<usize>,
) -> Paired<'a, T> {
    let mut all = vec![];
    for (i, a) in old.iter().enumerate() {
        for (j, b) in new.iter().enumerate() {
            if let Some(s) = score(a, b) {
                all.push((std::cmp::Reverse(s), j, i));
            }
        }
    }
    all.sort_unstable();
    let mut of_new = vec![None; new.len()];
    let mut used = vec![false; old.len()];
    for (_, j, i) in all {
        if !used[i] && of_new[j].is_none() {
            used[i] = true;
            of_new[j] = Some(i);
        }
    }
    let both = new.iter().zip(&of_new);
    Paired {
        both: both.filter_map(|(b, i)| Some((&old[(*i)?], b))).collect(),
        gone: old
            .iter()
            .zip(&used)
            .filter(|(_, u)| !**u)
            .map(|(a, _)| a)
            .collect(),
        fresh: new
            .iter()
            .zip(&of_new)
            .filter(|(_, i)| i.is_none())
            .map(|(b, _)| b)
            .collect(),
    }
}

fn quoted(names: impl IntoIterator<Item = String>) -> String {
    let v: Vec<String> = names.into_iter().map(|n| format!("«{n}»")).collect();
    v.join(", ")
}

/// `Magnified Area II` -> `Magnified Area`.
fn family(en: &str) -> &str {
    match en.rsplit_once(' ') {
        Some((head, last)) if last.chars().all(|c| "IVX".contains(c)) => head,
        _ => en,
    }
}

fn skill_changes(old: &Guide, new: &Guide, n: &Names) -> Vec<Block> {
    let common = |a: &Skill, b: &Skill| {
        (a.gem == b.gem).then(|| a.supports.iter().filter(|s| b.supports.contains(s)).count())
    };
    let p = pair(&old.skills, &new.skills, common);
    let inside = |g: &Guide, gem: &str| {
        let host = g
            .skills
            .iter()
            .find(|s| s.supports.iter().any(|x| x == gem));
        host.map(|s| n.gem(&s.gem).ru)
    };
    let block = |gem: &str, steps| {
        let name = n.gem(gem);
        Block {
            title: name.ru,
            hint: name.en,
            steps,
        }
    };
    let english = |gems: &[&String]| {
        let v: Vec<String> = gems.iter().map(|g| n.gem(g).en).collect();
        v.join(", ")
    };
    let mut out = vec![];
    for s in p.gone {
        // Another copy of the gem may still be in use.
        let text = match inside(new, &s.gem).filter(|_| inside(old, &s.gem).is_none()) {
            Some(host) => format!("Убрать отдельное умение: теперь оно внутри «{host}»"),
            None => "Убрать умение".into(),
        };
        let step = Step {
            key: format!("-{}", s.gem),
            text,
            hint: String::new(),
        };
        out.push(block(&s.gem, vec![step]));
    }
    for s in p.fresh {
        let mut text = match inside(old, &s.gem).filter(|_| inside(new, &s.gem).is_none()) {
            Some(host) => format!("Поставить отдельно, раньше было внутри «{host}»"),
            None => "Добавить умение".into(),
        };
        if !s.supports.is_empty() {
            text += ". Камни: ";
            text += &quoted(s.supports.iter().map(|x| n.gem(x).ru));
        }
        let step = Step {
            key: format!("+{}", s.gem),
            text,
            hint: english(&s.supports.iter().collect::<Vec<_>>()),
        };
        out.push(block(&s.gem, vec![step]));
    }
    for (a, b) in p.both {
        let mut lost: Vec<&String> = a
            .supports
            .iter()
            .filter(|x| !b.supports.contains(x))
            .collect();
        let gained: Vec<&String> = b
            .supports
            .iter()
            .filter(|x| !a.supports.contains(x))
            .collect();
        // A higher tier takes the place of its lower one, the rest go in order.
        let mut swaps: Vec<(Option<&String>, Option<&String>)> = vec![];
        let mut others = vec![];
        for g in gained {
            let en = n.gem(g).en;
            let same = lost
                .iter()
                .position(|l| family(&n.gem(l).en) == family(&en));
            match same {
                Some(i) => swaps.push((Some(lost.remove(i)), Some(g))),
                None => others.push(g),
            }
        }
        let count = lost.len().max(others.len());
        swaps.extend((0..count).map(|i| (lost.get(i).copied(), others.get(i).copied())));
        let mut steps: Vec<Step> = swaps
            .into_iter()
            .map(|(out, put)| {
                let name = |g: &String| n.gem(g).ru;
                let text = match (out, put) {
                    (Some(o), Some(p)) => format!("Вместо «{}» поставить «{}»", name(o), name(p)),
                    (Some(o), None) => format!("Убрать «{}»", name(o)),
                    (_, p) => format!("Добавить «{}»", p.map(name).unwrap_or_default()),
                };
                let id = |g: Option<&String>| g.cloned().unwrap_or_default();
                let hint: Vec<&String> = out.into_iter().chain(put).collect();
                Step {
                    key: format!("{}:{}>{}", b.gem, id(out), id(put)),
                    text,
                    hint: english(&hint).replace(", ", " → "),
                }
            })
            .collect();
        steps.extend(note_step(&b.gem, &a.note, &b.note));
        if !steps.is_empty() {
            out.push(block(&b.gem, steps));
        }
    }
    out
}

/// The author's own words stay in the author's language.
fn note_step(of: &str, old: &str, new: &str) -> Option<Step> {
    const LONG: usize = 200;
    (old != new && !new.is_empty()).then(|| {
        let mut text: String = new.chars().take(LONG).collect();
        if text.len() < new.len() {
            text.push('…');
        }
        Step {
            key: format!("{of}#{text}"),
            text: format!("Заметка автора: {text}"),
            hint: new.to_owned(),
        }
    })
}

fn gear_changes(old: &Guide, new: &Guide, n: &Names) -> (Vec<Block>, Vec<String>) {
    let common = |a: &Worn, b: &Worn| {
        if a.slot != b.slot {
            return None;
        }
        let same = a.unique == b.unique && a.base == b.base;
        let shared = a.keys().intersection(&b.keys()).count();
        Some(if same { 1000 } else { 0 } + shared)
    };
    let p = pair(&old.slots, &new.slots, common);
    let name = |w: &Worn| match &w.unique {
        Some(u) => format!("«{}»", n.unique(u)),
        None if w.base.is_empty() => "редкая вещь".into(),
        None => format!("редкая вещь, основа «{}»", n.base(&w.base)),
    };
    let english = |w: &Worn| w.unique.clone().unwrap_or_else(|| w.base.clone());
    let list = |mods: &[String]| -> String {
        let v: Vec<String> = mods.iter().map(|m| n.modifier(m)).collect();
        v.join("; ")
    };
    let mut blocks: Vec<Block> = vec![];
    let mut numbers = vec![];
    let mut add = |slot: &str, steps: Vec<Step>| {
        if steps.is_empty() {
            return;
        }
        let title = slot_name(slot);
        match blocks.iter_mut().find(|b| b.title == title) {
            Some(b) => b.steps.extend(steps),
            None => blocks.push(Block {
                title: title.into(),
                hint: String::new(),
                steps,
            }),
        }
    };
    for (a, b) in p.both {
        let key = |what: &str| format!("{}:{}>{}:{what}", b.slot, english(a), english(b));
        let mut steps = vec![];
        if a.unique != b.unique {
            let mut text = format!("Нужно: {}. Раньше: {}", name(b), name(a));
            if b.unique.is_none() && !b.mods.is_empty() {
                text += &format!(". Свойства: {}", list(&b.mods));
            }
            steps.push(Step {
                key: key("item"),
                text,
                hint: format!("{} → {}", english(a), english(b)),
            });
        } else {
            let (was, now) = (a.keys(), b.keys());
            let pick = |of: &Worn, not: &HashSet<String>| -> Vec<String> {
                let mods = of.mods.iter();
                mods.filter(|m| !not.contains(&text::parse_line(m).key))
                    .cloned()
                    .collect()
            };
            let (gained, lost) = (pick(b, &was), pick(a, &now));
            let mut text = vec![];
            let mut hint = vec![];
            if a.base != b.base && !b.base.is_empty() {
                text.push(format!("Основа: «{}»", n.base(&b.base)));
                hint.push(b.base.clone());
            }
            if !gained.is_empty() {
                text.push(format!("Теперь нужно: {}", list(&gained)));
                hint.push(gained.join("; "));
            }
            if !lost.is_empty() {
                text.push(format!("Больше не нужно: {}", list(&lost)));
            }
            if !text.is_empty() {
                steps.push(Step {
                    key: key(&hint.join("|")) + &lost.join("|"),
                    text: text.join("\n"),
                    hint: hint.join("\n"),
                });
            } else if a.mods != b.mods {
                let title = slot_name(&b.slot).to_owned();
                if !numbers.contains(&title) {
                    numbers.push(title);
                }
            }
        }
        steps.extend(note_step(&b.slot, &a.note, &b.note));
        add(&b.slot, steps);
    }
    for (w, sign) in p
        .gone
        .iter()
        .map(|w| (w, '-'))
        .chain(p.fresh.iter().map(|w| (w, '+')))
    {
        let what = if sign == '-' {
            "Больше не нужно"
        } else {
            "Добавилось"
        };
        let mut text = format!("{what}: {}", name(w));
        if sign == '+' && w.unique.is_none() && !w.mods.is_empty() {
            text += &format!(". Свойства: {}", list(&w.mods));
        }
        let step = Step {
            key: format!("{}:{sign}{}{}", w.slot, english(w), w.mods.join("|")),
            text,
            hint: english(w),
        };
        add(&w.slot, vec![step]);
    }
    (blocks, numbers)
}

fn tree_changes(old: &Guide, new: &Guide, n: &Names) -> Vec<Block> {
    let missing = |a: &Guide, b: &Guide| -> Vec<String> {
        let ids = a.passives.keys();
        let mut v: Vec<String> = ids
            .filter(|p| !b.passives.contains_key(*p))
            .cloned()
            .collect();
        v.sort();
        v
    };
    let step = |what: &str, ids: Vec<String>| {
        if ids.is_empty() {
            return None;
        }
        let mut big: Vec<&String> = ids.iter().filter_map(|p| n.passives.get(p)).collect();
        big.sort();
        big.dedup();
        let small = ids.iter().filter(|p| !n.passives.contains_key(*p)).count();
        let text = match (big.is_empty(), small) {
            (true, _) => format!("{what} малых умений: {small}"),
            (_, 0) => format!("{what}: {}", quoted(big.into_iter().cloned())),
            _ => format!(
                "{what}: {}, и малых умений: {small}",
                quoted(big.into_iter().cloned())
            ),
        };
        Some(Step {
            key: format!("tree{what}{}", ids.join(",")),
            text,
            hint: String::new(),
        })
    };
    let moved = new.passives.iter();
    let moved: Vec<&String> = moved
        .filter(|(p, sets)| old.passives.get(*p).is_some_and(|s| s != *sets))
        .map(|(p, _)| p)
        .collect();
    let mut steps: Vec<Step> = [
        step("Снять", missing(old, new)),
        step("Взять", missing(new, old)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !moved.is_empty() {
        steps.push(Step {
            key: format!("tree~{}", moved.len()),
            text: format!("Перенести в другой набор оружия: {}", moved.len()),
            hint: String::new(),
        });
    }
    if steps.is_empty() {
        return vec![];
    }
    vec![Block {
        title: String::new(),
        hint: String::new(),
        steps,
    }]
}

pub fn compare(old: &Guide, new: &Guide, n: &Names) -> Changes {
    let (gear, numbers) = gear_changes(old, new, n);
    Changes {
        skills: skill_changes(old, new, n),
        gear,
        tree: tree_changes(old, new, n),
        numbers,
    }
}

// ---------------------------------------------------------------- shelf

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Game,
    Downloads,
}

pub struct File {
    pub path: PathBuf,
    pub place: Place,
    /// Unix time.
    pub time: u64,
    size: u64,
    text: String,
    pub guide: Guide,
}

impl File {
    pub fn title(&self) -> String {
        if self.guide.name.is_empty() {
            let stem = self.path.file_stem().unwrap_or_default();
            stem.to_string_lossy().into_owned()
        } else {
            self.guide.name.clone()
        }
    }
}

/// The version the player's character is built by. Kept as a copy: the file
/// itself is usually replaced by the next one.
#[derive(Clone, Serialize, Deserialize)]
pub struct Mine {
    pub title: String,
    pub time: u64,
    text: String,
}

/// Where to look for files.
#[derive(Clone, Default)]
pub struct Folders {
    /// `Documents\My Games\Path of Exile 2`.
    pub game: Option<PathBuf>,
    pub downloads: Option<PathBuf>,
}

impl Folders {
    fn planner(&self) -> Option<PathBuf> {
        Some(self.game.as_ref()?.join("BuildPlanner"))
    }
}

/// Time, path, folder and size of a file.
type Seen = (u64, PathBuf, Place, u64);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    pub mine: Option<Mine>,
    /// Steps the player has ticked off.
    pub done: HashSet<String>,
    #[serde(skip)]
    pub folders: Folders,
    #[serde(skip)]
    pub files: Vec<File>,
    #[serde(skip)]
    seen: Vec<Seen>,
    /// Files chosen in the game, as far as they are known.
    #[serde(skip)]
    active: Vec<PathBuf>,
    #[serde(skip)]
    pub picked: Option<PathBuf>,
    #[serde(skip)]
    own: Option<Guide>,
    /// What "all done" has replaced, in case it was pressed by mistake.
    #[serde(skip)]
    before: Option<(Mine, HashSet<String>, PathBuf)>,
    #[serde(skip)]
    scanned: Option<Instant>,
}

/// What the tab has to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No files at all, or nobody knows which one is the player's.
    Unset,
    /// Nothing newer than the player's version.
    Waiting,
    /// A newer file is there, and it says the same.
    Unchanged,
    /// Index of the file to compare with.
    Newer(usize),
}

impl Shelf {
    pub fn load() -> Self {
        crate::store::load(FILE).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = crate::store::save(FILE, self);
    }

    /// Looks into the folders, at most once in two seconds. True if there is
    /// something new to show.
    pub fn refresh(&mut self) -> bool {
        if self.scanned.is_some_and(|t| t.elapsed() < SCAN) {
            return false;
        }
        let first = self.scanned.is_none();
        self.scanned = Some(Instant::now());
        let changed = self.scan();
        let active = self.folders.game.as_deref().map(active).unwrap_or_default();
        let switched = active != self.active;
        self.active = active;
        if self.own.is_none() {
            self.own = self.mine.as_ref().and_then(|m| Guide::parse(&m.text));
        }
        // With one guide in the game there is nothing to ask about.
        if self.own.is_none()
            && let Some(i) = self.active_file()
        {
            self.take(i);
        }
        first || changed || switched
    }

    fn scan(&mut self) -> bool {
        let mut seen = vec![];
        for (dir, place) in [
            (self.folders.planner(), Place::Game),
            (self.folders.downloads.clone(), Place::Downloads),
        ] {
            for f in dir
                .iter()
                .filter_map(|d| fs::read_dir(d).ok())
                .flatten()
                .flatten()
            {
                let path = f.path();
                let ours = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("build"));
                if !ours {
                    continue;
                }
                let Some(m) = f
                    .metadata()
                    .ok()
                    .filter(|m| m.is_file() && m.len() <= MAX_BYTES)
                else {
                    continue;
                };
                let time = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                seen.push((time.map_or(0, |t| t.as_secs()), path, place, m.len()));
            }
        }
        seen.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        seen.truncate(MAX_FILES);
        // Compared with what was seen, not with what was understood: a broken
        // file must not be read again and again.
        let seen: Vec<Seen> = seen;
        if seen == self.seen {
            return false;
        }
        self.seen.clone_from(&seen);
        let mut old: Vec<File> = std::mem::take(&mut self.files);
        for (time, path, place, size) in seen {
            let known = old
                .iter()
                .position(|f| f.path == path && f.time == time && f.size == size);
            if let Some(i) = known {
                self.files.push(old.swap_remove(i));
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if let Some(guide) = Guide::parse(&text) {
                self.files.push(File {
                    path,
                    place,
                    time,
                    size,
                    text,
                    guide,
                });
            }
        }
        true
    }

    /// The file chosen in the game, if there is no doubt about it.
    fn active_file(&self) -> Option<usize> {
        let [one] = self.active.as_slice() else {
            return None;
        };
        self.files.iter().position(|f| same_path(&f.path, one))
    }

    pub fn own(&self) -> Option<&Guide> {
        self.own.as_ref()
    }

    /// The player's version alone, without a look into any folder.
    pub fn recall(&mut self) -> Option<&Guide> {
        if self.own.is_none() {
            self.own = self.mine.as_ref().and_then(|m| Guide::parse(&m.text));
        }
        self.own.as_ref()
    }

    /// From now on this file is what the character is built by.
    pub fn take(&mut self, i: usize) {
        let f = &self.files[i];
        self.mine = Some(Mine {
            title: f.title(),
            time: f.time,
            text: f.text.clone(),
        });
        self.own = Some(f.guide.clone());
        self.done.clear();
        self.picked = None;
        self.before = None;
        self.save();
    }

    /// Everything the new file asks for is done.
    pub fn finish(&mut self, i: usize) {
        let path = self.files[i].path.clone();
        let before = self.mine.clone().map(|m| (m, self.done.clone(), path));
        self.take(i);
        self.before = before;
    }

    pub fn can_reopen(&self) -> bool {
        self.before.is_some()
    }

    pub fn reopen(&mut self) {
        if let Some((mine, done, new)) = self.before.take() {
            self.own = Guide::parse(&mine.text);
            self.mine = Some(mine);
            self.done = done;
            self.picked = Some(new);
            self.save();
        }
    }

    /// The game follows another build than the one kept here.
    pub fn elsewhere(&self) -> Option<usize> {
        let (i, own, mine) = (self.active_file()?, self.own.as_ref()?, self.mine.as_ref()?);
        let f = &self.files[i];
        // Of the same guide it is another variant only if both came together;
        // otherwise it is an older or a newer version of what is kept.
        let variant = f.title() != mine.title && f.time.abs_diff(mine.time) <= LATER;
        let other = !own.related(&f.guide) || variant;
        (other && !own.same(&f.guide)).then_some(i)
    }

    /// Something newer from the same author, not just another build.
    pub fn is_update(&self, i: usize) -> bool {
        let f = &self.files[i];
        let own = self.own.as_ref().zip(self.mine.as_ref());
        own.is_some_and(|(o, m)| o.related(&f.guide) && f.time > m.time + LATER)
    }

    /// Another variant on the page of the player's guide.
    pub fn is_variant(&self, i: usize) -> bool {
        let g = &self.files[i].guide;
        self.own.as_ref().is_some_and(|o| o.related(g))
    }

    /// Files worth comparing with, newest first.
    pub fn others(&self) -> Vec<usize> {
        let own = self.own.as_ref();
        let of = |f: &File| own.is_some_and(|o| !o.same(&f.guide));
        (0..self.files.len())
            .filter(|&i| of(&self.files[i]))
            .collect()
    }

    pub fn state(&self) -> State {
        let (Some(own), Some(mine)) = (&self.own, &self.mine) else {
            return State::Unset;
        };
        if let Some(p) = &self.picked
            && let Some(i) = self.files.iter().position(|f| f.path == *p)
        {
            return State::Newer(i);
        }
        let mut titles = HashSet::new();
        let later: Vec<usize> = (0..self.files.len())
            .filter(|&i| {
                let f = &self.files[i];
                // Of several downloads of one variant only the last counts.
                own.related(&f.guide) && f.time > mine.time + LATER && titles.insert(f.title())
            })
            .collect();
        // The variant with the same name, or the most similar one.
        let best = later.iter().copied().max_by_key(|&i| {
            let f = &self.files[i];
            let named = f.title() == mine.title;
            (named, own.likeness(&f.guide), std::cmp::Reverse(i))
        });
        match best {
            None => State::Waiting,
            Some(i) if own.same(&self.files[i].guide) => State::Unchanged,
            Some(i) => State::Newer(i),
        }
    }

    /// Puts a downloaded file where the game looks for it, never over another.
    pub fn install(&mut self, i: usize) -> io::Result<()> {
        self.copy_in(&self.files[i].path)?;
        self.scanned = None;
        Ok(())
    }

    /// Takes in a file the player has pointed at, wherever it lies. Says which
    /// one of `files` it is and whether it had to be copied into the game.
    pub fn add(&mut self, from: &Path) -> Result<(usize, bool), String> {
        let small = fs::metadata(from).is_ok_and(|m| m.len() <= MAX_BYTES);
        let text = small.then(|| fs::read_to_string(from).ok()).flatten();
        let new = text
            .and_then(|t| Guide::parse(&t))
            .ok_or("Это не файл гайда. Нужен файл .build из планировщика игры.")?;
        self.scanned = None;
        self.refresh();
        let known = |s: &Self| s.files.iter().position(|f| same_path(&f.path, from));
        let twin = |s: &Self| {
            let same = |f: &File| f.guide.same(&new) && f.guide.name == new.name;
            s.files
                .iter()
                .position(|f| f.place == Place::Game && same(f))
        };
        if let Some(i) = known(self).or_else(|| twin(self)) {
            return Ok((i, false));
        }
        let to = self
            .copy_in(from)
            .map_err(|e| format!("Файл не скопировался в игру: {e}"))?;
        self.scanned = None;
        self.refresh();
        let i = self.files.iter().position(|f| f.path == to);
        i.map(|i| (i, true))
            .ok_or_else(|| "Файл не прочитался, попробуй ещё раз.".into())
    }

    fn copy_in(&self, from: &Path) -> io::Result<PathBuf> {
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let dir = self.folders.planner().ok_or_else(missing)?;
        fs::create_dir_all(&dir)?;
        let stem = from.file_stem().ok_or_else(missing)?.to_string_lossy();
        let free = (1..100)
            .map(|n| match n {
                1 => dir.join(format!("{stem}.build")),
                n => dir.join(format!("{stem} {n}.build")),
            })
            .find(|p| !p.exists())
            .ok_or_else(missing)?;
        fs::copy(from, &free)?;
        Ok(free)
    }

    /// The same text already lies in the game's folder.
    pub fn installed(&self, i: usize) -> bool {
        let g = &self.files[i].guide;
        let mut game = self.files.iter().filter(|f| f.place == Place::Game);
        game.any(|f| f.guide.same(g) && f.guide.name == g.name)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    key(a) == key(b)
}

/// Build files chosen in the game's planner. The settings of the game hold
/// one line about it; nothing else in there is looked at.
fn active(game: &Path) -> Vec<PathBuf> {
    #[derive(Deserialize)]
    struct Active {
        #[serde(default)]
        path: String,
    }
    let text = fs::read(game.join("poe2_production_Config.ini")).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let line = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("active_builds="));
    let list: Vec<Active> = line
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or_default();
    let mut out: Vec<PathBuf> = vec![];
    for a in list {
        if let Some(p) = a.path.strip_prefix("file:").map(PathBuf::from)
            && !out.iter().any(|o| same_path(o, &p))
        {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::tests::sample;
    use serde_json::{Value, json};

    fn gem(id: &str, supports: &[&str]) -> Value {
        let supports: Vec<Value> = supports
            .iter()
            .map(|s| json!({"id": format!("Metadata/Items/Gem/{s}")}))
            .collect();
        json!({"id": format!("Metadata/Items/Gems/{id}"), "level_interval": [6, 100], "support_skills": supports})
    }

    fn guide(skills: Vec<Value>, slots: Value, passives: Value) -> Value {
        json!({"name": "Snap", "author": "A", "link": "https://example.com/b", "ascendancy": "Sorceress2",
            "skills": skills, "inventory_slots": slots, "passives": passives})
    }

    fn parse(v: &Value) -> Guide {
        Guide::parse(&format!("\u{feff}{v}")).unwrap()
    }

    fn told(blocks: &[Block]) -> Vec<String> {
        let line = |b: &Block| {
            let steps: Vec<&str> = b.steps.iter().map(|s| s.text.as_str()).collect();
            format!("{}: {}", b.title, steps.join(" | "))
        };
        blocks.iter().map(line).collect()
    }

    #[test]
    fn gems_are_swapped_added_and_removed() {
        let old = parse(&guide(
            vec![
                gem(
                    "SkillGemFrostbolt",
                    &["SupportGemIcicle", "SupportGemMagnifiedEffect"],
                ),
                gem("SkillGemBlasphemy", &[]),
                gem(
                    "SkillGemCastOnCritical",
                    &["SkillGemComet", "SupportGemIcicle"],
                ),
            ],
            json!([]),
            json!([]),
        ));
        let new = parse(&guide(
            vec![
                // The other folder in the id does not make it another gem.
                json!({"id": "Metadata/Items/Gem/SkillGemFrostbolt", "support_skills": [
                    "Metadata/Items/Gems/SupportGemMagnifiedEffectTwo", "Metadata/Items/Gems/SupportGemSpellEcho"]}),
                gem("SkillGemColdSnap", &["SupportGemSpellEcho"]),
                gem("SkillGemCastOnCritical", &["SupportGemIcicle"]),
                gem("SkillGemComet", &[]),
            ],
            json!([]),
            json!([]),
        ));
        let c = compare(&old, &new, &sample());
        assert_eq!(
            told(&c.skills),
            [
                "Богохульство: Убрать умение",
                "Подрыв: Добавить умение. Камни: «Эхо чар»",
                "Комета: Поставить отдельно, раньше было внутри «Cast On Critical»",
                "Ледяная стрела: Вместо «Область I» поставить «Область II» | \
                 Вместо «Сосулька» поставить «Эхо чар»",
                "Cast On Critical: Убрать «Комета»",
            ]
        );
        assert_eq!(c.skills[3].steps[1].hint, "Icicle → Spell Echo");
        let keys: HashSet<&str> = c.steps().map(|s| s.key.as_str()).collect();
        assert_eq!(keys.len(), c.steps().count());
        assert_eq!(compare(&old, &old, &sample()), Changes::default());
    }

    /// The same skill may be there twice, as in the real guide.
    #[test]
    fn twins_are_matched_by_their_supports() {
        let twins = |a: &[&str], b: &[&str]| {
            parse(&guide(
                vec![gem("SkillGemComet", a), gem("SkillGemComet", b)],
                json!([]),
                json!([]),
            ))
        };
        let old = twins(&[], &["SupportGemIcicle", "SupportGemSpellEcho"]);
        let new = twins(&["SupportGemIcicle", "SupportGemSpellEcho"], &[]);
        assert_eq!(compare(&old, &new, &sample()), Changes::default());
        let one = parse(&guide(
            vec![gem("SkillGemComet", &["SupportGemIcicle"])],
            json!([]),
            json!([]),
        ));
        let c = compare(&old, &one, &sample());
        assert_eq!(
            told(&c.skills),
            ["Комета: Убрать умение", "Комета: Убрать «Эхо чар»"]
        );
    }

    fn rare(slot: &str, text: &str) -> Value {
        json!({"inventory_id": slot, "additional_text": text, "level_interval": [8, 100]})
    }

    #[test]
    fn gear_is_compared_by_slot() {
        let unique = |slot: &str, name: &str| json!({"inventory_id": slot, "unique_name": name});
        let old = parse(&guide(
            vec![],
            json!([
                rare(
                    "Ring2",
                    "Ruby Ring\n1. +31% to Fire Resistance\n2. +30 to maximum Life"
                ),
                rare("Amulet1", "Amber Amulet\n1. +30 to maximum Life"),
                rare("Gloves1", "Baroque Gloves\n1. +30 to maximum Life"),
                unique("Ring1", "Snakepit"),
                unique("Charm1", "Sanguis Heroum"),
                unique("Charm1", "Beira's Anguish"),
                unique("Charm1", "The Fall of the Axe"),
            ]),
            json!([]),
        ));
        let new = parse(&guide(
            vec![],
            json!([
                rare(
                    "Ring2",
                    "<b>{Ruby Ring}\n1. +36% to Fire Resistance\n2. +38 to Spirit"
                ),
                rare("Amulet1", "Amber Amulet\n1. +80 to maximum Life"),
                unique("Gloves1", "Blueflame Bracers"),
                unique("Ring1", "Snakepit"),
                unique("Charm1", "Beira's Anguish"),
                unique("Charm1", "Nascent Hope"),
            ]),
            json!([]),
        ));
        let c = compare(&old, &new, &sample());
        assert_eq!(
            told(&c.gear),
            [
                "Правое кольцо: Теперь нужно: +38 к духу\nБольше не нужно: +30 к максимуму здоровья",
                "Перчатки: Нужно: «Синее пламя». Раньше: редкая вещь, основа «Baroque Gloves»",
                "Обереги: Нужно: «Nascent Hope». Раньше: «Sanguis Heroum» | \
                 Больше не нужно: «The Fall of the Axe»",
            ]
        );
        assert_eq!(c.numbers, ["Амулет"]);
        let back = told(&compare(&new, &old, &sample()).gear);
        assert_eq!(
            back[1],
            "Перчатки: Нужно: редкая вещь, основа «Baroque Gloves». Раньше: «Синее пламя». \
             Свойства: +30 к максимуму здоровья"
        );
    }

    #[test]
    fn notes_of_the_author_are_shown_as_they_are() {
        let old = parse(&guide(
            vec![],
            json!([rare("Belt1", "Any belt")]),
            json!([]),
        ));
        let new = parse(&guide(
            vec![],
            json!([rare("Belt1", "Any belt with life")]),
            json!([]),
        ));
        let c = compare(&old, &new, &sample());
        assert_eq!(told(&c.gear), ["Пояс: Заметка автора: Any belt with life"]);
    }

    #[test]
    fn the_tree_names_what_matters() {
        let old = parse(&guide(
            vec![],
            json!([]),
            json!([{"id": "cold7"}, {"id": "s1"}, {"id": "s2"}, {"id": "w", "weapon_set": 1}]),
        ));
        let new = parse(&guide(
            vec![],
            json!([]),
            json!(["mana3", "s1", {"id": "s5"}, {"id": "s6"}, {"id": "w", "weapon_set": 2}]),
        ));
        assert_eq!(
            told(&compare(&old, &new, &sample()).tree),
            [": Снять: «Ледяной разум», и малых умений: 1 | \
              Взять: «Поток маны», и малых умений: 2 | Перенести в другой набор оружия: 1"]
        );
    }

    #[test]
    fn strange_files_do_no_harm() {
        for t in [
            "",
            "{}",
            "[]",
            "null",
            r#"{"skills": 5}"#,
            r#"{"skills": [{"x": 1}]}"#,
        ] {
            assert!(Guide::parse(t).is_none(), "{t}");
        }
        let many: Vec<Value> = (0..400).map(|i| json!(format!("g{i}"))).collect();
        assert!(Guide::parse(&json!({"skills": many}).to_string()).is_none());
        let link = |l: &str| {
            let v = json!({"link": l, "skills": ["a"], "passives": null, "author": null});
            Guide::parse(&v.to_string()).unwrap().page().is_some()
        };
        assert!(link("https://mobalytics.gg/poe-2/builds/x?a=b%2C9"));
        for bad in [
            "http://a.b",
            "file:///c:/x.exe",
            "C:\\x.exe",
            "https://a b",
            "https://a\"b",
            "",
        ] {
            assert!(!link(bad), "{bad}");
        }
    }

    struct Disk(PathBuf);

    impl Disk {
        fn new(name: &str) -> (Self, Shelf) {
            let root = std::env::temp_dir().join(format!("poe2lo-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("game/BuildPlanner")).unwrap();
            fs::create_dir_all(root.join("downloads")).unwrap();
            let folders = Folders {
                game: Some(root.join("game")),
                downloads: Some(root.join("downloads")),
            };
            let s = Shelf {
                folders,
                ..Shelf::default()
            };
            (Self(root), s)
        }

        fn write(&self, file: &str, v: &Value, time: u64) {
            let path = self.0.join(file);
            fs::write(&path, v.to_string()).unwrap();
            let f = fs::File::options().write(true).open(path).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_secs(time))
                .unwrap();
        }

        fn choose(&self, files: &[&str]) {
            let of = |f: &&str| {
                let p = self.0.join("game/BuildPlanner").join(f);
                json!({"character": "x", "path": format!("file:{}", p.display()).replace('\\', "/")})
            };
            let list: Vec<Value> = files.iter().map(of).collect();
            let text = format!(
                "\u{feff}[UI]\r\nsecret=1\r\nactive_builds={}\r\n",
                json!(list)
            );
            fs::write(self.0.join("game/poe2_production_Config.ini"), text).unwrap();
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn look(s: &mut Shelf) -> State {
        s.scanned = None;
        s.refresh();
        s.state()
    }

    fn variant(name: &str, supports: &[&str]) -> Value {
        let mut v = guide(
            vec![
                gem("SkillGemFrostbolt", supports),
                gem("SkillGemComet", &[]),
            ],
            json!([]),
            json!([]),
        );
        v["name"] = json!(name);
        v
    }

    #[test]
    fn a_later_file_of_the_same_guide_is_found() {
        let (d, mut s) = Disk::new("guide-later");
        assert_eq!(look(&mut s), State::Unset);
        let snap = variant("Snap", &["SupportGemIcicle", "SupportGemSpellEcho"]);
        d.write("game/BuildPlanner/snap.build", &snap, 1_000_000);
        d.write(
            "game/BuildPlanner/leveling.build",
            &variant("Leveling", &[]),
            1_000_001,
        );
        // Two characters with different guides: the player has to choose.
        d.choose(&["snap.build", "leveling.build"]);
        assert_eq!(look(&mut s), State::Unset);
        d.choose(&["snap.build", "snap.build"]);
        assert_eq!(look(&mut s), State::Waiting);
        assert_eq!(s.mine.as_ref().unwrap().title, "Snap");

        // A new download brings every variant; the right one has a new name.
        let comet = variant("Comet", &["SupportGemIcicle", "SupportGemMagnifiedEffect"]);
        d.write("downloads/comet.build", &comet, 2_000_001);
        d.write(
            "downloads/leveling.build",
            &variant("Leveling", &[]),
            2_000_002,
        );
        d.write("downloads/notes.txt", &json!("x"), 2_000_003);
        let mut other = variant("Snap", &["SupportGemIcicle"]);
        other["link"] = json!("https://example.com/other");
        d.write("downloads/other.build", &other, 2_000_004);
        let State::Newer(i) = look(&mut s) else {
            panic!()
        };
        assert_eq!(s.files[i].title(), "Comet");
        assert!(!s.installed(i));

        // The player may decide otherwise.
        let j = s
            .files
            .iter()
            .position(|f| f.title() == "Leveling")
            .unwrap();
        s.picked = Some(s.files[j].path.clone());
        assert_eq!(s.state(), State::Newer(j));
        assert!(s.is_update(i) && s.is_update(j));
        s.picked = None;

        s.install(i).unwrap();
        look(&mut s);
        let State::Newer(i) = s.state() else { panic!() };
        assert!(s.installed(i));
        assert!(d.0.join("game/BuildPlanner/comet.build").exists());
    }

    #[test]
    fn overwriting_the_file_does_not_lose_the_old_version() {
        let (d, mut s) = Disk::new("guide-over");
        d.write(
            "game/BuildPlanner/a.build",
            &variant("Snap", &["SupportGemIcicle"]),
            1_000_000,
        );
        d.choose(&["a.build"]);
        assert_eq!(look(&mut s), State::Waiting);
        // Downloaded again, nothing new in it.
        d.write(
            "game/BuildPlanner/a.build",
            &variant("Snap", &["SupportGemIcicle"]),
            2_000_000,
        );
        assert_eq!(look(&mut s), State::Unchanged);
        d.write(
            "game/BuildPlanner/a.build",
            &variant("Snap", &["SupportGemSpellEcho"]),
            3_000_000,
        );
        let State::Newer(i) = look(&mut s) else {
            panic!()
        };
        let c = compare(s.own().unwrap(), &s.files[i].guide, &sample());
        assert_eq!(
            told(&c.skills),
            ["Ледяная стрела: Вместо «Сосулька» поставить «Эхо чар»"]
        );

        // "All done" by mistake can be taken back.
        s.done.insert("x".into());
        s.finish(i);
        assert_eq!((look(&mut s), s.done.len()), (State::Waiting, 0));
        s.reopen();
        assert_eq!((look(&mut s), s.done.len()), (State::Newer(i), 1));

        // The same after a restart.
        let kept: Shelf = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let mut again = Shelf {
            folders: s.folders.clone(),
            ..kept
        };
        assert_eq!(look(&mut again), State::Newer(0));
        assert_eq!(again.elsewhere(), None);
    }

    #[test]
    fn variants_that_came_together_are_no_update() {
        let (d, mut s) = Disk::new("guide-variants");
        let write = |name: &str, supports: &[&str], time| {
            let file = format!("game/BuildPlanner/{name}.build");
            d.write(&file, &variant(name, supports), time);
        };
        write("Snap", &["SupportGemIcicle"], 1_000_000);
        write("Crit", &["SupportGemSpellEcho"], 1_000_001);
        d.choose(&["Snap.build"]);
        assert_eq!(look(&mut s), State::Waiting);
        assert_eq!(s.elsewhere(), None);
        let crit = s.files.iter().position(|f| f.title() == "Crit").unwrap();
        assert!(s.is_variant(crit) && !s.is_update(crit));

        // The game has the other one switched on.
        d.choose(&["Crit.build"]);
        assert_eq!(look(&mut s), State::Waiting);
        assert_eq!(s.elsewhere(), Some(crit));
        s.take(crit);
        assert_eq!(s.elsewhere(), None);

        // An old file left in the game is no other build.
        write("Crit new", &["SupportGemMagnifiedEffect"], 2_000_000);
        let State::Newer(i) = look(&mut s) else {
            panic!()
        };
        s.finish(i);
        look(&mut s);
        assert_eq!(s.elsewhere(), None);
    }

    #[test]
    fn an_existing_file_is_never_replaced() {
        let (d, mut s) = Disk::new("guide-install");
        d.write(
            "game/BuildPlanner/a.build",
            &variant("Snap", &[]),
            1_000_000,
        );
        d.write(
            "downloads/a.build",
            &variant("Snap", &["SupportGemIcicle"]),
            2_000_000,
        );
        d.choose(&["a.build"]);
        let State::Newer(i) = look(&mut s) else {
            panic!()
        };
        s.install(i).unwrap();
        let read = |f: &str| fs::read_to_string(d.0.join("game/BuildPlanner").join(f)).unwrap();
        assert!(!read("a.build").contains("Icicle"));
        assert!(read("a 2.build").contains("Icicle"));
    }

    #[test]
    fn a_guide_is_loaded_from_any_folder() {
        let (d, mut s) = Disk::new("guide-add");
        fs::create_dir_all(d.0.join("desk")).unwrap();
        let bow = variant("Bow", &["SupportGemIcicle"]);
        d.write("desk/bow.build", &bow, 1_000_000);
        d.write("desk/notes.build", &json!("x"), 1_000_000);
        look(&mut s);
        let (i, copied) = s.add(&d.0.join("desk/bow.build")).unwrap();
        assert_eq!((s.files[i].title().as_str(), copied), ("Bow", true));
        assert_eq!(s.files[i].place, Place::Game);
        assert!(d.0.join("game/BuildPlanner/bow.build").exists());
        // Once more: it is there already.
        let (again, copied) = s.add(&d.0.join("desk/bow.build")).unwrap();
        assert_eq!((again, copied), (i, false));
        assert!(!d.0.join("game/BuildPlanner/bow 2.build").exists());
        // Downloads are looked through anyway.
        d.write("downloads/snap.build", &variant("Snap", &[]), 2_000_000);
        let (i, copied) = s.add(&d.0.join("downloads/snap.build")).unwrap();
        assert_eq!((s.files[i].title().as_str(), copied), ("Snap", false));
        assert!(s.add(&d.0.join("desk/notes.build")).is_err());
        assert!(s.add(&d.0.join("desk/gone.build")).is_err());
    }

    #[test]
    fn another_build_in_the_game_is_noticed() {
        let (d, mut s) = Disk::new("guide-other");
        d.write(
            "game/BuildPlanner/a.build",
            &variant("Snap", &[]),
            1_000_000,
        );
        d.choose(&["a.build"]);
        look(&mut s);
        let mut b = variant("Bow", &["SupportGemIcicle"]);
        b["link"] = json!("https://example.com/bow");
        d.write("game/BuildPlanner/b.build", &b, 1_500_000);
        d.choose(&["b.build"]);
        assert_eq!(look(&mut s), State::Waiting);
        let i = s.elsewhere().unwrap();
        s.take(i);
        assert_eq!(
            (s.elsewhere(), s.mine.as_ref().unwrap().title.as_str()),
            (None, "Bow")
        );

        // Without a page the name has to do.
        let mut own = variant("Mine", &[]);
        own["link"] = json!("");
        d.write("game/BuildPlanner/c.build", &own, 1_600_000);
        d.choose(&["c.build"]);
        look(&mut s);
        s.take(s.elsewhere().unwrap());
        own["skills"] = json!(["Metadata/Items/Gem/SkillGemComet"]);
        d.write("game/BuildPlanner/c.build", &own, 2_600_000);
        assert!(matches!(look(&mut s), State::Newer(_)));
        assert_eq!(s.elsewhere(), None);
    }
}
