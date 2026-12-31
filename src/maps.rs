//! Waystones: which modifiers the player calls dangerous, and a search string
//! for the stash made from the same list.

use serde::{Deserialize, Serialize};

use crate::item::Mod;
use crate::lang::Lang;
use crate::text;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Danger {
    /// Trade-site stat, or the text itself when the site has no such stat.
    pub id: String,
    /// Wording from the game with `#` in place of numbers.
    pub text: String,
}

type Group = (
    &'static str,
    &'static [(&'static str, &'static str, &'static str)],
);

/// Everything that turned up on a hundred waystones of levels 9 to 16, worded
/// the way the item itself does it, in both languages: the site's dictionary
/// differs in places.
pub const GROUPS: [Group; 3] = [
    (
        "Бьют больнее",
        &[
            (
                "1890519597",
                "#% увеличение урона монстров",
                "#% increased Monster Damage",
            ),
            (
                "3909654181",
                "Скорость атаки, сотворения чар и передвижения монстров повышена на #%",
                "Monsters have #% increased Attack, Cast and Movement Speed",
            ),
            (
                "2753083623",
                "Монстры имеют #% повышение шанса критического удара",
                "Monsters have #% increased Critical Hit Chance",
            ),
            (
                "57326096",
                "+#% к бонусу критического урона монстров",
                "Monsters have +#% Critical Damage Bonus",
            ),
            (
                "1898978455",
                "Урон монстров пробивает #% сопротивлений стихиям",
                "Monster Damage Penetrates #% Elemental Resistances",
            ),
            (
                "92381065",
                "Монстры наносят #% от их урона в виде дополнительного урона от огня",
                "Monsters deal #% of Damage as Extra Fire",
            ),
            (
                "211727",
                "Монстры наносят #% от их урона в виде дополнительного урона от холода",
                "Monsters deal #% of Damage as Extra Cold",
            ),
            (
                "512071314",
                "Монстры наносят #% от их урона в виде дополнительного урона от молнии",
                "Monsters deal #% of Damage as Extra Lightning",
            ),
            (
                "2200661314",
                "Монстры наносят #% от их урона в виде дополнительного урона хаосом",
                "Monsters deal #% of Damage as Extra Chaos",
            ),
            (
                "1879340377",
                "Монстры разрушают броню в размере #% от нанесенного физического урона",
                "Monsters Break Armour equal to #% of Physical Damage dealt",
            ),
            (
                "1588049749",
                "Меткость монстров повышена на #%",
                "Monsters have #% increased Accuracy Rating",
            ),
            (
                "2506820610",
                "Монстры с #% шансом могут наложить кровотечение при нанесении удара",
                "Monsters have #% chance to inflict Bleeding on Hit",
            ),
            (
                "95221307",
                "Монстры с #% шансом могут наложить отравление при нанесении удара",
                "Monsters have #% chance to Poison on Hit",
            ),
            (
                "3877264671",
                "#% усиление наложения стихийных состояний у монстров",
                "Monster have #% increased Elemental Ailment Application",
            ),
            (
                "115425161",
                "Монстры имеют #% увеличение накопления шкалы оглушения",
                "Monsters have #% increased Stun Buildup",
            ),
        ],
    ),
    (
        "Мешают тебе",
        &[
            (
                "3376488707",
                "-#% максимум сопротивлений игроков",
                "-#% maximum Player Resistances",
            ),
            (
                "4181072906",
                "Скорость восстановления здоровья и энергетического щита игроков на #% меньше",
                "Players have #% less Recovery Rate of Life and Energy Shield",
            ),
            (
                "2549889921",
                "Игроки получают уменьшение зарядов флакона на #%",
                "Players gain #% reduced Flask Charges",
            ),
            (
                "941368244",
                "Игроки имеют на #% меньше скорости перезарядки умений",
                "Players have #% less Cooldown Recovery Rate",
            ),
            (
                "554690751",
                "Область проклята Уязвимостью к стихиям",
                "Players are periodically Cursed with Elemental Weakness",
            ),
            (
                "2029171424",
                "Область проклята Слабостью",
                "Players are periodically Cursed with Enfeeble",
            ),
            (
                "1629357380",
                "Область проклята Путами времени",
                "Players are periodically Cursed with Temporal Chains",
            ),
            (
                "133340941",
                "В области есть участки подожженной земли",
                "Area has patches of Ignited Ground",
            ),
            (
                "349586058",
                "Область имеет участки замерзшей земли",
                "Area has patches of Chilled Ground",
            ),
            (
                "3477720557",
                "Область содержит участки заряженной земли",
                "Area has patches of Shocked Ground",
            ),
        ],
    ),
    (
        "Дольше живут",
        &[
            (
                "95249895",
                "На #% больше здоровья монстров",
                "#% more Monster Life",
            ),
            (
                "2887760183",
                "Монстры получают #% от максимума здоровья в виде дополнительного энергетического щита",
                "Monsters gain #% of maximum Life as Extra maximum Energy Shield",
            ),
            (
                "1054098949",
                "+#% к сопротивлению монстров стихиям",
                "+#% Monster Elemental Resistances",
            ),
            ("2539290279", "Монстры бронированы", "Monsters are Armoured"),
            ("2570249991", "Монстры уклончивы", "Monsters are Evasive"),
            (
                "337935900",
                "Монстры получают #% уменьшение дополнительного урона от критических ударов",
                "Monsters take #% reduced Extra Damage from Critical Hits",
            ),
            (
                "3796523155",
                "На #% меньше эффекта проклятий на монстрах",
                "#% less effect of Curses on Monsters",
            ),
            (
                "1994551050",
                "Монстры имеют #% увеличение порога состояний",
                "Monsters have #% increased Ailment Threshold",
            ),
            (
                "4101943684",
                "Монстры имеют #% увеличение порога оглушения",
                "Monsters have #% increased Stun Threshold",
            ),
        ],
    ),
];

/// The rest of what a waystone says; a search must not trip over it. The last
/// two lines are suffix names, magic waystones have them in the title.
const AROUND: &str = "\
Путевой камень Путевые камни Уровень монстров Уровень предмета
Доступно возрождений Редкость предметов Редкость монстров Размер групп монстров
Эффективность монстров Шанс выпадения путевого камня Осквернено Неопознано
Волшебные монстры Редкие монстры
Можно использовать в Машине картоходца, чтобы войти на карту. Путевые камни одноразовые.
огня выносливости препятствия удушения преодоления призмы барьера восприимчивости непоколебимых
уклонения ослабления утомления порчеустойчивости засухи разъедания наледи шока замедления";

const AROUND_EN: &str = "\
Waystone Monster Level Item Level Revives Available Item Rarity Monster Rarity Pack Size
Monster Effectiveness Magic Monsters Rare Monsters Waystone Drop Chance Corrupted Unidentified
Can be used in a Map Device, allowing you to enter a Map. Waystones can only be used once.
of Buffering of Drought of Enduring of Enfeebling of Erosion of Evasion of Exposure of Fatigue
of Flames of Hexwarding of Obstruction of Overpowering of Shocking of Sleet of Slowing
of Smothering of the Prism of the Unwavering";

/// The game's search box does not take more.
pub const MAX_SEARCH: usize = 250;

pub fn known(lang: Lang) -> impl Iterator<Item = Danger> {
    let all = GROUPS.iter().flat_map(|g| g.1);
    all.map(move |(id, ru, en)| Danger {
        id: format!("explicit.stat_{id}"),
        text: match lang {
            Lang::Ru => *ru,
            Lang::En => *en,
        }
        .into(),
    })
}

/// The player has switched the language of the game.
pub fn translate(list: &mut [Danger], lang: Lang) {
    for d in list {
        if let Some(k) = known(lang).find(|k| k.id == d.id) {
            d.text = k.text;
        }
    }
}

pub(crate) fn masked(t: &str) -> String {
    let clean = text::without_ranges(t);
    let mut out = String::new();
    let mut chars = clean.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
            while chars.peek().is_some_and(char::is_ascii_digit) {
                chars.next();
            }
            if chars.peek() == Some(&'.') {
                let mut look = chars.clone();
                look.next();
                if look.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                    while chars.peek().is_some_and(char::is_ascii_digit) {
                        chars.next();
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl Danger {
    pub fn of(m: &Mod) -> Self {
        let text = masked(&m.text);
        let id = m.stat.as_ref().and_then(|s| s.ids.first());
        Self {
            id: id.unwrap_or(&text).clone(),
            text,
        }
    }
}

/// Either is enough: the site renumbers stats, the game rewords them.
pub fn is_marked(list: &[Danger], d: &Danger) -> bool {
    list.iter().any(|x| x.id == d.id || x.text == d.text)
}

pub fn toggle(list: &mut Vec<Danger>, d: Danger) {
    if is_marked(list, &d) {
        list.retain(|x| x.id != d.id && x.text != d.text);
    } else {
        list.push(d);
    }
}

/// Shortest set of phrases that together occur in every dangerous modifier
/// and in nothing else a waystone can say.
fn phrases(list: &[Danger], lang: Lang) -> Vec<String> {
    const SHORTEST: usize = 8;
    const LONGEST: usize = 40;
    let mut safe: Vec<String> = known(lang)
        .filter(|k| !is_marked(list, k))
        .map(|k| k.text.to_lowercase())
        .collect();
    let around = match lang {
        Lang::Ru => AROUND,
        Lang::En => AROUND_EN,
    };
    safe.extend(around.lines().map(str::to_lowercase));
    let mut left: Vec<String> = list.iter().map(|d| d.text.to_lowercase()).collect();

    let mut candidates: Vec<(String, String)> = vec![];
    for part in list
        .iter()
        .flat_map(|d| d.text.split(|c: char| !c.is_alphabetic() && c != ' '))
    {
        let part = part.trim();
        let starts = part
            .char_indices()
            .filter(|(i, c)| *c != ' ' && (*i == 0 || part[..*i].ends_with(' ')));
        for (start, _) in starts {
            let tail = &part[start..];
            let ends = tail.char_indices().map(|(i, c)| i + c.len_utf8());
            for end in ends.skip(SHORTEST - 1).take(LONGEST) {
                let phrase = &tail[..end];
                let low = phrase.to_lowercase();
                // Waystones have random names of two words: a short piece or a
                // single word may turn up there by chance.
                let fits = phrase.contains(' ') && !phrase.ends_with(' ');
                if fits && !safe.iter().any(|s| s.contains(&low)) {
                    candidates.push((phrase.to_owned(), low));
                }
            }
        }
    }

    let mut out = vec![];
    while !left.is_empty() {
        let gain = |low: &str| left.iter().filter(|t| t.contains(low)).count();
        let best = candidates
            .iter()
            .map(|(p, low)| (gain(low) * 1000 / (p.chars().count() + 1), p, low))
            .filter(|(g, ..)| *g > 0)
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(a.1)));
        let Some((_, phrase, low)) = best else {
            // Two modifiers differ only in numbers: nothing to hold on to.
            break;
        };
        out.push(phrase.clone());
        let low = low.clone();
        left.retain(|t| !t.contains(&low));
    }
    out
}

/// What to paste into the stash search to light up dangerous waystones, or
/// the ones without a single marked modifier.
pub fn search(list: &[Danger], dangerous: bool, lang: Lang) -> Option<String> {
    let found = phrases(list, lang).join("|");
    if found.is_empty() {
        None
    } else if dangerous {
        Some(format!("\"{found}\""))
    } else {
        // An unidentified waystone may hide anything.
        Some(match lang {
            Lang::Ru => format!("\"Путевой камень\" \"!{found}|Неопознано\""),
            Lang::En => format!("\"Waystone\" \"!{found}|Unidentified\""),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXTS: &str = include_str!("../tests/fixtures/waystones_ru.txt");

    fn stones() -> Vec<&'static str> {
        TEXTS.split("\n\n").collect()
    }

    /// The game's rules: terms in quotes are joined by "and", `|` is "or",
    /// `!` in front turns the whole term around.
    fn lights(search: &str, stone: &str) -> bool {
        let stone = stone.to_lowercase();
        let terms = search.split('"').filter(|t| !t.trim().is_empty());
        terms.into_iter().all(|t| {
            let (not, t) = t.strip_prefix('!').map_or((false, t), |t| (true, t));
            t.split('|').any(|p| stone.contains(&p.to_lowercase())) != not
        })
    }

    fn has(stone: &str, list: &[Danger]) -> bool {
        let lines: Vec<String> = stone.lines().map(masked).collect();
        list.iter().any(|d| lines.contains(&d.text))
    }

    #[test]
    fn the_list_covers_real_waystones() {
        let known: Vec<String> = known(Lang::Ru).map(|k| k.text).collect();
        assert_eq!(known.len(), 34);
        let mut seen = 0;
        for s in stones() {
            let mods = s.lines().skip_while(|l| !l.starts_with('{'));
            for l in mods.take_while(|l| !l.starts_with("---")) {
                if !l.starts_with('{') {
                    assert!(known.contains(&masked(l)), "{l}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 100, "{seen}");
    }

    #[test]
    fn search_lights_exactly_the_marked_waystones() {
        let all: Vec<Danger> = known(Lang::Ru).collect();
        // A simple generator: the same 100 lists on every run.
        let mut x = 7u32;
        for round in 0..100 {
            let list: Vec<Danger> = all
                .iter()
                .filter(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (x >> 16) % 34 <= round % 12
                })
                .cloned()
                .collect();
            let (Some(bad), Some(good)) = (
                search(&list, true, Lang::Ru),
                search(&list, false, Lang::Ru),
            ) else {
                assert!(list.is_empty(), "{list:?}");
                continue;
            };
            for s in stones() {
                assert_eq!(lights(&bad, s), has(s, &list), "{bad}\n{s}");
                let clean = !has(s, &list) && !s.contains("Неопознано");
                assert_eq!(lights(&good, s), clean, "{good}\n{s}");
            }
        }
    }

    #[test]
    fn each_modifier_alone_is_told_from_the_rest() {
        for (lang, around) in [(Lang::Ru, AROUND), (Lang::En, AROUND_EN)] {
            for d in known(lang) {
                let s = search(std::slice::from_ref(&d), true, lang).expect(&d.text);
                assert!(lights(&s, &d.text));
                for other in known(lang).filter(|o| o.id != d.id) {
                    assert!(!lights(&s, &other.text), "{s}: {}", other.text);
                }
                assert!(!lights(&s, around), "{s}");
            }
        }
    }

    #[test]
    fn a_long_list_still_fits() {
        for lang in [Lang::Ru, Lang::En] {
            let all: Vec<Danger> = known(lang).collect();
            for n in [5, 10, 15] {
                for part in all.windows(n) {
                    let s = search(part, false, lang).unwrap();
                    assert!(s.chars().count() <= MAX_SEARCH, "{n}: {s}");
                }
            }
        }
        assert_eq!(search(&[], true, Lang::Ru), None);
    }

    #[test]
    fn numbers_and_ranges_do_not_matter() {
        assert_eq!(
            masked("Монстры наносят 19(15-19)% от их урона"),
            "Монстры наносят #% от их урона"
        );
        assert_eq!(
            masked("Players have 1.5% reduced Recovery Rate."),
            "Players have #% reduced Recovery Rate."
        );
        let mut list = vec![];
        let d = known(Lang::Ru).next().unwrap();
        toggle(&mut list, d.clone());
        assert!(is_marked(&list, &d));
        toggle(&mut list, d);
        assert!(list.is_empty());
    }

    #[test]
    fn marks_survive_a_change_of_language() {
        let own = Danger {
            id: "explicit.stat_1".into(),
            text: "своё".into(),
        };
        let mut list: Vec<Danger> = known(Lang::Ru).take(3).chain([own.clone()]).collect();
        translate(&mut list, Lang::En);
        assert_eq!(list[0].text, "#% increased Monster Damage");
        assert_eq!(list[3], own);
        assert!(known(Lang::Ru).take(3).all(|d| is_marked(&list, &d)));
    }
}
