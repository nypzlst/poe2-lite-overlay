//! Turning item lines and trade-site stat texts into comparable keys.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub value: f64,
    /// Range the modifier could have rolled, when the game printed it.
    pub range: Option<(f64, f64)>,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    /// Lower-case text with every number replaced by `#`.
    pub key: String,
    pub rolls: Vec<Roll>,
}

/// Notes the trade site appends to tell similar stats apart.
pub const NOTES: [(&str, &str); 8] = [
    ("На предмете", "Local"),
    ("Общее", "Global"),
    ("Бижутерия", "Jewellery"),
    ("Доспехи", "Armour"),
    ("Оружие", "Weapons"),
    ("Самоцвет", "Jewel"),
    ("Оберег", "Charm"),
    ("Флакон", "Flask"),
];

/// Splits a trailing "(note)" off a trade-site stat text. Notes come out in
/// English whatever the language.
pub fn split_note(text: &str) -> (&str, Option<&'static str>) {
    let t = text.trim_end();
    for (ru, en) in NOTES {
        let bare = t.strip_suffix(')');
        let bare = bare.and_then(|t| t.strip_suffix(ru).or_else(|| t.strip_suffix(en)));
        if let Some(head) = bare.and_then(|t| t.strip_suffix('(')) {
            return (head.trim_end(), Some(en));
        }
    }
    (t, None)
}

fn number(c: &[char], mut i: usize) -> Option<(f64, usize)> {
    let mut s = String::new();
    if matches!(c.get(i), Some('+' | '-' | '−')) {
        if c[i] != '+' {
            s.push('-');
        }
        i += 1;
    }
    let start = i;
    let mut digits = 0usize;
    let mut grouped = false;
    while let Some(&ch) = c.get(i) {
        if ch.is_ascii_digit() {
            s.push(ch);
            digits += 1;
        } else if ch == ','
            && !s.contains('.')
            && digits > 0
            && (grouped && digits == 3 || (!grouped && digits <= 3 && c[start] != '0'))
            && c.get(i + 1..i + 4)
                .is_some_and(|g| g.iter().all(char::is_ascii_digit))
            && !c.get(i + 4).is_some_and(char::is_ascii_digit)
        {
            // English thousands separator such as `1,250` or `1,250,000`.
            grouped = true;
            digits = 0;
        } else if (ch == '.' || ch == ',')
            && i > start
            && c.get(i + 1).is_some_and(char::is_ascii_digit)
            && !s.contains('.')
        {
            s.push('.');
            digits = 0;
        } else {
            break;
        }
        i += 1;
    }
    if i == start {
        return None;
    }
    s.parse().ok().map(|v| (v, i))
}

/// `(249-298)` right after a value; also accepts a single number.
fn range(c: &[char], i: usize) -> Option<((f64, f64), usize)> {
    if c.get(i) != Some(&'(') {
        return None;
    }
    let (a, i) = number(c, i + 1)?;
    let (b, i) = match c.get(i) {
        Some('-' | '–') => number(c, i + 1)?,
        _ => (a, i),
    };
    (c.get(i) == Some(&')')).then_some(((a.min(b), a.max(b)), i + 1))
}

pub const ONE_MORE: (&str, &str) = ("an additional ", "1 additional ");

pub fn parse_line(text: &str) -> Line {
    // The English game counts "an additional arrow, 2 additional arrows".
    let c: Vec<char> = text.replace(ONE_MORE.0, ONE_MORE.1).chars().collect();
    let mut key = String::with_capacity(text.len());
    let mut rolls = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let prev_word = i > 0 && c[i - 1].is_alphanumeric();
        let ch = c[i];
        let signed = matches!(ch, '+' | '-' | '−');
        if !prev_word && (ch.is_ascii_digit() || signed) {
            if signed && c.get(i + 1) == Some(&'#') {
                i += 1;
                continue;
            }
            if let Some((value, next)) = number(&c, i) {
                let (rng, next) = match range(&c, next) {
                    Some((r, n)) => (Some(r), n),
                    None => (None, next),
                };
                rolls.push(Roll { value, range: rng });
                key.push('#');
                i = next;
                continue;
            }
        }
        // "[Tag|shown text]" markup used by the trade API.
        if ch == '['
            && let Some(end) = c[i..].iter().position(|&x| x == ']')
        {
            let inner = &c[i + 1..i + end];
            let shown = inner.iter().position(|&x| x == '|').map_or(0, |p| p + 1);
            key.extend(inner[shown..].iter());
            i += end + 1;
            continue;
        }
        // Optional endings such as "секунд(-ы)" or "цели(-ей)".
        if ch == '('
            && c.get(i + 1) == Some(&'-')
            && c.get(i + 2).is_some_and(|x| x.is_alphabetic())
            && let Some(end) = c[i..].iter().position(|&x| x == ')')
        {
            i += end + 1;
            continue;
        }
        key.push(ch);
        i += 1;
    }
    Line {
        key: tidy(&key),
        rolls,
    }
}

fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (n, w) in s.split_whitespace().enumerate() {
        if n > 0 {
            out.push(' ');
        }
        out.extend(
            w.chars()
                .flat_map(char::to_lowercase)
                .map(|c| if c == 'ё' { 'е' } else { c }),
        );
    }
    out
}

/// `+290(249-298) к мане` -> `+290 к мане`, for display.
pub fn without_ranges(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        if i > 0
            && c[i - 1].is_ascii_digit()
            && let Some((_, next)) = range(&c, i)
        {
            i = next;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Case-insensitive form of a name, for dictionary lookups.
pub fn name_key(s: &str) -> String {
    tidy(s)
}

/// Key with word endings cut off, so "ячейки" and "ячейку", "slot" and
/// "slots" agree.
pub fn stem(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for w in key.split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(w.trim_end_matches('s').chars().take(5));
    }
    out
}

/// Edit distance; only used to rank a handful of candidates.
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diag + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// First number in a property value such as `236 (augmented)` or `1 250`.
pub fn first_number(s: &str) -> Option<f64> {
    let c: Vec<char> = s
        .chars()
        .filter(|c| !matches!(c, '\u{a0}' | '\u{202f}'))
        .collect();
    let i = c.iter().position(char::is_ascii_digit)?;
    let i = if i > 0 && c[i - 1] == '-' { i - 1 } else { i };
    number(&c, i).map(|(v, _)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_ranges() {
        let l = parse_line("+290(249-298) к максимуму маны");
        assert_eq!(l.key, "# к максимуму маны");
        assert_eq!(
            l.rolls,
            [Roll {
                value: 290.0,
                range: Some((249.0, 298.0))
            }]
        );

        let l = parse_line("Регенерация 16.5(13.1-18) здоровья в секунду");
        assert_eq!(
            l.rolls[0],
            Roll {
                value: 16.5,
                range: Some((13.1, 18.0))
            }
        );

        let l = parse_line("-20(-25--15)% к сопротивлению огню");
        assert_eq!(
            l.rolls[0],
            Roll {
                value: -20.0,
                range: Some((-25.0, -15.0))
            }
        );

        let l = parse_line("Добавляет от 5(3-6) до 12(10-14) физического урона");
        assert_eq!(l.key, "добавляет от # до # физического урона");
        assert_eq!(l.rolls.len(), 2);
    }

    #[test]
    fn site_text_matches_game_text() {
        assert_eq!(parse_line("Всего +#% к чему-то").key, "всего #% к чему-то");
        assert_eq!(
            parse_line("[Physical|Физический] урон").key,
            "физический урон"
        );
        assert_eq!(
            parse_line("поражают +1 цели(-ей) по цепи").key,
            parse_line("поражают # цели по цепи").key
        );
        assert_eq!(
            split_note("# к броне (На предмете)"),
            ("# к броне", Some("Local"))
        );
        assert_eq!(split_note("# к броне"), ("# к броне", None));
    }

    #[test]
    fn ranges_are_hidden_for_display() {
        assert_eq!(
            without_ranges("+290(249-298) к максимуму"),
            "+290 к максимуму"
        );
        assert_eq!(without_ranges("16.5(13.1-18) цели(-ей)"), "16.5 цели(-ей)");
    }

    #[test]
    fn property_numbers() {
        assert_eq!(first_number("236 (augmented)"), Some(236.0));
        assert_eq!(first_number("+20% (augmented)"), Some(20.0));
        assert_eq!(first_number("1\u{a0}250/5000"), Some(1250.0));
        assert_eq!(first_number("1,250/5,000"), Some(1250.0));
        assert_eq!(first_number("1,250,000"), Some(1_250_000.0));
        assert_eq!(first_number("1,250.5"), Some(1250.5));
        // Russian decimal commas remain decimals.
        assert_eq!(first_number("3,50"), Some(3.5));
        assert_eq!(first_number("0,125"), Some(0.125));
    }
}
