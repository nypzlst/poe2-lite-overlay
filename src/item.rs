//! Parser for the item text the Russian client copies on Ctrl+C.

use crate::statdb::{Db, Kind, StatMatch};
use crate::text::{first_number, name_key};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rarity {
    #[default]
    Normal,
    Magic,
    Rare,
    Unique,
    Currency,
    Gem,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Affix {
    Prefix,
    Suffix,
}

#[derive(Clone, Debug)]
pub struct Mod {
    pub kind: Kind,
    pub affix: Option<Affix>,
    pub tier: Option<u32>,
    pub text: String,
    pub stat: Option<StatMatch>,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub class: String,
    pub category: Option<&'static str>,
    pub rarity: Rarity,
    pub name: Option<String>,
    /// Base type exactly as the trade site spells it, when recognised.
    pub base: String,
    pub base_known: bool,
    /// Trade id for currency and other bulk goods.
    pub currency_id: Option<String>,
    pub stack: u32,
    pub ilvl: Option<u32>,
    pub level: Option<u32>,
    pub waystone_tier: Option<u32>,
    /// What the waystone promises: revivals, rarity, pack size.
    pub waystone_facts: Vec<(String, String)>,
    pub quality: Option<u32>,
    pub sockets: u32,
    pub armour: Option<f64>,
    pub evasion: Option<f64>,
    pub energy_shield: Option<f64>,
    pub ward: Option<f64>,
    pub block: Option<f64>,
    pub spirit: Option<f64>,
    pub phys_dps: Option<f64>,
    pub ele_dps: Option<f64>,
    pub crit: Option<f64>,
    pub aps: Option<f64>,
    pub corrupted: bool,
    pub mirrored: bool,
    pub unidentified: bool,
    pub fractured: bool,
    pub mods: Vec<Mod>,
}

const SEPARATOR: &str = "--------";

/// Class names as the client prints them (plural) -> trade category.
const CATEGORIES: [(&str, &str); 46] = [
    ("посохи", "weapon.staff"),
    ("боевые посохи", "weapon.warstaff"),
    ("жезлы", "weapon.wand"),
    ("скипетры", "weapon.sceptre"),
    ("луки", "weapon.bow"),
    ("самострелы", "weapon.crossbow"),
    ("арбалеты", "weapon.crossbow"),
    ("копья", "weapon.spear"),
    ("кистени", "weapon.flail"),
    ("цепы", "weapon.flail"),
    ("когти", "weapon.claw"),
    ("кинжалы", "weapon.dagger"),
    ("одноручные мечи", "weapon.onesword"),
    ("одноручные топоры", "weapon.oneaxe"),
    ("одноручные булавы", "weapon.onemace"),
    ("двуручные мечи", "weapon.twosword"),
    ("двуручные топоры", "weapon.twoaxe"),
    ("двуручные булавы", "weapon.twomace"),
    ("талисманы", "weapon.talisman"),
    ("удочки", "weapon.rod"),
    ("ловушки", "weapon.trap"),
    ("шлемы", "armour.helmet"),
    ("нательные доспехи", "armour.chest"),
    ("нательная броня", "armour.chest"),
    ("перчатки", "armour.gloves"),
    ("сапоги", "armour.boots"),
    ("обувь", "armour.boots"),
    ("колчаны", "armour.quiver"),
    ("щиты", "armour.shield"),
    ("баклеры", "armour.buckler"),
    ("фокусы", "armour.focus"),
    ("амулеты", "accessory.amulet"),
    ("пояса", "accessory.belt"),
    ("кольца", "accessory.ring"),
    ("самоцветы", "jewel"),
    ("флаконы жизни", "flask.life"),
    ("флаконы маны", "flask.mana"),
    ("обереги", "flask.charm"),
    ("путевые камни", "map.waystone"),
    ("плитки", "map.tablet"),
    ("реликвии", "sanctum.relic"),
    ("камни умений", "gem.activegem"),
    ("камни поддержки", "gem.supportgem"),
    ("мета-камни", "gem.metagem"),
    ("руны", "currency.rune"),
    ("предсказания", "currency.omen"),
];

fn category(class: &str) -> Option<&'static str> {
    let k = name_key(class);
    CATEGORIES.iter().find(|(n, _)| *n == k).map(|(_, c)| *c)
}

/// Cheap check that the clipboard holds an item at all.
pub fn looks_like_item(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with("Класс предмета:")
}

pub fn parse(text: &str, db: &Db) -> Option<Item> {
    let text = text.trim_start_matches('\u{feff}');
    let mut sections: Vec<Vec<&str>> = vec![vec![]];
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if l == SEPARATOR {
            sections.push(vec![]);
        } else if let Some(s) = sections.last_mut() {
            s.push(l);
        }
    }

    let mut it = Item {
        stack: 1,
        ..Item::default()
    };
    let mut names: Vec<&str> = vec![];
    for l in &sections[0] {
        if let Some(v) = value(l, "Класс предмета") {
            it.class = v.to_owned();
            it.category = category(v);
        } else if let Some(v) = value(l, "Редкость") {
            it.rarity = match name_key(v).as_str() {
                "обычный" => Rarity::Normal,
                "волшебный" => Rarity::Magic,
                "редкий" => Rarity::Rare,
                "уникальный" => Rarity::Unique,
                "валюта" => Rarity::Currency,
                "камень" => Rarity::Gem,
                _ => Rarity::Other,
            };
        } else {
            names.push(l);
        }
    }
    if it.class.is_empty() || names.is_empty() {
        return None;
    }

    for l in sections.iter().skip(1).flatten() {
        read_flag(&mut it, l);
    }
    read_names(&mut it, &names, db);
    read_properties(&mut it, &sections);
    read_mods(&mut it, &sections, db);
    Some(it)
}

impl Item {
    pub fn is_waystone(&self) -> bool {
        self.category == Some("map.waystone")
    }
}

fn value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.strip_prefix(name)?
        .trim_start()
        .strip_prefix(':')
        .map(str::trim)
}

fn read_flag(it: &mut Item, l: &str) {
    match l {
        "Осквернено" | "Дважды осквернено" => it.corrupted = true,
        "Отражено" | "Отзеркалено" => it.mirrored = true,
        "Расколотый предмет" => it.fractured = true,
        _ if l.starts_with("Неопознано") => it.unidentified = true,
        _ => {}
    }
}

fn read_names(it: &mut Item, names: &[&str], db: &Db) {
    let full = names.last().copied().unwrap_or_default();
    let base = full.strip_suffix(" высокого качества").unwrap_or(full);
    if names.len() > 1 {
        it.name = Some(names[0].to_owned());
    }
    it.currency_id = db.currency_id(base).map(str::to_owned);
    match db.base(base) {
        Some((b, _)) => {
            it.base = b.to_owned();
            it.base_known = true;
            // Magic items carry their affixes in the name; keep it for display.
            if it.name.is_none() && it.rarity == Rarity::Magic && name_key(b) != name_key(base) {
                it.name = Some(base.to_owned());
            }
        }
        None => it.base = base.to_owned(),
    }
    // `Путевой камень (Ур. 15)`: the level is a part of the base type.
    if let Some(rest) = it.base.strip_prefix("Путевой камень") {
        it.category = Some("map.waystone");
        it.waystone_tier = rest
            .split_once("(Ур. ")
            .and_then(|(_, r)| first_number(r))
            .map(|n| n as u32);
    }
}

/// `49-82 (augmented), 3-7` -> average damage per hit.
fn damage(v: &str) -> f64 {
    v.split(',')
        .filter_map(|part| {
            let (a, b) = part.trim().split_once('-')?;
            Some((first_number(a)? + first_number(b)?) / 2.0)
        })
        .sum()
}

fn read_properties(it: &mut Item, sections: &[Vec<&str>]) {
    let (mut phys, mut ele) = (0.0, 0.0);
    let mut uncut_level = None;
    for l in sections.iter().skip(1).flatten() {
        if l.starts_with('{') {
            break;
        }
        let Some((name, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim();
        let num = first_number(v);
        let int = num.map(|n| n as u32);
        match name.trim() {
            "Качество" => it.quality = int,
            "Броня" => it.armour = num,
            "Уклонение" => it.evasion = num,
            "Энергетический щит" => it.energy_shield = num,
            "Рунический барьер" => it.ward = num,
            "Шанс блока" => it.block = num,
            "Дух" => it.spirit = num,
            "Физический урон" => phys = damage(v),
            "Урон от огня" | "Урон от холода" | "Урон от молнии" | "Урон от стихий" => {
                ele += damage(v)
            }
            "Шанс крит. попадания" | "Шанс критического удара" => {
                it.crit = num
            }
            "Атак в секунду" => it.aps = num,
            "Уровень предмета" => it.ilvl = int,
            "Уровень путевого камня" => it.waystone_tier = int,
            "Доступно возрождений"
            | "Редкость предметов"
            | "Размер групп монстров"
            | "Шанс выпадения путевого камня"
            | "Редкость монстров"
            | "Эффективность монстров" => {
                let v = v.trim_end_matches("(augmented)").trim_end();
                it.waystone_facts.push((name.trim().into(), v.into()));
            }
            "Уровень" => {
                it.level = int;
                uncut_level = int;
            }
            "Гнезда" | "Гнёзда" => it.sockets = v.split_whitespace().count() as u32,
            "Размер стопки" => it.stack = int.unwrap_or(1).max(1),
            _ => {}
        }
    }
    if let Some(aps) = it.aps {
        it.phys_dps = (phys > 0.0).then_some(phys * aps);
        it.ele_dps = (ele > 0.0).then_some(ele * aps);
    }
    if it.rarity == Rarity::Gem {
        it.level = it.level.or(uncut_level);
    }
}

fn header(l: &str) -> Option<Mod> {
    let body = l.strip_prefix('{')?.trim_end_matches('}').trim();
    let has = |s: &str| body.contains(s);
    let kind = if has("Расколотое") {
        Kind::Fractured
    } else if has("Очернённое") {
        Kind::Desecrated
    } else if has("Ремесленное") {
        Kind::Crafted
    } else if has("Собственное свойство") {
        Kind::Implicit
    } else if body.starts_with("Улучшение") {
        Kind::Enchant
    } else {
        Kind::Explicit
    };
    let affix = if has("Префикс") {
        Some(Affix::Prefix)
    } else if has("Суффикс") {
        Some(Affix::Suffix)
    } else {
        None
    };
    let tier = body
        .split_once("(Уровень:")
        .and_then(|(_, r)| first_number(r.split(')').next()?))
        .map(|n| n as u32);
    Some(Mod {
        kind,
        affix,
        tier,
        text: String::new(),
        stat: None,
    })
}

/// Marks such as "(rune)" the client leaves in English on every language.
fn split_tag(l: &str) -> (&str, Option<Kind>) {
    for (tag, k) in [
        ("(rune)", Kind::Rune),
        ("(implicit)", Kind::Implicit),
        ("(enchant)", Kind::Enchant),
        ("(crafted)", Kind::Crafted),
        ("(fractured)", Kind::Fractured),
        ("(desecrated)", Kind::Desecrated),
    ] {
        if let Some(t) = l.strip_suffix(tag) {
            return (t.trim_end(), Some(k));
        }
    }
    (l, None)
}

fn read_mods(it: &mut Item, sections: &[Vec<&str>], db: &Db) {
    let detailed = sections.iter().flatten().any(|l| l.starts_with('{'));
    let cat = it.category;
    for s in sections.iter().skip(1) {
        let mut current: Option<(Mod, Vec<&str>)> = None;
        for l in s {
            if let Some(h) = header(l) {
                if let Some((m, lines)) = current.replace((h, vec![])) {
                    push_mods(it, db, cat, &m, &lines);
                }
                continue;
            }
            let l = l
                .strip_suffix("— Неизменяемое значение")
                .map_or(*l, str::trim_end);
            let (body, tag) = split_tag(l);
            if let Some((m, lines)) = &mut current {
                if let Some(k) = tag {
                    m.kind = k;
                }
                lines.push(body);
                continue;
            }
            // Without headers only lines the site knows can be modifiers.
            let kind = match tag {
                Some(k) => k,
                None if !detailed && it.ilvl.is_some() => Kind::Explicit,
                None => continue,
            };
            let stat = db.find(kind, cat, body);
            if tag.is_some() || stat.is_some() {
                it.mods.push(Mod {
                    kind,
                    affix: None,
                    tier: None,
                    text: body.to_owned(),
                    stat,
                });
            }
        }
        if let Some((m, lines)) = current {
            push_mods(it, db, cat, &m, &lines);
        }
    }
}

/// One header may cover one multi-line stat or several separate stats.
fn push_mods(it: &mut Item, db: &Db, cat: Option<&str>, head: &Mod, lines: &[&str]) {
    let mut i = 0;
    while i < lines.len() {
        let mut taken = 1;
        let mut text = lines[i].to_owned();
        let mut stat = None;
        for n in (1..=lines.len() - i).rev() {
            let joined = lines[i..i + n].join("\n");
            stat = db.find(head.kind, cat, &joined);
            if stat.is_some() {
                (taken, text) = (n, joined);
                break;
            }
        }
        it.mods.push(Mod {
            text,
            stat,
            ..head.clone()
        });
        i += taken;
    }
}
