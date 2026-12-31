//! Parser for the item text the game copies on Ctrl+C. Words of both
//! languages stand side by side: they cannot be mixed up.

use crate::lang::Lang;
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
    pub chaos_dps: Option<f64>,
    pub crit: Option<f64>,
    pub aps: Option<f64>,
    pub corrupted: bool,
    pub twice_corrupted: bool,
    pub sanctified: bool,
    pub mirrored: bool,
    pub unidentified: bool,
    pub fractured: bool,
    pub prefixes: u8,
    pub suffixes: u8,
    pub mods: Vec<Mod>,
}

const SEPARATOR: &str = "--------";

/// Class names as the client prints them -> trade category.
const CATEGORIES: [(&str, &str, &str); 48] = [
    ("посохи", "staves", "weapon.staff"),
    ("боевые посохи", "quarterstaves", "weapon.warstaff"),
    ("жезлы", "wands", "weapon.wand"),
    ("скипетры", "sceptres", "weapon.sceptre"),
    ("луки", "bows", "weapon.bow"),
    ("самострелы", "crossbows", "weapon.crossbow"),
    ("копья", "spears", "weapon.spear"),
    ("кистени", "flails", "weapon.flail"),
    ("когти", "claws", "weapon.claw"),
    ("кинжалы", "daggers", "weapon.dagger"),
    ("одноручные мечи", "one hand swords", "weapon.onesword"),
    ("одноручные топоры", "one hand axes", "weapon.oneaxe"),
    ("одноручные булавы", "one hand maces", "weapon.onemace"),
    ("двуручные мечи", "two hand swords", "weapon.twosword"),
    ("двуручные топоры", "two hand axes", "weapon.twoaxe"),
    ("двуручные булавы", "two hand maces", "weapon.twomace"),
    ("талисманы", "talismans", "weapon.talisman"),
    ("удочки", "fishing rods", "weapon.rod"),
    ("ловушки", "traps", "weapon.trap"),
    ("шлемы", "helmets", "armour.helmet"),
    ("нательные доспехи", "body armours", "armour.chest"),
    ("перчатки", "gloves", "armour.gloves"),
    ("сапоги", "boots", "armour.boots"),
    ("колчаны", "quivers", "armour.quiver"),
    ("щиты", "shields", "armour.shield"),
    ("ростовые щиты", "tower shields", "armour.towershield"),
    ("тарджеты", "targes", "armour.targe"),
    ("гербовые щиты", "crest shields", "armour.crestshield"),
    ("баклеры", "bucklers", "armour.buckler"),
    ("фокусы", "foci", "armour.focus"),
    ("амулеты", "amulets", "accessory.amulet"),
    ("пояса", "belts", "accessory.belt"),
    ("кольца", "rings", "accessory.ring"),
    ("самоцветы", "jewels", "jewel"),
    ("флаконы жизни", "life flasks", "flask.life"),
    ("флаконы маны", "mana flasks", "flask.mana"),
    ("обереги", "charms", "flask.charm"),
    ("путевые камни", "waystones", "map.waystone"),
    ("плитки", "tablet", "map.tablet"),
    ("плитки", "tablets", "map.tablet"),
    ("реликвии", "relics", "sanctum.relic"),
    ("малые реликвии", "small relics", "sanctum.relic"),
    ("средние реликвии", "medium relics", "sanctum.relic"),
    ("большие реликвии", "large relics", "sanctum.relic"),
    ("камни умений", "skill gems", "gem.activegem"),
    ("камни поддержки", "support gems", "gem.supportgem"),
    ("предзнаменования", "omens", "currency.omen"),
    ("предзнаменования", "omen", "currency.omen"),
];

fn category(class: &str) -> Option<&'static str> {
    let k = name_key(class);
    let found = CATEGORIES.iter().find(|(ru, en, _)| *ru == k || *en == k);
    found.map(|(_, _, c)| *c)
}

/// Cheap check that the clipboard holds an item at all.
pub fn looks_like_item(text: &str) -> bool {
    Lang::of(text).is_some()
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
        if let Some(v) = value(l, ["Класс предмета", "Item Class"]) {
            it.class = v.to_owned();
            it.category = category(v);
        } else if let Some(v) = value(l, ["Редкость", "Rarity"]) {
            it.rarity = match name_key(v).as_str() {
                "обычный" | "normal" => Rarity::Normal,
                "волшебный" | "magic" => Rarity::Magic,
                "редкий" | "rare" => Rarity::Rare,
                "уникальный" | "unique" => Rarity::Unique,
                "валюта" | "currency" => Rarity::Currency,
                "камень" | "gem" => Rarity::Gem,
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

    pub fn is_tablet(&self) -> bool {
        self.category == Some("map.tablet")
    }

    /// Total weapon DPS across physical, elemental and chaos damage.
    pub fn total_dps(&self) -> Option<f64> {
        let sum = self.phys_dps.unwrap_or(0.0)
            + self.ele_dps.unwrap_or(0.0)
            + self.chaos_dps.unwrap_or(0.0);
        (sum > 0.0).then_some(sum)
    }

    /// Usual non-exceptional rune socket cap for this equipment category.
    pub fn normal_max_sockets(&self) -> u32 {
        match self.category {
            Some(
                "armour.chest" | "weapon.staff" | "weapon.warstaff" | "weapon.bow"
                | "weapon.crossbow" | "weapon.twosword" | "weapon.twoaxe" | "weapon.twomace"
                | "weapon.talisman",
            ) => 2,
            Some(c)
                if c.starts_with("weapon.")
                    || (c.starts_with("armour.") && c != "armour.quiver") =>
            {
                1
            }
            _ => 0,
        }
    }

    /// True for PoE 2 Exceptional items (quality > 20% or extra rune sockets).
    pub fn is_exceptional(&self) -> bool {
        if self.rarity == Rarity::Gem || self.is_waystone() || self.is_tablet() {
            return false;
        }
        let extra_quality = self.quality.is_some_and(|q| q > 20);
        let max_s = self.normal_max_sockets();
        let extra_sockets = max_s > 0 && self.sockets > max_s;
        extra_quality || extra_sockets
    }

    /// True for Normal (white) bases commonly sought for Orb of Chance.
    pub fn is_chance_base(&self) -> bool {
        if self.rarity != Rarity::Normal || self.corrupted {
            return false;
        }
        let k = name_key(&self.base);
        matches!(
            k.as_str(),
            "heavy belt"
                | "тяжёлый пояс"
                | "тяжелый пояс"
                | "stellar amulet"
                | "звёздный амулет"
                | "звездный амулет"
                | "sapphire ring"
                | "кольцо с сапфиром"
                | "utility belt"
                | "пояс с карманами"
        )
    }

    /// Maximum prefix/suffix slots for rare/magic gear (`None` if not applicable).
    pub fn max_affixes(&self) -> Option<u8> {
        if self.prefixes == 0 && self.suffixes == 0 {
            return None;
        }
        match (self.rarity, self.category) {
            (Rarity::Magic, _) => Some(1),
            (Rarity::Rare, Some("jewel")) => Some(2),
            (Rarity::Rare, _) => Some(3),
            _ => None,
        }
    }
}

fn value<'a>(line: &'a str, names: [&str; 2]) -> Option<&'a str> {
    let rest = names.iter().find_map(|n| line.strip_prefix(n));
    rest?.trim_start().strip_prefix(':').map(str::trim)
}

fn read_flag(it: &mut Item, l: &str) {
    match l {
        "Осквернено" | "Corrupted" => it.corrupted = true,
        "Дважды осквернено" | "Twice Corrupted" => {
            it.corrupted = true;
            it.twice_corrupted = true;
        }
        "Освящено" | "Sanctified" => it.sanctified = true,
        "Отражено" | "Отзеркалено" | "Mirrored" => it.mirrored = true,
        "Расколотый предмет" | "Fractured Item" => it.fractured = true,
        _ if l.starts_with("Неопознано") || l.starts_with("Unidentified") => {
            it.unidentified = true
        }
        _ => {}
    }
}

fn read_names(it: &mut Item, names: &[&str], db: &Db) {
    let full = names.last().copied().unwrap_or_default();
    let base = full.strip_suffix(" высокого качества").unwrap_or(full);
    let base = base.strip_prefix("Superior ").unwrap_or(base);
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
    let waystone = ["Путевой камень", "Waystone"];
    if waystone.iter().any(|w| it.base.starts_with(w)) {
        it.category = Some("map.waystone");
        let tier = ["(Ур. ", "(Tier "];
        let tier = tier.iter().find_map(|t| it.base.split_once(t));
        it.waystone_tier = tier.and_then(|(_, r)| first_number(r)).map(|n| n as u32);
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
    let (mut phys, mut ele, mut chaos) = (0.0, 0.0, 0.0);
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
            "Качество" | "Quality" => it.quality = int,
            n if n.starts_with("Качество (") || n.starts_with("Quality (") => {
                it.quality = int
            }
            "Броня" | "Armour" => it.armour = num,
            "Уклонение" | "Evasion Rating" => it.evasion = num,
            "Энергетический щит" | "Energy Shield" => it.energy_shield = num,
            "Рунический барьер" | "Runic Ward" => it.ward = num,
            "Шанс блока" | "Block chance" | "Block Chance" => it.block = num,
            "Дух" | "Spirit" => it.spirit = num,
            "Физический урон" | "Physical Damage" => phys = damage(v),
            "Урон от огня"
            | "Урон от холода"
            | "Урон от молнии"
            | "Урон от стихий"
            | "Fire Damage"
            | "Cold Damage"
            | "Lightning Damage"
            | "Elemental Damage" => ele += damage(v),
            "Урон от хаоса" | "Chaos Damage" => chaos += damage(v),
            "Шанс крит. попадания" | "Шанс критического удара" | "Critical Hit Chance" => {
                it.crit = num
            }
            "Атак в секунду" | "Attacks per Second" => it.aps = num,
            "Уровень предмета" | "Item Level" => it.ilvl = int,
            "Уровень путевого камня" | "Waystone Tier" => {
                it.waystone_tier = int
            }
            "Доступно возрождений"
            | "Редкость предметов"
            | "Размер групп монстров"
            | "Шанс выпадения путевого камня"
            | "Редкость монстров"
            | "Эффективность монстров"
            | "Волшебные монстры"
            | "Редкие монстры"
            | "Revives Available"
            | "Item Rarity"
            | "Pack Size"
            | "Waystone Drop Chance"
            | "Monster Rarity"
            | "Monster Effectiveness"
            | "Magic Monsters"
            | "Rare Monsters" => {
                let v = v.trim_end_matches("(augmented)").trim_end();
                it.waystone_facts.push((name.trim().into(), v.into()));
            }
            "Уровень" | "Level" => {
                it.level = int;
                uncut_level = int;
            }
            "Гнезда" | "Гнёзда" | "Sockets" => {
                it.sockets = v.split_whitespace().count() as u32
            }
            "Размер стопки" | "Stack Size" => it.stack = int.unwrap_or(1).max(1),
            _ => {}
        }
    }
    if let Some(aps) = it.aps {
        it.phys_dps = (phys > 0.0).then_some(phys * aps);
        it.ele_dps = (ele > 0.0).then_some(ele * aps);
        it.chaos_dps = (chaos > 0.0).then_some(chaos * aps);
    }
    if it.rarity == Rarity::Gem {
        it.level = it.level.or(uncut_level);
    }
}

fn header(l: &str) -> Option<Mod> {
    let body = l.strip_prefix('{')?.trim_end_matches('}').trim();
    // The name of the modifier may be any word.
    let what = body.split('"').next().unwrap_or(body);
    let has = |s: [&str; 2]| s.iter().any(|w| what.contains(w));
    let kind = if has(["Расколотое", "Fractured"]) {
        Kind::Fractured
    } else if has(["Очернённое", "Desecrated"]) {
        Kind::Desecrated
    } else if has(["Ремесленное", "Crafted"]) {
        Kind::Crafted
    } else if has(["Собственное свойство", "Implicit"]) {
        Kind::Implicit
    } else if has(["Улучшение", "Enhancement"]) || has(["Зачарование", "Enchantment"])
    {
        Kind::Enchant
    } else {
        Kind::Explicit
    };
    let affix = if has(["Префикс", "Prefix"]) {
        Some(Affix::Prefix)
    } else if has(["Суффикс", "Suffix"]) {
        Some(Affix::Suffix)
    } else {
        None
    };
    let tier = ["(Уровень:", "(Tier:"]
        .iter()
        .find_map(|t| body.split_once(t))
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

/// Marks such as "(rune)" stay in English in every language.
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
    fn strip_unscalable(s: &str) -> &str {
        ["— Неизменяемое значение", "— Unscalable Value"]
            .iter()
            .find_map(|t| s.strip_suffix(t))
            .map_or(s, str::trim_end)
    }
    for s in sections.iter().skip(1) {
        let mut current: Option<(Mod, Vec<&str>)> = None;
        for l in s {
            if let Some(h) = header(l) {
                match h.affix {
                    Some(Affix::Prefix) => it.prefixes = it.prefixes.saturating_add(1),
                    Some(Affix::Suffix) => it.suffixes = it.suffixes.saturating_add(1),
                    None => {}
                }
                if let Some((m, lines)) = current.replace((h, vec![])) {
                    push_mods(it, db, cat, &m, &lines);
                }
                continue;
            }
            // Tags like `(implicit)` and `— Unscalable Value` can appear in either order.
            let l1 = strip_unscalable(l);
            let (body1, tag1) = split_tag(l1);
            let body2 = strip_unscalable(body1);
            let (body, tag2) = split_tag(body2);
            let tag = tag1.or(tag2);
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
