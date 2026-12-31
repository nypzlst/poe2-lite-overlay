//! Trades between players: who wants what, for how much and where it lies.
//!
//! The trade site writes such a request as a private message, and the game
//! puts it into its log. The log is followed only with the player's consent.
//! Of the chat only these requests are looked at; nothing is stored or sent.
//!
//! Everything in a request is written by a stranger. It is shown as plain
//! text, and only a proper character name ever gets into a chat command.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::trade::seconds;

/// Nobody waits longer than this for an answer.
const PATIENCE: u64 = 15 * 60;
/// How long a finished trade stays on the screen.
const DONE: u64 = 30;
/// More than fits on a screen; somebody may well be flooding the chat.
const MAX: usize = 20;
/// The game writes far less than this between two looks.
const PORTION: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Invite,
    Trade,
    Thank,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// Somebody buys from the player, not the other way round.
    pub incoming: bool,
    pub who: String,
    pub item: String,
    /// Amount and the trade id of the currency.
    pub price: Option<(f64, String)>,
    /// Name of the stash tab, column and row.
    pub place: Option<(String, u32, u32)>,
    /// What was added to the usual text by hand.
    pub extra: String,
    russian: bool,
}

#[derive(Debug, PartialEq)]
pub struct Deal {
    pub id: u64,
    pub ask: Request,
    /// The first message: the waiting is counted from here.
    pub since: u64,
    last: u64,
    /// How many times the same was asked.
    pub times: u32,
    /// The other player is in the same area.
    pub here: bool,
    /// The last button pressed for it.
    pub step: Option<Step>,
    pub done: Option<u64>,
    /// Some trade has taken place, but nothing says it was this one.
    pub maybe: bool,
}

impl Deal {
    /// Buying is up to the seller: they invite and they trade.
    pub fn steps(&self) -> &'static [Step] {
        if self.ask.incoming {
            &[Step::Invite, Step::Trade, Step::Thank]
        } else {
            &[Step::Thank]
        }
    }

    /// The one chat line this button stands for.
    pub fn command(&self, step: Step) -> Option<String> {
        let who = &self.ask.who;
        if !is_name(who) {
            return None;
        }
        Some(match step {
            Step::Invite => format!("/invite {who}"),
            Step::Trade => format!("/tradewith {who}"),
            Step::Thank if self.ask.russian => format!("@{who} Спасибо!"),
            Step::Thank => format!("@{who} Thanks!"),
        })
    }
}

/// Letters of any language, digits and underscores: nothing that could turn
/// into another command.
fn is_name(s: &str) -> bool {
    let n = s.chars().count();
    (1..=40).contains(&n) && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Text of a stranger, made fit for a small window.
fn tidy(s: &str, max: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Wording of the trade site in one language.
struct Words {
    russian: bool,
    starts: &'static [&'static str],
    prices: &'static [&'static str],
    league: &'static str,
    tab: &'static str,
    column: &'static str,
    row: &'static str,
}

const WORDS: [Words; 2] = [
    Words {
        russian: true,
        starts: &[
            "Здравствуйте, хочу купить у вас ",
            "Здравствуйте, хочу купить ваши ",
        ],
        prices: &[" за мои ", " за "],
        league: " в лиге ",
        tab: " (секция \"",
        column: "\"; позиция: ",
        row: " столбец, ",
    },
    Words {
        russian: false,
        starts: &["Hi, I would like to buy your ", "Hi, I'd like to buy your "],
        prices: &[" listed for ", " for my "],
        league: " in ",
        tab: " (stash tab \"",
        column: "\"; position: left ",
        row: ", top ",
    },
];

/// What stands around the item in languages seen in real messages.
const FRAMES: [(&str, &str); 3] = [
    ("Olá, eu gostaria de comprar seu ", " listado por "),
    ("Bonjour, je souhaiterais t'acheter ", " pour "),
    ("你好，我想購買 ", " 標價 "),
];

/// Number at the beginning and what comes after it.
fn count(s: &str) -> Option<(u32, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    Some((s[..end].parse().ok()?, &s[end..]))
}

fn price(s: &str) -> Option<(f64, String)> {
    let (n, id) = s.trim().split_once(' ')?;
    let n: f64 = n.replace(',', ".").parse().ok()?;
    let id = id.trim();
    let sane = n > 0.0
        && n < 1e7
        && (1..=60).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    sane.then(|| (n, id.to_owned()))
}

impl Request {
    /// `@От Имя: Здравствуйте, хочу купить у вас …`, the log's own prefix cut
    /// off already.
    fn parse(line: &str) -> Option<Self> {
        let (incoming, rest) = [
            ("@От ", true),
            ("@From ", true),
            ("@Кому ", false),
            ("@To ", false),
        ]
        .iter()
        .find_map(|(p, i)| Some((*i, line.strip_prefix(p)?)))?;
        let (who, text) = rest.split_once(": ")?;
        // `<TAG> Name` for members of a guild.
        let who = who.rsplit(' ').next()?;
        let Some((w, text)) = WORDS.iter().find_map(|w| {
            w.starts
                .iter()
                .find_map(|s| Some((w, text.strip_prefix(s)?)))
        }) else {
            // The site writes to a seller in the seller's own language.
            return if incoming {
                None
            } else {
                Self::foreign(who, text)
            };
        };

        let (head, place, mut extra) = match text.rfind(w.tab).and_then(|i| {
            let (tab, at) = text[i + w.tab.len()..].rsplit_once(w.column)?;
            let (column, at) = count(at)?;
            let (row, at) = count(at.strip_prefix(w.row)?)?;
            let extra = at.split_once(')').map_or("", |(_, e)| e);
            Some((&text[..i], (tidy(tab, 40), column, row), extra))
        }) {
            Some((head, place, extra)) => (head, Some(place), extra),
            None => (text, None, ""),
        };
        let (what, league) = head.rsplit_once(w.league).unwrap_or((head, ""));
        if place.is_none() {
            // Something like `in Standard. Can you do 5?`
            extra = league.split_once(['.', ',']).map_or("", |(_, e)| e);
        }
        let priced = w.prices.iter().find_map(|sep| {
            let (item, p) = what.rsplit_once(sep)?;
            Some((item, price(p)?))
        });
        let (item, price) = match priced {
            Some((item, p)) => (item, Some(p)),
            None => (what, None),
        };
        let item = tidy(item, 90);
        (!item.is_empty() && !who.is_empty()).then(|| Self {
            incoming,
            who: tidy(who, 40),
            item,
            price,
            place,
            extra: tidy(extra, 90),
            russian: w.russian,
        })
    }

    /// Any other language: the price and the place in brackets look the same
    /// everywhere, the rest is shown the way it is.
    fn foreign(who: &str, text: &str) -> Option<Self> {
        const COINS: [&str; 6] = ["exalted", "divine", "chaos", "regal", "vaal", "mirror"];
        let trimmed = text.trim_end();
        let close = trimmed.rfind(')')?;
        let (before_close, trailing) = trimmed.split_at(close);
        let extra = tidy(trailing.trim_start_matches(')'), 90);
        let (head, at) = before_close.rsplit_once(" (")?;
        let (_, at) = at.rsplit_once(['"', '”', '»'])?;
        let numbers = at.split(|c: char| !c.is_ascii_digit());
        if numbers.filter(|n| !n.is_empty()).count() != 2 {
            return None;
        }
        let words: Vec<&str> = head.split_whitespace().collect();
        let price = words.windows(2).find_map(|w| {
            let coin = COINS.iter().find(|c| w[1].starts_with(*c))?;
            let digits = w[0].trim_start_matches(|c: char| !c.is_ascii_digit());
            price(&format!("{digits} {coin}"))
        })?;
        let known = FRAMES.iter().find_map(|(start, price)| {
            let (item, _) = head.strip_prefix(start)?.rsplit_once(price)?;
            Some(item)
        });
        Some(Self {
            incoming: false,
            who: tidy(who, 40),
            item: tidy(known.unwrap_or(head), 160),
            price: Some(price),
            place: None,
            extra,
            russian: false,
        })
    }
}

/// Requests that are still waiting, oldest first: a new one must not push
/// the buttons away from under the mouse.
#[derive(Default)]
pub struct Deals {
    pub list: Vec<Deal>,
    next: u64,
    tail: Tail,
    pub error: Option<String>,
}

impl Deals {
    /// Looks for new lines in the log. True if there is something to redraw.
    /// The first look goes a little back: the player may already be waiting.
    pub fn refresh(&mut self, game_dir: &str, now: u64) -> bool {
        let path = Path::new(game_dir).join("logs").join("Client.txt");
        let mut changed = false;
        match self.tail.read(&path) {
            Ok(text) => {
                self.error = None;
                for l in text.lines() {
                    // The log has the player's own time, just like `now`.
                    let Some(at) = l.get(..19).and_then(seconds) else {
                        continue;
                    };
                    let at = at.min(now);
                    if now - at < PATIENCE {
                        changed |= self.line(l, at);
                    }
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.tidy_up(now) || changed
    }

    /// Stops following the log and forgets everything.
    pub fn stop(&mut self) {
        *self = Self {
            next: self.next,
            ..Self::default()
        };
    }

    fn tidy_up(&mut self, now: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|d| match d.done {
            Some(t) => now.saturating_sub(t) < DONE,
            None => d.here || now.saturating_sub(d.last) < PATIENCE,
        });
        self.list.len() != before
    }

    fn line(&mut self, line: &str, now: u64) -> bool {
        // `2026/12/25 09:21:59 123 abc [INFO Client 1] text`
        let Some((_, text)) = line.trim_end().split_once("] ") else {
            return false;
        };
        if text.starts_with('@') {
            return Request::parse(text).is_some_and(|r| self.asked(r, now));
        }
        if text.starts_with("Generating level ") {
            // Nobody comes along through a loading screen.
            let any = self.list.iter().any(|d| d.here);
            self.list.iter_mut().for_each(|d| d.here = false);
            return any;
        }
        // Only the game itself writes without a name in front.
        let Some(text) = text.strip_prefix(": ") else {
            return false;
        };
        if ["Сделка совершена", "Trade accepted"]
            .iter()
            .any(|t| text.starts_with(t))
        {
            return self.traded(now);
        }
        let Some((who, what)) = text.split_once(' ') else {
            return false;
        };
        let starts = |list: [&str; 2]| list.iter().any(|p| what.starts_with(p));
        let here = if starts(["присоединил", "has joined"]) {
            true
        } else if starts(["покинул", "has left"]) {
            false
        } else {
            return false;
        };
        let mut any = false;
        for d in self.list.iter_mut().filter(|d| d.ask.who == who) {
            any |= d.here != here;
            d.here = here;
        }
        any
    }

    fn asked(&mut self, ask: Request, now: u64) -> bool {
        let same = |d: &&mut Deal| {
            d.done.is_none()
                && d.ask.who == ask.who
                && d.ask.incoming == ask.incoming
                && d.ask.item == ask.item
                && d.ask.place == ask.place
        };
        if let Some(d) = self.list.iter_mut().find(same) {
            d.ask = ask;
            d.last = now;
            d.maybe = false;
            d.times += 1;
            return true;
        }
        if self.list.len() >= MAX {
            return false;
        }
        self.next += 1;
        self.list.push(Deal {
            id: self.next,
            ask,
            since: now,
            last: now,
            times: 1,
            here: false,
            step: None,
            done: None,
            maybe: false,
        });
        true
    }

    /// The game does not say with whom, and buying from a merchant looks the
    /// same. Whoever came or was sent a trade request is the one. Without a
    /// sign of that the player is asked, and if two fit equally well, nothing
    /// is said at all.
    fn traded(&mut self, now: u64) -> bool {
        let fit = |d: &Deal| match d.step {
            Some(Step::Trade) => 4 + u32::from(d.here),
            _ if d.here => 3,
            Some(Step::Invite) => 2,
            _ => 1,
        };
        let open = || self.list.iter().filter(|d| d.done.is_none());
        let Some(best) = open().map(fit).max() else {
            return false;
        };
        let mut found = open().filter(|d| fit(d) == best).map(|d| d.id);
        let (Some(id), None) = (found.next(), found.next()) else {
            return false;
        };
        if let Some(d) = self.list.iter_mut().find(|d| d.id == id) {
            if best > 1 {
                d.done = Some(now);
            } else {
                d.maybe = true;
            }
        }
        true
    }

    /// The button was pressed: what goes to the chat. Thanks are the end of it.
    pub fn press(&mut self, id: u64, step: Step, now: u64) -> Option<String> {
        let d = self.list.iter_mut().find(|d| d.id == id)?;
        let line = d.command(step)?;
        d.step = Some(step);
        if step == Step::Thank {
            d.done = d.done.or(Some(now));
        }
        Some(line)
    }

    pub fn close(&mut self, id: u64) {
        self.list.retain(|d| d.id != id);
    }
}

/// End of a file that keeps growing.
#[derive(Default)]
struct Tail {
    path: PathBuf,
    at: Option<u64>,
}

impl Tail {
    /// Whole lines written since the last time, or the last ones there are.
    fn read(&mut self, path: &Path) -> io::Result<String> {
        if path != self.path {
            self.path = path.to_owned();
            self.at = None;
        }
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        let at = match self.at {
            // A new log was started.
            Some(at) if at > len => 0,
            Some(at) => at.max(len.saturating_sub(PORTION)),
            None => len.saturating_sub(PORTION),
        };
        self.at = Some(at);
        if at == len {
            return Ok(String::new());
        }
        f.seek(SeekFrom::Start(at))?;
        let mut buf = vec![];
        f.take(PORTION).read_to_end(&mut buf)?;
        // The game may be in the middle of writing the last line.
        let whole = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.at = Some(at + whole as u64);
        Ok(String::from_utf8_lossy(&buf[..whole]).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn log(text: &str) -> String {
        format!("2026/12/25 17:20:01 123456 cff0716d [INFO Client 9000] {text}")
    }

    fn feed(d: &mut Deals, now: u64, lines: &[&str]) -> bool {
        let mut any = false;
        for l in lines {
            any |= d.line(&log(l), now);
        }
        any
    }

    const BUYER: &str = "@От Kupets_One: Здравствуйте, хочу купить у вас Чёрное сердце, Железное \
                         кольцо за 40 exalted в лиге Conquerors of Wraeclast (секция \"премка\"; \
                         позиция: 5 столбец, 12 ряд)";
    const SELLER: &str = "@Кому SellerTwo: Hi, I would like to buy your Doom Loop, Amethyst Ring \
                          listed for 1.5 divine in Rise of the Abyssal (stash tab \"~b/o 5 \"rings\"\"; \
                          position: left 3, top 7)";

    #[test]
    fn reads_requests_in_both_languages() {
        let r = Request::parse(BUYER).unwrap();
        assert!(r.incoming && r.russian);
        assert_eq!(
            (r.who.as_str(), r.item.as_str()),
            ("Kupets_One", "Чёрное сердце, Железное кольцо")
        );
        assert_eq!(r.price, Some((40.0, "exalted".into())));
        assert_eq!(r.place, Some(("премка".into(), 5, 12)));

        let r = Request::parse(SELLER).unwrap();
        assert!(!r.incoming && !r.russian);
        assert_eq!(r.item, "Doom Loop, Amethyst Ring");
        assert_eq!(r.price, Some((1.5, "divine".into())));
        assert_eq!(r.place, Some(("~b/o 5 \"rings\"".into(), 3, 7)));
    }

    #[test]
    fn copes_with_less_usual_requests() {
        // No price, a guild, words that look like the frame of the message.
        let r = Request::parse(
            "@From <TAG> Åsa: Hi, I would like to buy your Heart in Ice in Standard \
             (stash tab \"a\"; position: left 1, top 2) can you do 5?",
        )
        .unwrap();
        assert_eq!(
            (r.who.as_str(), r.item.as_str(), r.price),
            ("Åsa", "Heart in Ice", None)
        );
        assert_eq!(r.extra, "can you do 5?");
        let r = Request::parse(
            "@От Имя: Здравствуйте, хочу купить у вас Плата за грехи в лиге Standard",
        )
        .unwrap();
        assert_eq!((r.item.as_str(), r.price), ("Плата за грехи", None));
        assert_eq!(r.place, None);
        // Talk is nobody's business.
        for l in [
            "@От Друг: привет, хочу купить у вас слона",
            "#Кто-то: Здравствуйте, хочу купить у вас меч за 1 exalted в лиге Standard",
            "@От Друг: ",
            "@От",
        ] {
            assert_eq!(Request::parse(l), None, "{l}");
        }
    }

    #[test]
    fn a_seller_may_speak_another_language() {
        for (text, price) in [
            (
                "@Kaufmann: Hi, ich möchte 'Doom Loop' zum angebotenen Preis von 5 exalted in der \
                 Standard-Liga kaufen (Truhenfach \"a (b)\"; Position: 3 von links, 12 von oben)",
                (5.0, "exalted"),
            ),
            (
                "@상인: 안녕하세요, Standard에 1.5 divine(으)로 올려놓은 반지(을)를 구매하고 싶습니다 \
                 (보관함 탭 \"a\", 위치: 왼쪽 3, 상단 12)",
                (1.5, "divine"),
            ),
        ] {
            let r = Request::parse(&text.replacen('@', "@Кому ", 1)).unwrap();
            assert_eq!(r.price, Some((price.0, price.1.into())), "{text}");
            assert!(!r.incoming && !r.item.contains("12"));
            // Only the player's own messages are taken on trust like this.
            assert_eq!(Request::parse(&text.replacen('@', "@От ", 1)), None);
        }
        for (text, item) in [
            (
                "Bonjour, je souhaiterais t'acheter Pierre (Palier 8) pour 3 exalted dans la ligue \
                 Standard (onglet de réserve \"a\" ; 21e en partant de la gauche, 1e en partant du \
                 haut)",
                "Pierre (Palier 8)",
            ),
            (
                "Olá, eu gostaria de comprar seu Экспедиция, Путевой камень (Ур. 13) (T13) listado \
                 por 3 exalted na Conquerors of Wraeclast (aba do baú: \"6\"; posição: esquerda 3, \
                 topo 10)",
                "Экспедиция, Путевой камень (Ур. 13) (T13)",
            ),
            (
                "你好，我想購買 Большая руна железа 標價 3 exalted 在 Standard (倉庫頁 \"a\"; 位置: \
                 左 3, 上 20)",
                "Большая руна железа",
            ),
        ] {
            let r = Request::parse(&format!("@Кому Vendeur: {text}")).unwrap();
            assert_eq!((r.item.as_str(), r.price.unwrap().0), (item, 3.0));
        }
        for talk in ["ok (5)", "дам 5 exalted (или \"6\" 7)", "5 chaos"] {
            assert_eq!(Request::parse(&format!("@Кому Друг: {talk}")), None);
        }
    }

    #[test]
    fn a_strangers_text_stays_a_text() {
        let long = "x".repeat(500);
        let r = Request::parse(&format!(
            "@From A: Hi, I would like to buy your {long}\u{7}\t{long} in Standard"
        ))
        .unwrap();
        assert!(r.item.chars().count() <= 90 && !r.item.contains(['\u{7}', '\t']));
        for bad in ["a b", "a\n/leave", "", "a:b", "/kick", &long] {
            assert!(!is_name(bad), "{bad}");
        }
        assert!(is_name("Имя_1") && is_name("시즈"));
        let mut d = Deals::default();
        feed(
            &mut d,
            0,
            &["@From /leave: Hi, I would like to buy your a in b"],
        );
        assert_eq!(d.press(1, Step::Invite, 0), None);
    }

    #[test]
    fn a_sale_from_the_request_to_the_thanks() {
        let mut d = Deals::default();
        assert!(feed(&mut d, 100, &[BUYER]));
        assert_eq!(
            d.press(1, Step::Invite, 110).as_deref(),
            Some("/invite Kupets_One")
        );
        assert!(feed(&mut d, 130, &[": Kupets_One присоединился."]));
        assert!(d.list[0].here);
        assert_eq!(
            d.press(1, Step::Trade, 135).as_deref(),
            Some("/tradewith Kupets_One")
        );
        // Changed their mind once, then took it.
        assert!(!feed(&mut d, 140, &[": Сделка отклонена."]));
        assert!(feed(&mut d, 150, &[": Сделка совершена."]));
        assert_eq!(d.list[0].done, Some(150));
        assert_eq!(
            d.press(1, Step::Thank, 160).as_deref(),
            Some("@Kupets_One Спасибо!")
        );
        assert!(!d.tidy_up(170) && d.tidy_up(180) && d.list.is_empty());
    }

    #[test]
    fn the_right_trade_is_ticked_off() {
        let other = BUYER.replace("Kupets_One", "Kupets_Two");
        let mut d = Deals::default();
        feed(&mut d, 0, &[BUYER, &other]);
        // Two strangers, nothing known about either.
        assert!(!feed(&mut d, 1, &[": Сделка совершена."]));
        feed(&mut d, 2, &[": Kupets_Two присоединился."]);
        assert!(feed(&mut d, 3, &[": Trade accepted."]));
        assert_eq!(
            d.list.iter().map(|d| d.done).collect::<Vec<_>>(),
            [None, Some(3)]
        );
        // Not even a whisper can pretend to be the game.
        assert!(!feed(&mut d, 4, &["@От Kupets_One: : Сделка совершена."]));
        assert_eq!(d.list[0].done, None);
    }

    #[test]
    fn a_purchase_from_a_merchant_does_not_end_the_waiting() {
        let mut d = Deals::default();
        feed(&mut d, 0, &[SELLER]);
        assert!(feed(&mut d, 5, &[": Сделка совершена."]));
        assert_eq!((d.list[0].done, d.list[0].maybe), (None, true));
        // Nothing but thanks can be said to a seller, and that ends it.
        assert_eq!(d.list[0].steps(), [Step::Thank]);
        let line = d.press(1, Step::Thank, 9);
        assert_eq!(line.as_deref(), Some("@SellerTwo Thanks!"));
        assert_eq!(d.list[0].done, Some(9));
        assert!(!d.tidy_up(38) && d.tidy_up(39) && d.list.is_empty());
    }

    #[test]
    fn requests_do_not_pile_up() {
        let mut d = Deals::default();
        feed(&mut d, 0, &[BUYER]);
        // The same again, now with a comment.
        assert!(feed(&mut d, 60, &[&format!("{BUYER} есть?")]));
        assert_eq!((d.list.len(), d.list[0].times, d.list[0].since), (1, 2, 0));
        assert_eq!(d.list[0].ask.extra, "есть?");
        for i in 0..50 {
            feed(&mut d, 60, &[&BUYER.replace("One", &i.to_string())]);
        }
        assert_eq!(d.list.len(), MAX);
        feed(&mut d, 70, &[": Kupets_One has joined the area."]);
        // The one who is standing here is not forgotten.
        assert!(d.tidy_up(60 + PATIENCE));
        assert_eq!(d.list.len(), 1);
        assert!(feed(
            &mut d,
            80,
            &["Generating level 65 area \"MapX\" with seed 1"]
        ));
        assert!(d.tidy_up(60 + PATIENCE) && d.list.is_empty());
    }

    #[test]
    fn follows_the_end_of_the_log() {
        let dir = std::env::temp_dir().join(format!("poe2lo-deals-{}", std::process::id()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs/Client.txt");
        fs::write(&file, log(BUYER) + "\r\n").unwrap();
        let add = |t: &str| {
            let mut f = fs::File::options().append(true).open(&file).unwrap();
            f.write_all(t.as_bytes()).unwrap();
        };
        let mut d = Deals::default();
        let game = dir.to_str().unwrap().to_owned();
        let sent = seconds("2026/12/25 17:20:01").unwrap();
        // Much later it is old news.
        assert!(!d.refresh(&game, sent + PATIENCE) && d.list.is_empty());
        d.stop();
        // The program was started two minutes after the message.
        assert!(d.refresh(&game, sent + 120));
        assert_eq!((d.list.len(), d.list[0].since), (1, sent));
        d.close(d.list[0].id);
        let line = log(SELLER) + "\r\n";
        let (a, b) = line.split_at(90);
        add(a);
        assert!(!d.refresh(&game, sent + 121));
        add(b);
        assert!(d.refresh(&game, sent + 122) && !d.refresh(&game, sent + 123));
        assert_eq!(d.list.len(), 1);
        // The log was cleared.
        fs::write(&file, log(BUYER) + "\r\n").unwrap();
        assert!(d.refresh(&game, sent + 124));
        assert_eq!(d.list.len(), 2);
        d.stop();
        assert!(d.list.is_empty());
        fs::remove_dir_all(&dir).unwrap();
        assert!(!d.refresh(&game, sent) && d.error.is_some());
    }

    #[test]
    fn truncated_line_without_timestamp_is_ignored() {
        let dir = std::env::temp_dir().join(format!("poe2lo-deals-trunc-{}", std::process::id()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs/Client.txt");
        let truncated = format!("123456 cff0716d [INFO Client 9000] {BUYER}\r\n");
        fs::write(&file, truncated).unwrap();
        let mut d = Deals::default();
        let now = seconds("2026/12/25 18:00:00").unwrap();
        assert!(!d.refresh(dir.to_str().unwrap(), now));
        assert!(d.list.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bulk_whispers_and_foreign_trailing_notes_are_parsed() {
        let en = Request::parse(
            "@From Trader: Hi, I'd like to buy your 10 Chaos Orb for my 1 divine in Standard",
        )
        .unwrap();
        assert!(en.incoming);
        assert_eq!(en.item, "10 Chaos Orb");
        assert_eq!(en.price, Some((1.0, "divine".into())));

        let ru = Request::parse(
            "@От Покупатель: Здравствуйте, хочу купить ваши 5 Сфера возвышения за мои 2 chaos в лиге Standard",
        )
        .unwrap();
        assert!(ru.incoming);
        assert_eq!(ru.price, Some((2.0, "chaos".into())));

        let fr = Request::parse(
            "@To Vendeur: Bonjour, je souhaiterais t'acheter Mageblood pour 20 divine dans Standard (onglet \"sell\"; position: 1, 2) offer 18d?",
        )
        .unwrap();
        assert_eq!(fr.item, "Mageblood");
        assert_eq!(fr.price, Some((20.0, "divine".into())));
        assert_eq!(fr.extra, "offer 18d?");
    }
}
