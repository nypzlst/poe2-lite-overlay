//! Waystones: which modifiers the player calls dangerous, and a search string
//! for the stash made from the same list.

use serde::{Deserialize, Serialize};

use crate::item::Mod;
use crate::text;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Danger {
    /// Trade-site stat, or the text itself when the site has no such stat.
    pub id: String,
    /// Wording from the game with `#` in place of numbers.
    pub text: String,
}

type Group = (&'static str, &'static [(&'static str, &'static str)]);

/// Everything that turned up on a hundred waystones of levels 9 to 16, worded
/// the way the item itself does it: the site's dictionary differs in places.
pub const GROUPS: [Group; 3] = [
    (
        "Бьют больнее",
        &[
            ("1890519597", "#% увеличение урона монстров"),
            (
                "3909654181",
                "Скорость атаки, сотворения чар и передвижения монстров повышена на #%",
            ),
            (
                "2753083623",
                "Монстры имеют #% повышение шанса критического удара",
            ),
            ("57326096", "+#% к бонусу критического урона монстров"),
            (
                "1898978455",
                "Урон монстров пробивает #% сопротивлений стихиям",
            ),
            (
                "92381065",
                "Монстры наносят #% от их урона в виде дополнительного урона от огня",
            ),
            (
                "211727",
                "Монстры наносят #% от их урона в виде дополнительного урона от холода",
            ),
            (
                "512071314",
                "Монстры наносят #% от их урона в виде дополнительного урона от молнии",
            ),
            (
                "2200661314",
                "Монстры наносят #% от их урона в виде дополнительного урона хаосом",
            ),
            (
                "1879340377",
                "Монстры разрушают броню в размере #% от нанесенного физического урона",
            ),
            ("1588049749", "Меткость монстров повышена на #%"),
            (
                "2506820610",
                "Монстры с #% шансом могут наложить кровотечение при нанесении удара",
            ),
            (
                "95221307",
                "Монстры с #% шансом могут наложить отравление при нанесении удара",
            ),
            (
                "3877264671",
                "#% усиление наложения стихийных состояний у монстров",
            ),
            (
                "115425161",
                "Монстры имеют #% увеличение накопления шкалы оглушения",
            ),
        ],
    ),
    (
        "Мешают тебе",
        &[
            ("3376488707", "-#% максимум сопротивлений игроков"),
            (
                "4181072906",
                "Скорость восстановления здоровья и энергетического щита игроков на #% меньше",
            ),
            (
                "2549889921",
                "Игроки получают уменьшение зарядов флакона на #%",
            ),
            (
                "941368244",
                "Игроки имеют на #% меньше скорости перезарядки умений",
            ),
            ("554690751", "Область проклята Уязвимостью к стихиям"),
            ("2029171424", "Область проклята Слабостью"),
            ("1629357380", "Область проклята Путами времени"),
            ("133340941", "В области есть участки подожженной земли"),
            ("349586058", "Область имеет участки замерзшей земли"),
            ("3477720557", "Область содержит участки заряженной земли"),
        ],
    ),
    (
        "Дольше живут",
        &[
            ("95249895", "На #% больше здоровья монстров"),
            (
                "2887760183",
                "Монстры получают #% от максимума здоровья в виде дополнительного энергетического щита",
            ),
            ("1054098949", "+#% к сопротивлению монстров стихиям"),
            ("2539290279", "Монстры бронированы"),
            ("2570249991", "Монстры уклончивы"),
            (
                "337935900",
                "Монстры получают #% уменьшение дополнительного урона от критических ударов",
            ),
            ("3796523155", "На #% меньше эффекта проклятий на монстрах"),
            ("1994551050", "Монстры имеют #% увеличение порога состояний"),
            ("4101943684", "Монстры имеют #% увеличение порога оглушения"),
        ],
    ),
];

/// The rest of what a waystone says; a search must not trip over it. The last
/// two lines are suffix names, magic waystones have them in the title.
const AROUND: &str = "\
Путевой камень Путевые камни Уровень монстров Уровень предмета
Доступно возрождений Редкость предметов Редкость монстров Размер групп монстров
Эффективность монстров Шанс выпадения путевого камня Осквернено Неопознано
Можно использовать в Машине картоходца, чтобы войти на карту. Путевые камни одноразовые.
огня выносливости препятствия удушения преодоления призмы барьера восприимчивости непоколебимых
уклонения ослабления утомления порчеустойчивости засухи разъедания наледи шока замедления";

/// The game's search box does not take more.
pub const MAX_SEARCH: usize = 250;

pub fn known() -> impl Iterator<Item = Danger> {
    GROUPS.iter().flat_map(|g| g.1).map(|(id, text)| Danger {
        id: format!("explicit.stat_{id}"),
        text: (*text).into(),
    })
}

pub(crate) fn masked(t: &str) -> String {
    let mut out = String::new();
    for c in text::without_ranges(t).chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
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
fn phrases(list: &[Danger]) -> Vec<String> {
    const SHORTEST: usize = 8;
    const LONGEST: usize = 40;
    let mut safe: Vec<String> = known()
        .filter(|k| !is_marked(list, k))
        .map(|k| k.text.to_lowercase())
        .collect();
    safe.extend(AROUND.lines().map(str::to_lowercase));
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
pub fn search(list: &[Danger], dangerous: bool) -> Option<String> {
    let found = phrases(list).join("|");
    if found.is_empty() {
        None
    } else if dangerous {
        Some(format!("\"{found}\""))
    } else {
        // An unidentified waystone may hide anything.
        Some(format!("\"Путевой камень\" \"!{found}|Неопознано\""))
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
        let known: Vec<String> = known().map(|k| k.text).collect();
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
        let all: Vec<Danger> = known().collect();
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
            let (Some(bad), Some(good)) = (search(&list, true), search(&list, false)) else {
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
        for d in known() {
            let s = search(std::slice::from_ref(&d), true).expect(&d.text);
            assert!(lights(&s, &d.text));
            for other in known().filter(|o| o.id != d.id) {
                assert!(!lights(&s, &other.text), "{s}: {}", other.text);
            }
            assert!(!lights(&s, AROUND), "{s}");
        }
    }

    #[test]
    fn a_long_list_still_fits() {
        let all: Vec<Danger> = known().collect();
        for n in [5, 10, 15] {
            for part in all.windows(n) {
                let s = search(part, false).unwrap();
                assert!(s.chars().count() <= MAX_SEARCH, "{n}: {s}");
            }
        }
        assert_eq!(search(&[], true), None);
    }

    #[test]
    fn numbers_and_ranges_do_not_matter() {
        assert_eq!(
            masked("Монстры наносят 19(15-19)% от их урона"),
            "Монстры наносят #% от их урона"
        );
        let mut list = vec![];
        let d = known().next().unwrap();
        toggle(&mut list, d.clone());
        assert!(is_marked(&list, &d));
        toggle(&mut list, d);
        assert!(list.is_empty());
    }
}
