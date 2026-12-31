//! Trade-site client. One search per user action, within the site's limits.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::Token;
use crate::http::{Client, Response, encode};
use crate::lang::Lang;

const PAGE: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The site asked to wait this many seconds.
    Wait(u64),
    /// The saved trade session (`POESESSID`) is no longer accepted.
    SessionExpired,
    Other(String),
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Self::Other(s)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub amount: f64,
    pub currency: String,
    /// Unix time the item was listed.
    pub listed: u64,
    pub seller: String,
    pub title: String,
}

/// Ages the site can filter by, and how to call them.
const FRESH: [(&str, &str); 2] = [("3hours", "за 3 часа"), ("1hour", "за час")];

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub id: String,
    pub total: u64,
    /// Set if only lots listed lately were asked for, and says how lately.
    pub fresh: Option<&'static str>,
    pub listings: Vec<Listing>,
}

struct Rule {
    max: usize,
    period: Duration,
}

struct Bucket {
    rules: Vec<Rule>,
    hits: VecDeque<Instant>,
    blocked: Option<Instant>,
}

impl Bucket {
    fn new(spec: &str) -> Self {
        Self {
            rules: parse_rules(spec),
            hits: VecDeque::new(),
            blocked: None,
        }
    }

    /// How long to hold the next request to stay one below every limit.
    fn wait(&mut self, now: Instant) -> Duration {
        let longest = self
            .rules
            .iter()
            .map(|r| r.period)
            .max()
            .unwrap_or_default();
        while self
            .hits
            .front()
            .is_some_and(|t| now.duration_since(*t) > longest)
        {
            self.hits.pop_front();
        }
        let mut wait = self
            .blocked
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        for r in &self.rules {
            let allowed = r.max.saturating_sub(1).max(1);
            let recent = self
                .hits
                .iter()
                .filter(|t| now.duration_since(**t) < r.period)
                .count();
            if recent >= allowed {
                // The request that has to leave the window before we may go on.
                let oldest = self.hits[self.hits.len() - allowed];
                wait = wait.max(r.period.saturating_sub(now.duration_since(oldest)));
            }
        }
        wait
    }

    fn learn_headers(&mut self, spec: Option<&str>, state: Option<&str>, now: Instant) {
        if let Some(spec) = spec {
            let rules = parse_rules(spec);
            if !rules.is_empty() {
                self.rules = rules;
            }
        }
        if self.rules.is_empty() {
            return;
        }
        self.hits.push_back(now);
        // Requests from the browser count too: trust the site's own counter.
        if let Some(state) = state {
            let mut shorter = Duration::ZERO;
            for (rule, s) in self.rules.iter().zip(state.split(',')) {
                let mut n = s.split(':').filter_map(|x| x.parse::<u64>().ok());
                let used = n.next().unwrap_or(0) as usize;
                let ban = n.nth(1).unwrap_or(0);
                let ours = self
                    .hits
                    .iter()
                    .filter(|t| now.duration_since(**t) < rule.period)
                    .count();
                // Hits only this window knows about are older than the
                // previous, shorter window. When the system has been up for
                // less than `shorter`, skip synthesizing hits so long-window
                // counters never poison the shortest burst window.
                if let Some(when) = now.checked_sub(shorter) {
                    for _ in ours..used.min(rule.max) {
                        self.hits.push_back(when);
                    }
                }
                shorter = rule.period;
                if ban > 0 {
                    let until = now + Duration::from_secs(ban);
                    self.blocked = Some(self.blocked.map_or(until, |b| b.max(until)));
                }
            }
            self.hits.make_contiguous().sort_unstable();
        }
    }

    fn block(&mut self, secs: u64, now: Instant) {
        let until = now + Duration::from_secs(secs);
        self.blocked = Some(self.blocked.map_or(until, |b| b.max(until)));
    }
}

struct Policy {
    ip: Bucket,
    account: Bucket,
}

impl Policy {
    fn new(spec: &str) -> Self {
        Self {
            ip: Bucket::new(spec),
            account: Bucket::new(""),
        }
    }

    fn wait(&mut self, now: Instant) -> Duration {
        self.ip.wait(now).max(self.account.wait(now))
    }

    fn learn(&mut self, r: &Response, now: Instant) {
        let header = |n: &str| r.headers.get(n).map(String::as_str);
        self.ip.learn_headers(
            header("x-rate-limit-ip"),
            header("x-rate-limit-ip-state"),
            now,
        );
        if header("x-rate-limit-account").is_some()
            || header("x-rate-limit-account-state").is_some()
        {
            self.account.learn_headers(
                header("x-rate-limit-account"),
                header("x-rate-limit-account-state"),
                now,
            );
        }
        if r.status == 429 {
            let s = header("retry-after")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60);
            self.ip.block(s, now);
        }
    }
}

/// `5:10:60,15:60:300` = at most 5 requests in 10 s, 15 in 60 s.
fn parse_rules(spec: &str) -> Vec<Rule> {
    spec.split(',')
        .filter_map(|r| {
            let mut n = r.split(':').map(|x| x.trim().parse::<u64>().ok());
            Some(Rule {
                max: n.next()?? as usize,
                period: Duration::from_secs(n.next()??),
            })
        })
        .collect()
}

pub struct Trade {
    pub lang: Lang,
    pub session: Option<Token>,
    policies: HashMap<&'static str, Policy>,
    /// Questions `(league, body)` with more lots than the site sorts.
    crowded: Vec<(String, Value)>,
}

impl Default for Trade {
    fn default() -> Self {
        let policies = HashMap::from([
            (
                "search",
                Policy::new("5:10:60,15:60:300,30:300:1800,600:21600:3600"),
            ),
            (
                "fetch",
                Policy::new("12:4:10,16:12:300,50:300:300,1000:21600:1800"),
            ),
        ]);
        Self {
            lang: Lang::default(),
            session: None,
            policies,
            crowded: vec![],
        }
    }
}

#[derive(Deserialize)]
struct SearchReply {
    id: String,
    #[serde(default)]
    total: u64,
    /// There was so much that the site has not looked at everything: what it
    /// returns is sorted by price, but cheaper lots may be missing.
    #[serde(default)]
    inexact: Option<bool>,
    #[serde(default)]
    result: Vec<String>,
}

impl Trade {
    fn reset_account_buckets(&mut self) {
        for p in self.policies.values_mut() {
            p.account = Bucket::new("");
        }
    }

    pub fn set_session(&mut self, session: Option<Token>) {
        self.session = session;
        self.crowded.clear();
        self.reset_account_buckets();
    }

    pub fn take_session(&mut self) -> Option<Token> {
        self.crowded.clear();
        self.reset_account_buckets();
        self.session.take()
    }

    fn guarded(
        &mut self,
        policy: &'static str,
        patient: bool,
        call: impl FnOnce(Option<&str>) -> Result<Response, String>,
    ) -> Result<Vec<u8>, Error> {
        let p = self.policies.get_mut(policy).expect("known policy");
        let wait = p.wait(Instant::now());
        if !wait.is_zero() {
            // Short pauses are invisible to the user, long ones are reported.
            if !patient && wait > Duration::from_secs(2) {
                return Err(Error::Wait(wait.as_secs() + 1));
            }
            std::thread::sleep(wait);
        }
        let has_session = self.session.is_some();
        let r = call(self.session.as_ref().map(Token::as_str))?;
        p.learn(&r, Instant::now());
        match r.status {
            200 => Ok(r.body),
            401 if has_session => {
                self.session = None;
                Err(Error::SessionExpired)
            }
            429 => Err(Error::Wait(p.wait(Instant::now()).as_secs() + 1)),
            403 => Err(Error::Other(
                "Сайт торговли отклонил запрос (403). Открой поиск в браузере.".into(),
            )),
            s => {
                let full = site_full_message(&r.body);
                if has_session && full.as_deref().is_some_and(says_login_for_limit) {
                    self.session = None;
                    return Err(Error::SessionExpired);
                }
                Err(Error::Other(
                    site_message(&r.body).unwrap_or(format!("Сайт торговли ответил {s}")),
                ))
            }
        }
    }

    fn search(&mut self, http: &Client, league: &str, body: &Value) -> Result<SearchReply, Error> {
        let host = self.lang.host();
        let path = format!("/api/trade2/search/poe2/{}", encode(league));
        let raw = self.guarded("search", false, |s| {
            http.post_json_auth(host, &path, &body.to_string(), s)
        })?;
        serde_json::from_slice(&raw)
            .map_err(|e| Error::Other(format!("Непонятный ответ сайта: {e}")))
    }

    fn fetch(
        &mut self,
        http: &Client,
        id: &str,
        items: &[String],
        patient: bool,
    ) -> Result<Vec<Listing>, Error> {
        let safe = safe_fetch_ids(items);
        if safe.is_empty() {
            return Ok(vec![]);
        }
        let host = self.lang.host();
        let path = format!(
            "/api/trade2/fetch/{}?query={}&realm=poe2",
            safe.join(","),
            encode(id)
        );
        let raw = self.guarded("fetch", patient, |s| http.get_auth(host, &path, s))?;
        let v: Value = serde_json::from_slice(&raw).map_err(|e| Error::Other(e.to_string()))?;
        Ok(v["result"]
            .as_array()
            .map(|a| a.iter().filter_map(listing).collect())
            .unwrap_or_default())
    }

    /// If there are too many lots for the site to sort them all, asks about the
    /// latest ones only. Also says how late those are.
    fn cheapest(
        &mut self,
        http: &Client,
        league: &str,
        body: &Value,
    ) -> Result<(SearchReply, Option<&'static str>), Error> {
        let key = (league.to_owned(), body.clone());
        let partial = |r: &SearchReply| r.inexact == Some(true);
        let mut all = None;
        let was_crowded = self.crowded.iter().any(|k| k == &key);
        if !was_crowded {
            let r = self.search(http, league, body)?;
            if !partial(&r) {
                return Ok((r, None));
            }
            all = Some(r);
            // Remembered, so that a pause the site asks for now does not make
            // the next try start from the beginning.
            self.crowded.push(key.clone());
            if self.crowded.len() > 50 {
                self.crowded.remove(0);
            }
        }
        let mut best = None;
        for (age, words) in FRESH {
            let r = match self.search(http, league, &lately(body, age)) {
                Ok(r) => r,
                Err(Error::SessionExpired) => return Err(Error::SessionExpired),
                Err(e @ Error::Wait(_)) if best.is_none() && all.is_none() => return Err(e),
                Err(Error::Wait(_)) => break,
                // Adding `indexed` adds a `trade_filters` group and may exceed
                // the unauthenticated complexity cap; evict from `crowded` so
                // retries fall back to the baseline search instead of failing.
                Err(_) => {
                    self.crowded.retain(|k| k != &key);
                    break;
                }
            };
            // Too few to tell a price: better the lots of a longer time.
            if r.result.len() < PAGE {
                break;
            }
            let enough = !partial(&r);
            best = Some((r, Some(words)));
            if enough {
                break;
            }
        }
        match (best, all) {
            (Some(b), _) => Ok(b),
            (None, Some(r)) => Ok((r, None)),
            (None, None) => Ok((self.search(http, league, body)?, None)),
        }
    }

    /// Cheapest listings first; two pages are enough to see the price level.
    pub fn price_check(
        &mut self,
        http: &Client,
        league: &str,
        body: &Value,
    ) -> Result<Found, Error> {
        let (r, fresh) = self.cheapest(http, league, body)?;
        let mut listings = vec![];
        for page in r.result.chunks(PAGE).take(2) {
            match self.fetch(http, &r.id, page, false) {
                Ok(l) => listings.extend(l),
                Err(e) if listings.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        Ok(Found {
            id: r.id,
            total: r.total,
            fresh,
            listings,
        })
    }

    /// Everything the account has listed with a price (the site returns up to 100).
    pub fn account(&mut self, http: &Client, league: &str, account: &str) -> Result<Found, Error> {
        let body = json!({
            "query": {
                "status": {"option": "any"},
                "stats": [{"type": "and", "filters": []}],
                "filters": {"trade_filters": {"filters": {"account": {"input": account}}}}
            },
            "sort": {"price": "desc"}
        });
        let r = self.search(http, league, &body)?;
        let mut listings = vec![];
        for page in r.result.chunks(PAGE) {
            listings.extend(self.fetch(http, &r.id, page, true)?);
        }
        Ok(Found {
            id: r.id,
            total: r.total,
            fresh: None,
            listings,
        })
    }
}

/// The same question about lots listed not longer ago than `age`.
fn lately(body: &Value, age: &str) -> Value {
    let mut b = body.clone();
    b["query"]["filters"]["trade_filters"]["filters"]["indexed"] = json!({"option": age});
    b
}

fn safe_fetch_ids(items: &[String]) -> Vec<String> {
    items
        .iter()
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .map(|id| encode(id))
        .collect()
}

fn site_full_message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    Some(v["error"]["message"].as_str()?.to_owned())
}

fn site_message(body: &[u8]) -> Option<String> {
    Some(site_full_message(body)?.lines().next()?.to_owned())
}

fn says_login_for_limit(msg: &str) -> bool {
    let low = msg.to_lowercase();
    low.contains("logging in will increase") || low.contains("авторизация увеличит")
}

fn listing(v: &Value) -> Option<Listing> {
    let l = &v["listing"];
    let item = &v["item"];
    let title = match (
        item["name"].as_str().unwrap_or(""),
        item["typeLine"].as_str().unwrap_or(""),
    ) {
        ("", t) => t.to_owned(),
        (n, t) => format!("{n}, {t}"),
    };
    Some(Listing {
        amount: l["price"]["amount"].as_f64()?,
        currency: l["price"]["currency"].as_str()?.to_owned(),
        listed: l["indexed"].as_str().and_then(seconds).unwrap_or(0),
        seller: l["account"]["name"].as_str().unwrap_or_default().to_owned(),
        title,
    })
}

/// `2026-12-20T05:34:33Z` or `2026/12/20 05:34:33` -> seconds since 1970.
pub fn seconds(s: &str) -> Option<u64> {
    let n: Vec<i64> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .take(6)
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let [y, m, d, hh, mm, ss] = n[..] else {
        return None;
    };
    // Days from civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(days * 86_400 + hh * 3_600 + mm * 60 + ss).ok()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn page_url(lang: Lang, league: &str, id: &str) -> String {
    format!(
        "https://{}/trade2/search/poe2/{}/{}",
        lang.host(),
        encode(league),
        encode(id)
    )
}

pub fn query_url(lang: Lang, league: &str, body: &Value) -> String {
    format!(
        "https://{}/trade2/search/poe2/{}?q={}",
        lang.host(),
        encode(league),
        encode(&body.to_string())
    )
}

/// Median of the cheapest listings, one per seller, priced in one unit.
/// Repeated listings by one seller are a common way to fake a price level.
pub fn typical(listings: &[Listing], rate: impl Fn(&str) -> Option<f64>) -> Option<(f64, usize)> {
    let mut seen: Vec<&str> = vec![];
    let mut v = vec![];
    for l in listings {
        if seen.contains(&l.seller.as_str()) {
            continue;
        }
        if let Some(r) = rate(&l.currency) {
            seen.push(&l.seller);
            v.push(l.amount * r);
        }
    }
    v.sort_by(f64::total_cmp);
    v.truncate(10);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some((v[n / 2], n)),
        _ => Some((f64::midpoint(v[n / 2 - 1], v[n / 2]), n)),
    }
}

/// Median listing age (seconds) of the cheapest unique-seller sample.
/// Useful to warn the player when listings have been sitting unsold for days.
pub fn median_age_secs(listings: &[Listing], now_unix: u64) -> Option<u64> {
    let mut seen: Vec<&str> = vec![];
    let mut ages = vec![];
    for l in listings {
        if seen.contains(&l.seller.as_str()) {
            continue;
        }
        seen.push(&l.seller);
        if l.listed > 0 && now_unix >= l.listed {
            ages.push(now_unix - l.listed);
        }
        if ages.len() >= 10 {
            break;
        }
    }
    if ages.len() < 3 {
        return None;
    }
    ages.sort_unstable();
    Some(ages[ages.len() / 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time() {
        assert_eq!(seconds("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(seconds("2026-12-20T05:34:33Z"), Some(1_797_744_873));
        assert_eq!(seconds("мусор"), None);
    }

    #[test]
    fn limiter_stays_below_the_limit() {
        let mut p = Policy::new("3:10:60,5:60:300");
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert!(p.wait(t).is_zero());
        p.ip.hits.extend([at(0), at(1)]);
        assert_eq!(p.wait(at(2)), Duration::from_secs(8));
        assert!(p.wait(at(10)).is_zero());
        p.ip.hits.extend([at(20), at(40)]);
        assert_eq!(p.wait(at(41)), Duration::from_secs(19));
    }

    #[test]
    fn limiter_obeys_the_server() {
        let mut p = Policy::new("5:10:60");
        let t = Instant::now();
        let headers = HashMap::from([
            ("x-rate-limit-ip".into(), "8:10:60".into()),
            ("x-rate-limit-ip-state".into(), "7:10:0".into()),
        ]);
        p.learn(
            &Response {
                status: 200,
                headers,
                body: vec![],
            },
            t,
        );
        assert_eq!(p.ip.rules[0].max, 8);
        assert!(!p.wait(t).is_zero(), "чужие запросы тоже считаются");
        let headers = HashMap::from([("retry-after".into(), "30".into())]);
        p.learn(
            &Response {
                status: 429,
                headers,
                body: vec![],
            },
            t,
        );
        assert_eq!(p.wait(t), Duration::from_secs(30));
    }

    #[test]
    fn old_requests_do_not_block_short_windows() {
        let mut p = Policy::new("5:10:60,15:60:300,30:300:1800");
        let t = Instant::now() + Duration::from_secs(1000);
        let state = (
            "x-rate-limit-ip-state".into(),
            "1:10:0,1:60:0,12:300:0".into(),
        );
        p.learn(
            &Response {
                status: 200,
                headers: HashMap::from([state]),
                body: vec![],
            },
            t,
        );
        assert_eq!(p.ip.hits.len(), 12);
        assert!(p.wait(t).is_zero());
    }

    #[test]
    fn account_rate_limit_headers_are_obeyed() {
        let mut p = Policy::new("5:10:60");
        let t = Instant::now();
        p.learn(
            &Response {
                status: 200,
                headers: HashMap::from([
                    ("x-rate-limit-ip".into(), "12:4:60".into()),
                    ("x-rate-limit-ip-state".into(), "1:4:0".into()),
                    ("x-rate-limit-account".into(), "5:10:60".into()),
                    ("x-rate-limit-account-state".into(), "5:10:0".into()),
                ]),
                body: vec![],
            },
            t,
        );
        assert!(p.wait(t) >= Duration::from_secs(9));
    }

    #[test]
    fn detects_expired_session_complexity_hints() {
        assert!(says_login_for_limit(
            "Query is too complex. Logging in will increase this limit."
        ));
        assert!(says_login_for_limit(
            "Запрос слишком сложный. Авторизация увеличит данный лимит."
        ));
        assert!(!says_login_for_limit("Invalid query"));
    }

    #[test]
    fn fetch_ids_reject_path_injection() {
        let ids = vec![
            "abc123DEF".into(),
            "../evil?x=1".into(),
            "good_id-2".into(),
            "bad/id".into(),
            String::new(),
        ];
        assert_eq!(safe_fetch_ids(&ids), vec!["abc123DEF", "good_id-2"]);
    }

    #[test]
    fn an_answer_that_is_not_complete_is_noticed() {
        let reply = |s: &str| serde_json::from_str::<SearchReply>(s).unwrap();
        assert_eq!(
            reply(r#"{"id":"a","total":10000,"inexact":true,"result":["x"]}"#).inexact,
            Some(true)
        );
        assert_eq!(reply(r#"{"id":"a","inexact":null}"#).inexact, None);
        assert_eq!(reply(r#"{"id":"a","total":7}"#).inexact, None);

        // Everything else that was asked for stays.
        let body = json!({"query": {"type": "X", "filters": {
            "type_filters": {"filters": {"rarity": {"option": "normal"}}}}}, "sort": {"price": "asc"}});
        let less = lately(&body, FRESH[0].0);
        let f = &less["query"]["filters"];
        assert_eq!(f["trade_filters"]["filters"]["indexed"]["option"], "3hours");
        assert_eq!(f["type_filters"], body["query"]["filters"]["type_filters"]);
        assert_eq!(
            (&less["query"]["type"], &less["sort"]),
            (&body["query"]["type"], &body["sort"])
        );
    }

    #[test]
    fn one_seller_cannot_set_the_price() {
        let l = |amount, seller: &str| Listing {
            amount,
            currency: "exalted".into(),
            listed: 0,
            seller: seller.into(),
            title: String::new(),
        };
        let v = [
            l(1.0, "a"),
            l(1.0, "a"),
            l(1.0, "a"),
            l(10.0, "b"),
            l(12.0, "c"),
        ];
        assert_eq!(typical(&v, |_| Some(1.0)), Some((10.0, 3)));
        assert_eq!(typical(&v, |_| None), None);
    }

    #[test]
    fn rate_limit_ban_keeps_longest_duration() {
        let mut p = Policy::new("5:10:60,15:60:300");
        let t = Instant::now();
        p.learn(
            &Response {
                status: 429,
                headers: HashMap::from([
                    ("x-rate-limit-ip".into(), "5:10:60,15:60:300".into()),
                    ("x-rate-limit-ip-state".into(), "5:10:600,1:60:30".into()),
                ]),
                body: vec![],
            },
            t,
        );
        assert_eq!(p.wait(t), Duration::from_secs(600));
    }

    #[test]
    fn long_window_does_not_poison_burst_window_on_short_uptime() {
        let mut p = Policy::new("5:10:60,100:21600:3600");
        let t = Instant::now();
        // Even if the long window period exceeds uptime, we must not dump 90
        // synthetic hits into `now` (which would block the 10-second window).
        let huge_period = "5:10:60,100:999999999:3600";
        p.learn(
            &Response {
                status: 200,
                headers: HashMap::from([
                    ("x-rate-limit-ip".into(), huge_period.into()),
                    (
                        "x-rate-limit-ip-state".into(),
                        "1:10:0,90:999999999:0".into(),
                    ),
                ]),
                body: vec![],
            },
            t,
        );
        // After the 10s rule, `shorter` is 10s; wait is only from the 10s window if 90 hits leaked.
        // Note: on systems with uptime > 10s, `checked_sub(10s)` succeeds and puts them at t-10s
        // (which is OUTSIDE `< 10s` window!). On systems with uptime < 10s, `checked_sub` returns
        // None and skips them. Either way, `wait(t)` must be ZERO!
        assert!(p.wait(t).is_zero());
    }

    #[test]
    fn account_buckets_reset_on_session_change() {
        let mut trade = Trade::default();
        let t = Instant::now();
        trade.policies.get_mut("search").unwrap().learn(
            &Response {
                status: 200,
                headers: HashMap::from([
                    ("x-rate-limit-account".into(), "5:10:60".into()),
                    ("x-rate-limit-account-state".into(), "5:10:60".into()),
                ]),
                body: vec![],
            },
            t,
        );
        assert!(trade.policies["search"].account.blocked.is_some());
        trade.set_session(None);
        assert!(trade.policies["search"].account.blocked.is_none());
    }

    #[test]
    fn median_age_detects_stale_listings_per_unique_seller() {
        let day = 86_400;
        let now_u = 10_000_000;
        let mk = |days_ago: u64, seller: &str| Listing {
            amount: 1.0,
            currency: "divine".into(),
            listed: now_u - days_ago * day,
            seller: seller.into(),
            title: String::new(),
        };
        let list = [
            mk(1, "a"),
            mk(1, "a"), // duplicate seller ignored
            mk(5, "b"),
            mk(7, "c"),
        ];
        assert_eq!(median_age_secs(&list, now_u), Some(5 * day));
        assert_eq!(median_age_secs(&list[..2], now_u), None);
    }
}
