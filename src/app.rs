//! Program state. Knows nothing about windows: the host feeds it events and
//! carries out the `Action`s it leaves behind.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::auth::{self, LoginError, Token};
use crate::config::{Config, Slot};
use crate::deals::{Deals, Step};
use crate::guide::{self, Changes, Shelf, State};
use crate::history::{Earned, History};
use crate::http::Client;
use crate::icons::{Icons, Loaded};
use crate::item::{self, Item};
use crate::killers::{AREA, Diary, Stone};
use crate::lang::Lang;
use crate::maps::{self, Danger};
use crate::names::Names;
use crate::nap::Nap;
use crate::ninja::{RateHistory, Rates};
use crate::pictures::{self, Book};
use crate::query::Search;
use crate::session::{Session, local_now};
use crate::stash::{Counted, Kept, Pile, Price, Stash};
use crate::statdb::Db;
use crate::store;
use crate::tabs::{self, Kind};
use crate::trade::{self, Error, Found, Trade};
use crate::update;
use crate::vision::{self, Number, Picture, Reader};
use crate::wear::{self, Advice, Shown, Wardrobe};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Price,
    Stash,
    Guide,
    Session,
    Maps,
    Rates,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMode {
    /// Normal price check (`Slot::Price`).
    Price,
    /// Add item to stash (`Slot::Add`).
    Add,
    /// Offline waystone / tablet check (`Slot::Inspect`), never auto-searches.
    Inspect,
}

#[derive(Debug)]
pub enum Action {
    Close,
    Drag,
    Open(String),
    /// Let the player point at a guide file.
    PickGuide,
    /// One line for the chat of the game, by one press of a button.
    Say(String),
    /// Settings changed: save them and register the hotkeys again.
    Apply,
    Autostart(bool),
    /// Close and start the version that is on disk now.
    Restart,
    Quit,
}

enum Job {
    Dictionaries(Lang),
    Session(Option<Token>),
    Logout(Lang),
    Search {
        id: u64,
        league: String,
        body: Value,
    },
    Lots {
        league: String,
        account: String,
    },
}

enum Reply {
    Db(Result<Arc<Db>, String>),
    Leagues(Result<Vec<String>, String>),
    Searched(u64, Result<Found, Error>),
    Lots(Result<Found, Error>),
    LoggedIn(Result<Token, LoginError>),
    Rates(Result<Rates, String>),
    Icon(Loaded),
    /// How many pictures of currency have arrived, out of how many.
    Pictures(usize, usize),
    Book(Result<Book, String>),
    Counted {
        pic: Picture,
        time: u64,
        found: Option<tabs::Found>,
        book_ready: bool,
    },
    Names(Lang, Result<Box<Names>, String>),
    Updated(Result<Option<String>, String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Auth {
    SignedOut,
    LoggingIn,
    /// `saved == false` when `%LOCALAPPDATA%` is unavailable and the session is
    /// kept in memory only so nothing ever lands in Documents/OneDrive.
    SignedIn {
        saved: bool,
    },
    Expired,
    NoRuntime,
    Failed(String),
}

#[derive(Debug, PartialEq)]
pub enum Update {
    Unknown,
    Busy,
    Current,
    /// Installed, runs from the next start.
    Ready(String),
    Failed(String),
}

pub enum Look {
    Idle,
    Busy,
    Done(Found),
    Wait(Instant),
    Failed(String),
}

impl Look {
    fn from(r: Result<Found, Error>) -> Self {
        match r {
            Ok(f) => Self::Done(f),
            Err(Error::Wait(s)) => Self::Wait(Instant::now() + Duration::from_secs(s)),
            Err(Error::SessionExpired) => {
                Self::Failed("Сессия на сайте торговли истекла — войди снова в Настройках.".into())
            }
            Err(Error::Other(e)) => Self::Failed(e),
        }
    }
}

pub struct Check {
    id: u64,
    pub item: Item,
    pub search: Search,
    pub look: Look,
    /// Bulk goods are priced by poe.ninja without asking the trade site.
    pub rate_id: Option<String>,
    pub added: bool,
    /// What the guide thinks of it, as soon as the names are there.
    pub advice: Option<Advice>,
    /// Selected paired worn slot for numeric stat-delta comparison (e.g. Ring1 vs Ring2).
    pub compare_place: Option<String>,
    /// Goes to the stash as soon as its price is known.
    add: bool,
    /// Opened via the quick map/tablet check hotkey: keep price search collapsed.
    pub inspect_only: bool,
}

pub struct App {
    /// Nothing was kept from an earlier start.
    pub first_run: bool,
    pub cfg: Config,
    pub tab: Tab,
    pub db: Option<Arc<Db>>,
    pub db_error: Option<String>,
    pub leagues: Vec<String>,
    pub rates: Rates,
    pub rate_history: RateHistory,
    pub rates_busy: bool,
    pub rates_error: Option<String>,
    /// Quick currency converter state on the Rates tab.
    pub conv_amount: f64,
    pub conv_currency: &'static str,
    /// Optional max budget for "Find on trade" links on the Guide tab.
    pub guide_max_price: f64,
    pub guide_price_cur: &'static str,
    /// Cached GuideOffer list keyed by `(status, max_price.to_bits(), currency)`.
    guide_offers_cache: Option<(&'static str, u64, &'static str, Vec<wear::GuideOffer>)>,
    /// Input fields for adding a manual expense on the Session tab.
    pub expense_amount: f64,
    pub expense_currency: &'static str,
    pub expense_note: String,
    pub check: Option<Check>,
    pub note: Option<String>,
    pub stash: Stash,
    pub session: Session,
    pub history: History,
    pub deals: Deals,
    /// Only the trade requests are on the screen, without the panel.
    pub small: bool,
    pub nap: Nap,
    pub diary: Diary,
    pub guide: Shelf,
    pub wardrobe: Wardrobe,
    /// What the author has changed, once the names for it are there.
    pub changes: Option<Changes>,
    names: Option<Names>,
    names_busy: bool,
    pub names_error: Option<String>,
    pub icons: Icons,
    pub update: Update,
    update_time: Option<Instant>,
    pub auth: Auth,
    pub lots: Look,
    pub rate_filter: String,
    /// Waiting for a new key combination for this slot.
    pub rebinding: Option<Slot>,
    pub autostart: bool,
    pub actions: Vec<Action>,
    pub today: fn() -> String,
    reader: Arc<Reader>,
    /// The tab whose currency is listed.
    pub open: Option<u64>,
    /// Digits of the last screenshot, for learning from corrections: the tab
    /// and one entry per pile, if it lies in a single cell.
    readings: (u64, Vec<Option<Number>>),
    book: Option<Arc<Book>>,
    /// Loading: done, out of.
    pub book_busy: Option<(usize, usize)>,
    /// A screenshot that waits for the pictures, and its time.
    waiting_shot: Option<(Picture, u64)>,
    waiting_text: Option<(String, CopyMode)>,
    next_id: u64,
    jobs: Sender<Job>,
    replies: Receiver<Reply>,
    reply_to: Sender<Reply>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl App {
    pub fn new(today: fn() -> String, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let (jobs, inbox) = mpsc::channel();
        let (reply_to, replies) = mpsc::channel();
        {
            let (out, wake) = (reply_to.clone(), wake.clone());
            thread::spawn(move || worker(&inbox, &out, &*wake));
        }
        let icons = {
            let (out, wake) = (reply_to.clone(), wake.clone());
            Icons::new(move |i| {
                let _ = out.send(Reply::Icon(i));
                wake();
            })
        };
        let kept: Option<Config> = store::load("config.json");
        let first_run = kept.is_none();
        let cfg = kept.unwrap_or_default().sanitized();
        let rates = Rates::cached();
        let mut rate_history = RateHistory::cached();
        if rate_history.record(&(today)(), &rates) {
            rate_history.save();
        }
        let stash: Stash = store::load("stash.json").unwrap_or_default();
        let session: Session = store::load("session.json").unwrap_or_default();
        auth::cleanup_stale_profiles();
        store::prune_old_pictures();
        let saved_session = auth::load();
        let auth_state = if saved_session.is_some() {
            Auth::SignedIn { saved: true }
        } else {
            Auth::SignedOut
        };
        if let Some(tok) = saved_session {
            let _ = jobs.send(Job::Session(Some(tok)));
        }
        let _ = jobs.send(Job::Dictionaries(cfg.lang));
        Self {
            first_run,
            cfg,
            tab: Tab::Price,
            db: None,
            db_error: None,
            leagues: vec![],
            rates,
            rate_history,
            rates_busy: false,
            rates_error: None,
            conv_amount: 1.0,
            conv_currency: "divine",
            guide_max_price: 0.0,
            guide_price_cur: "divine",
            guide_offers_cache: None,
            expense_amount: 0.0,
            expense_currency: "chaos",
            expense_note: String::new(),
            check: None,
            note: None,
            stash: stash.upgraded(),
            session: session.upgraded(),
            deals: Deals::default(),
            small: false,
            nap: Nap::default(),
            diary: store::load("maps.json").unwrap_or_default(),
            history: store::load("sessions.json").unwrap_or_default(),
            guide: Shelf::load(),
            wardrobe: Wardrobe::load(),
            changes: None,
            names: None,
            names_busy: false,
            names_error: None,
            icons,
            update: Update::Unknown,
            update_time: None,
            auth: auth_state,
            lots: Look::Idle,
            rate_filter: String::new(),
            rebinding: None,
            autostart: false,
            actions: vec![],
            today,
            reader: Arc::new(Reader::new(store::load("digits.json").unwrap_or_default())),
            open: None,
            readings: (0, vec![]),
            book: None,
            book_busy: None,
            waiting_shot: None,
            waiting_text: None,
            next_id: 0,
            jobs,
            replies,
            reply_to,
            wake,
        }
    }

    /// Called when the worker announced something. True if a repaint is due.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok(r) = self.replies.try_recv() {
            any = true;
            match r {
                // Words of the language the player has just left.
                Reply::Db(Ok(db)) if db.lang != self.cfg.lang => {}
                Reply::Db(Ok(db)) => {
                    if self.cfg.tablets.translate_mods(&db) {
                        let _ = store::save("config.json", &self.cfg);
                    }
                    self.db = Some(db);
                    self.db_error = None;
                    self.guide_offers_cache = None;
                    if let Some((text, mode)) = self.waiting_text.take() {
                        self.item_text(&text, mode);
                    }
                    self.count_waiting();
                }
                Reply::Db(Err(e)) => self.db_error = Some(e),
                Reply::Leagues(Ok(l)) => {
                    // A finished league disappears from the list.
                    if !l.contains(&self.cfg.league) {
                        self.set_league(l[0].clone());
                    }
                    self.leagues = l;
                }
                Reply::Leagues(Err(e)) => self.db_error = Some(e),
                Reply::Searched(id, r) => {
                    if matches!(r, Err(Error::SessionExpired)) {
                        auth::clear();
                        self.auth = Auth::Expired;
                    }
                    if let Some(c) = self.check.as_mut().filter(|c| c.id == id) {
                        c.look = Look::from(r);
                        if std::mem::take(&mut c.add) {
                            self.keep_checked();
                        }
                    }
                }
                Reply::LoggedIn(r) => match r {
                    Ok(token) => match auth::save(&token) {
                        Ok(saved) => {
                            self.auth = Auth::SignedIn { saved };
                            let _ = self.jobs.send(Job::Session(Some(token)));
                            if let Some(c) = &mut self.check
                                && matches!(c.look, Look::Idle | Look::Failed(_))
                            {
                                c.search = Search::for_item(&c.item, self.cfg.min_percent, true);
                                c.look = Look::Idle;
                            }
                        }
                        Err(e) => {
                            self.auth = Auth::Failed(format!("Не удалось сохранить сессию: {e}"));
                        }
                    },
                    Err(LoginError::Cancelled) => {
                        self.auth = if auth::load().is_some() {
                            Auth::SignedIn { saved: true }
                        } else {
                            Auth::SignedOut
                        };
                    }
                    Err(LoginError::NoRuntime) => self.auth = Auth::NoRuntime,
                    Err(LoginError::Failed(e)) => self.auth = Auth::Failed(e),
                },
                Reply::Icon(i) => self.icons.put(i),
                Reply::Pictures(n, of) => self.book_busy = Some((n, of)),
                Reply::Book(r) => {
                    self.book_busy = None;
                    match r {
                        Ok(b) => {
                            self.book = Some(Arc::new(b));
                            self.count_waiting();
                        }
                        Err(e) => {
                            self.waiting_shot = None;
                            self.note = Some(format!(
                                "Картинки валюты не загрузились: {e}. Нажми ещё раз, \
                                 продолжу с того же места."
                            ));
                        }
                    }
                }
                Reply::Counted {
                    pic,
                    time,
                    found,
                    book_ready,
                } => {
                    self.finish_count_tab(pic, time, found, book_ready);
                }
                Reply::Names(lang, r) => {
                    self.names_busy = false;
                    match r {
                        _ if lang != self.cfg.lang => {}
                        Ok(n) => {
                            self.names = Some(*n);
                            self.changes = None;
                            self.guide_offers_cache = None;
                            self.advise();
                        }
                        Err(e) => self.names_error = Some(e),
                    }
                }
                Reply::Updated(r) => {
                    self.update = match r {
                        Ok(Some(v)) => Update::Ready(v),
                        Ok(None) => Update::Current,
                        Err(e) => Update::Failed(e),
                    }
                }
                Reply::Lots(r) => {
                    if matches!(r, Err(Error::SessionExpired)) {
                        auth::clear();
                        self.auth = Auth::Expired;
                    }
                    self.lots = Look::from(r);
                }
                Reply::Rates(r) => {
                    self.rates_busy = false;
                    match r {
                        Ok(mut r) if r.league == self.cfg.league => {
                            if r.partial {
                                r.merge_missing(&self.rates);
                            }
                            self.rates = r;
                            self.rates_error = None;
                            let _ = store::save_cached("rates.json", &self.rates);
                            if self.rate_history.record(&(self.today)(), &self.rates) {
                                self.rate_history.save();
                            }
                            self.match_rate();
                            self.stash_changed();
                            if let Some((text, mode)) = self.waiting_text.take() {
                                self.item_text(&text, mode);
                            }
                        }
                        Ok(_) => self.want_rates(),
                        Err(e) => {
                            self.rates_error = Some(e);
                            if self.db.is_some() && self.waiting_text.take().is_some() {
                                self.note = Some("Курсы не загрузились, попробуй ещё раз".into());
                            }
                        }
                    }
                }
            }
        }
        any
    }

    pub fn logged_in(&self) -> bool {
        matches!(self.auth, Auth::SignedIn { .. })
    }

    pub fn start_login(&mut self) {
        if self.auth == Auth::LoggingIn {
            auth::focus_open_login();
            return;
        }
        self.auth = Auth::LoggingIn;
        let (lang, out, wake) = (self.cfg.lang, self.reply_to.clone(), self.wake.clone());
        thread::spawn(move || {
            let r = auth::login(lang);
            let _ = out.send(Reply::LoggedIn(r));
            wake();
        });
    }

    pub fn logout(&mut self) {
        auth::cancel_open_login();
        auth::clear();
        self.auth = Auth::SignedOut;
        let _ = self.jobs.send(Job::Logout(self.cfg.lang));
    }

    pub fn retry_dictionaries(&mut self) {
        self.db_error = None;
        let _ = self.jobs.send(Job::Dictionaries(self.cfg.lang));
    }

    /// Names on the trade site and on items follow the language of the game.
    pub fn set_language(&mut self, lang: Lang) {
        if self.cfg.lang == lang {
            return;
        }
        self.cfg.lang = lang;
        maps::translate(&mut self.cfg.dangers, lang);
        self.cfg.tablets.translate(lang);
        self.check = None;
        self.db = None;
        (self.names, self.names_error) = (None, None);
        self.changes = None;
        self.guide_offers_cache = None;
        self.actions.push(Action::Apply);
        self.retry_dictionaries();
    }

    pub fn set_league(&mut self, league: String) {
        let changed = self.cfg.league != league;
        self.cfg.league = league;
        if self.rates.league != self.cfg.league {
            self.rates = Some(Rates::cached())
                .filter(|r| r.league == self.cfg.league)
                .unwrap_or_default();
        }
        // Every league has its own stash; park the old one on disk.
        let stash_switched = !self.stash.league.is_empty() && self.stash.league != self.cfg.league;
        if stash_switched {
            let _ = store::save(&stash_file(&self.stash.league), &self.stash);
            let old: Stash = store::load(&stash_file(&self.cfg.league)).unwrap_or_default();
            self.stash = old.upgraded();
        }
        if changed || stash_switched || self.stash.league != self.cfg.league {
            self.session.forget();
            self.open = None;
            self.readings = (0, vec![]);
            self.lots = Look::Idle;
            self.save_session();
        }
        self.stash.league.clone_from(&self.cfg.league);
        if changed || stash_switched {
            let _ = store::save("stash.json", &self.stash);
        }
        self.actions.push(Action::Apply);
        self.want_rates();
    }

    /// Refreshes the rates if they are older than an hour. Only called on
    /// user actions, so an idle overlay never touches the network.
    pub fn want_rates(&mut self) {
        if self.rates_busy || self.cfg.league.is_empty() || self.rates.fresh(&self.cfg.league) {
            return;
        }
        self.rates_busy = true;
        let (league, out, wake) = (
            self.cfg.league.clone(),
            self.reply_to.clone(),
            self.wake.clone(),
        );
        thread::spawn(move || {
            let r = Client::shared().and_then(|c| Rates::load(&c, &league));
            let _ = out.send(Reply::Rates(r));
            wake();
        });
    }

    /// Looks for a new version at the start and then, if the program is in
    /// use, a few times a day. `now` is the user pressing the button.
    pub fn check_updates(&mut self, now: bool) {
        let recent = self
            .update_time
            .is_some_and(|t| t.elapsed() < Duration::from_secs(6 * 3600));
        let skip = !now && (recent || !self.cfg.auto_update || cfg!(debug_assertions));
        if skip || matches!(self.update, Update::Busy | Update::Ready(_)) {
            return;
        }
        self.update = Update::Busy;
        self.update_time = Some(Instant::now());
        let (out, wake) = (self.reply_to.clone(), self.wake.clone());
        thread::spawn(move || {
            let r = Client::shared().and_then(|c| update::run(&c));
            let _ = out.send(Reply::Updated(r));
            wake();
        });
    }

    /// Item text arrived from the clipboard.
    pub fn item_text(&mut self, text: &str, mode: CopyMode) {
        let add = mode == CopyMode::Add;
        let inspect = mode == CopyMode::Inspect;
        self.note = None;
        self.tab = Tab::Price;
        if let Some(l) = Lang::of(text) {
            self.set_language(l);
        }
        let Some(db) = self.db.clone() else {
            self.waiting_text = Some((text.to_owned(), mode));
            self.note = Some("Загружаю базу свойств…".into());
            return;
        };
        self.want_rates();
        let Some(item) = item::parse(text, &db) else {
            self.check = None;
            self.note = Some("Не получилось разобрать предмет".into());
            return;
        };
        if inspect && !item.is_waystone() && !item.is_tablet() {
            self.check = None;
            self.note = Some("Наведи курсор на путевой камень или плитку".into());
            return;
        }
        if item.currency_id.is_some() && self.rates_busy && self.rates.divine.is_empty() {
            self.check = None;
            self.waiting_text = Some((text.to_owned(), mode));
            self.note = Some("Загружаю курсы…".into());
            return;
        }
        if !self.cfg.tried {
            self.cfg.tried = true;
            let _ = store::save("config.json", &self.cfg);
        }
        self.next_id += 1;
        // Waystones (and quick map/tablet checks) are looked through by the
        // dozen: that must not eat up the site's limit of searches.
        let is_waystone = item.is_waystone();
        if is_waystone {
            self.remember_waystone(&item);
        }
        let search = Search::for_item(&item, self.cfg.min_percent, self.logged_in());
        self.check = Some(Check {
            id: self.next_id,
            item,
            search,
            look: Look::Idle,
            rate_id: None,
            added: false,
            advice: None,
            compare_place: None,
            add,
            inspect_only: inspect,
        });
        self.advise();
        self.match_rate();
        let by_rate = self.check.as_ref().is_some_and(|c| c.rate_id.is_some());
        if by_rate {
            if add {
                self.keep_checked();
                self.tab = Tab::Stash;
            }
        } else if add || (self.cfg.auto_search && !is_waystone && !inspect) {
            self.run_search();
        }
    }

    fn match_rate(&mut self) {
        if let Some(c) = &mut self.check {
            c.rate_id = c
                .item
                .currency_id
                .clone()
                .filter(|id| self.rates.exalted(id).is_some());
        }
    }

    pub fn run_search(&mut self) {
        self.next_id += 1;
        let id = self.next_id;
        let Some(c) = &mut self.check else { return };
        c.id = id;
        c.look = Look::Busy;
        let body = c.search.body(self.cfg.status());
        let _ = self.jobs.send(Job::Search {
            id,
            league: self.cfg.league.clone(),
            body,
        });
    }

    pub fn load_lots(&mut self) {
        self.lots = Look::Busy;
        let (league, account) = (self.cfg.league.clone(), self.cfg.account.trim().to_owned());
        let _ = self.jobs.send(Job::Lots { league, account });
    }

    /// Typical price of the current search: exalted orbs and sample size.
    pub fn typical(&self) -> Option<(f64, usize)> {
        let Look::Done(f) = &self.check.as_ref()?.look else {
            return None;
        };
        trade::typical(&f.listings, |c| self.rates.exalted(c))
    }

    /// Adds the checked item to the stash total.
    pub fn keep_checked(&mut self) {
        let typical = self.typical();
        let per_div = self.rates.exalted_per_divine;
        let Some(c) = &mut self.check else { return };
        let price = match (&c.rate_id, typical) {
            (Some(id), _) => Price::Rate(id.clone()),
            (None, Some((ex, _))) if per_div > 0.0 && ex >= per_div => Price::Fixed {
                amount: ex / per_div,
                currency: "divine".into(),
            },
            (None, Some((ex, _))) => Price::Fixed {
                amount: ex,
                currency: "exalted".into(),
            },
            _ => return,
        };
        let title = match &c.item.name {
            Some(n) => n.clone(),
            None => c.item.base.clone(),
        };
        c.added = true;
        let new = Kept {
            title,
            count: c.item.stack.max(1),
            price,
            added: trade::now(),
        };
        self.note = Some(format!("Добавлено: {} × {}", new.title, new.count));
        self.stash.add(new);
        self.stash_changed();
    }

    /// Counts the open stash tab on a fresh screenshot.
    pub fn tab_picture(&mut self, p: Picture) {
        self.tab = Tab::Stash;
        self.want_rates();
        self.count_tab(p, trade::now());
    }

    fn count_waiting(&mut self) {
        if let Some((p, time)) = self.waiting_shot.take() {
            self.count_tab(p, time);
        }
    }

    /// Pictures are only needed once somebody counts a tab.
    fn want_book(&mut self) {
        let Some(db) = self.db.as_ref().filter(|_| self.book_busy.is_none()) else {
            return;
        };
        let want = db.pictures();
        self.book = pictures::kept(&want).map(Arc::new);
        if self.book.is_some() {
            return;
        }
        self.book_busy = Some((0, want.len()));
        let (out, wake) = (self.reply_to.clone(), self.wake.clone());
        thread::spawn(move || {
            let tell = |n, of| {
                let _ = out.send(Reply::Pictures(n, of));
                wake();
            };
            let r = pictures::load(&want, &tell);
            let _ = out.send(Reply::Book(r));
            wake();
        });
    }

    fn count_tab(&mut self, p: Picture, time: u64) {
        if self.book.is_none() {
            self.want_book();
        }
        if self.book_busy.is_none() {
            self.note = Some("Считаю вкладку…".into());
        }
        let reader = Arc::clone(&self.reader);
        let book = self.book.clone();
        let book_ready = book.is_some();
        let (out, wake) = (self.reply_to.clone(), self.wake.clone());
        thread::spawn(move || {
            let found = tabs::look(&p, &reader, book.as_deref());
            let _ = out.send(Reply::Counted {
                pic: p,
                time,
                found,
                book_ready,
            });
            wake();
        });
    }

    fn finish_count_tab(&mut self, p: Picture, time: u64, found: Option<tabs::Found>, ready: bool) {
        let Some(got) = found else {
            self.note = Some(
                "Не вижу вкладки тайника. Открой её, убери курсор с вещей и нажми ещё раз.".into(),
            );
            let _ = store::save_picture("last-shot.bmp", &p);
            return;
        };
        if ready {
            self.report(&got, p.height < vision::TINY);
            if got.strangers > 0 {
                let _ = store::save_picture("last-shot.bmp", &p);
            }
        } else {
            // The currency tab can be read without pictures, except for the
            // free cells; the rest has to wait.
            self.waiting_shot = Some((p, time));
            self.note = None;
            if got.kind != Kind::Currency {
                return;
            }
        }
        let cheap = |id: &String| self.rates.exalted(id).unwrap_or(f64::MAX);
        let mut piles = vec![];
        let mut digits = vec![];
        for s in got.stacks {
            let mut ids = s.ids;
            // Nobody should find out later that the stash is worth less.
            ids.sort_by(|a, b| cheap(a).total_cmp(&cheap(b)));
            piles.push(Pile {
                ids,
                count: s.count,
                check: !s.sure,
                cells: s.cells,
            });
            digits.push(s.number);
        }
        let before: Vec<_> = self.stash.tabs.iter().map(|t| (t.id, t.shot())).collect();
        let i = self.stash.put(Counted {
            id: 0,
            kind: got.kind,
            label: got.label,
            name: None,
            time,
            piles,
        });
        let tab = &self.stash.tabs[i];
        let (id, shot) = (tab.id, tab.shot());
        self.refresh_session();
        let before = before.into_iter().find(|(i, _)| *i == id);
        self.session.counted(id, &shot, before.map(|b| b.1));
        self.open = Some(id);
        self.readings = (id, digits);
        self.stash_changed();
    }

    fn report(&mut self, got: &tabs::Found, tiny: bool) {
        let doubtful = got.stacks.iter().filter(|s| !s.sure).count();
        let cells: u32 = got.stacks.iter().map(|s| s.cells).sum();
        let mut note = match cells {
            0 => "Валюты в этой вкладке не нашлось".to_owned(),
            n => format!("Посчитано стопок: {n}"),
        };
        if doubtful > 0 {
            note += &format!(", проверь выделенные: {doubtful}");
        }
        if got.strangers > 0 {
            note += &format!(". Не узнал стопок: {}, в сумму они не вошли", got.strangers);
        }
        if tiny {
            note += ". Окно игры маленькое, поэтому перепроверь все числа";
        }
        self.note = Some(note);
    }

    /// The user typed the right number over a misread one.
    pub fn corrected(&mut self, tab: u64, pile: usize, count: u32) {
        if let Some(t) = self.stash.tabs.iter_mut().find(|t| t.id == tab)
            && let Some(p) = t.piles.get_mut(pile)
        {
            p.check = false;
        }
        if self.readings.0 != tab {
            return;
        }
        if let Some(Some(n)) = self.readings.1.get(pile)
            && Arc::make_mut(&mut self.reader).learn(n, count)
        {
            let _ = store::save("digits.json", &self.reader.learned());
        }
    }

    /// Forgets a tab: sold out, renamed or counted by mistake.
    pub fn forget_tab(&mut self, id: u64) {
        self.stash.tabs.retain(|t| t.id != id);
        self.session.bases.retain(|(i, _)| *i != id);
        self.stash_changed();
    }

    /// Reads the game's log, if the player agreed to that.
    pub fn refresh_session(&mut self) {
        if self.cfg.read_log
            && !self.cfg.game_dir.is_empty()
            && self.session.refresh(&self.cfg.game_dir)
        {
            if self.diary.follow(self.session.map_runs()) {
                self.save_diary();
            }
            self.follow_history();
        }
    }

    /// Looks for trade requests, if the player agreed to that. True if there
    /// is something to redraw.
    pub fn follow_deals(&mut self) -> bool {
        self.cfg.deals
            && !self.cfg.game_dir.is_empty()
            && self.deals.refresh(&self.cfg.game_dir, local_now())
    }

    pub fn deal_step(&mut self, id: u64, step: Step) {
        if let Some(line) = self.deals.press(id, step, local_now()) {
            self.actions.push(Action::Say(line));
        }
    }

    /// The next map is most likely opened with it.
    fn remember_waystone(&mut self, it: &Item) {
        let Some(tier) = it.waystone_tier.filter(|_| self.cfg.read_log) else {
            return;
        };
        // Maps played before this check must not get this waystone.
        self.refresh_session();
        let mods = it.mods.iter().map(Danger::of).collect();
        self.diary.check(Stone {
            time: local_now(),
            title: it.name.as_ref().unwrap_or(&it.base).clone(),
            level: tier + AREA,
            mods: (!it.unidentified).then_some(mods),
        });
        self.save_diary();
    }

    /// Looks for new guide files and compares the right one with the player's.
    pub fn refresh_guide(&mut self) -> State {
        if self.guide.refresh() {
            self.changes = None;
        }
        let state = self.guide.state();
        if let State::Newer(i) = state
            && self.changes.is_none()
        {
            self.want_names(Some(i));
            if let (Some(n), Some(own)) = (&self.names, self.guide.own()) {
                self.changes = Some(guide::compare(own, &self.guide.files[i].guide, n));
            }
        }
        state
    }

    /// Another file was chosen, on either side of the comparison.
    /// The player has pointed at a file: it is theirs if there was none, and
    /// something to compare with otherwise.
    pub fn add_guide(&mut self, path: &std::path::Path) {
        self.tab = Tab::Guide;
        let (i, copied) = match self.guide.add(path) {
            Ok(got) => got,
            Err(e) => {
                self.guide_chosen();
                self.note = Some(e);
                return;
            }
        };
        let f = &self.guide.files[i];
        let mut note = format!("Гайд «{}» загружен.", f.title());
        if self.guide.own().is_some_and(|o| o.same(&f.guide)) {
            note = "Это тот же гайд, по которому ты уже играешь.".into();
        } else if self.guide.mine.is_none() {
            self.guide.take(i);
        } else {
            self.guide.picked = Some(f.path.clone());
        }
        if copied {
            note += " Файл уже в папке игры: открой дерево умений, кнопка планировщика вверху \
                     слева, и выбери его.";
        }
        self.guide_chosen();
        self.note = Some(note);
    }

    pub fn guide_chosen(&mut self) {
        self.changes = None;
        self.guide_offers_cache = None;
        self.advise();
    }

    /// Compares the checked item with the guide and with what is worn.
    fn advise(&mut self) {
        let Some(c) = &self.check else { return };
        if !wear::is_gear(&c.item) || self.guide.recall().is_none() {
            return;
        }
        self.want_names(None);
        if let (Some(c), Some(g), Some(n), Some(db)) =
            (&mut self.check, self.guide.own(), &self.names, &self.db)
        {
            c.advice = wear::advise(&c.item, g, &self.wardrobe, n, db);
        }
    }

    /// The checked item is what the player wears in this place.
    pub fn put_on(&mut self, place: &str) {
        let Some(c) = &self.check else { return };
        let shown = Shown::new(&c.item);
        // One thing cannot be worn twice.
        self.wardrobe
            .worn
            .retain(|_, s| !wear::same_shown(s, &shown));
        self.wardrobe.worn.insert(place.to_owned(), shown);
        self.wardrobe.save();
        self.advise();
    }

    pub fn undress(&mut self) {
        self.wardrobe.worn.clear();
        self.wardrobe.save();
        self.advise();
    }

    pub fn names_ready(&self) -> bool {
        self.names.is_some() && !self.names_busy
    }

    pub fn retry_names(&mut self) {
        self.names_error = None;
        self.advise();
    }

    /// Names are loaded only for something to compare, and kept on disk.
    fn want_names(&mut self, new: Option<usize>) {
        if self.names_busy || self.names_error.is_some() {
            return;
        }
        let new = new.map(|i| &self.guide.files[i].guide);
        let gems = self.guide.own().into_iter().chain(new);
        let gems = gems.flat_map(guide::Guide::gems);
        let fresh = match &self.names {
            Some(n) => n.fresh(gems, trade::now()),
            None => {
                let (kept, fresh) = Names::kept(self.cfg.lang, gems);
                self.names = kept;
                fresh
            }
        };
        if fresh {
            return;
        }
        self.names_busy = true;
        let (out, wake) = (self.reply_to.clone(), self.wake.clone());
        let lang = self.cfg.lang;
        thread::spawn(move || {
            let r = Client::shared().and_then(|c| Names::load(&c, lang));
            let _ = out.send(Reply::Names(lang, r.map(Box::new)));
            wake();
        });
    }

    /// Writes down how the session is going, for the list of past ones.
    fn follow_history(&mut self) {
        let all = self.session.sessions(self.history.starts());
        let income = self.session.income(&self.stash.tabs, &self.rates);
        let earned = income.and_then(|i| Earned::new(i.exalted, &self.rates));
        if self.history.follow(&all, self.session.start(), earned) {
            let _ = store::save("sessions.json", &self.history);
        }
    }

    pub fn guide_offers(&mut self) -> Option<&[wear::GuideOffer]> {
        let own = self.guide.own()?.clone();
        self.want_names(None);
        let (names, db) = (self.names.as_ref()?, self.db.as_ref()?);
        let status = self.cfg.status();
        let key = (status, self.guide_max_price.to_bits(), self.guide_price_cur);
        let hit = self
            .guide_offers_cache
            .as_ref()
            .is_some_and(|(s, p, c, _)| (*s, *p, *c) == key);
        if !hit {
            let budget = (self.guide_max_price > 0.0)
                .then_some((self.guide_max_price, self.guide_price_cur));
            let built = wear::guide_offers(&own, status, budget, names, db);
            self.guide_offers_cache = Some((key.0, key.1, key.2, built));
        }
        self.guide_offers_cache
            .as_ref()
            .map(|(_, _, _, offers)| offers.as_slice())
    }

    pub fn add_expense(&mut self) {
        if self.expense_amount <= 0.0 || !self.expense_amount.is_finite() {
            return;
        }
        let note = std::mem::take(&mut self.expense_note);
        self.session
            .add_expense(self.expense_amount, self.expense_currency, note);
        self.expense_amount = 0.0;
        self.save_session();
        self.follow_history();
    }

    pub fn remove_expense(&mut self, index: usize) {
        self.session.remove_expense(index);
        self.save_session();
        self.follow_history();
    }

    pub fn start_over(&mut self) {
        self.follow_history();
        self.session.start_over();
        self.save_session();
        self.follow_history();
    }

    pub fn save_diary(&self) {
        let _ = store::save("maps.json", &self.diary);
    }

    pub fn save_session(&self) {
        let _ = store::save("session.json", &self.session);
    }

    pub fn stash_changed(&mut self) {
        for s in &self.stash.tabs {
            self.session.corrected(s.id, &s.shot());
        }
        self.save_session();
        self.stash.league.clone_from(&self.cfg.league);
        self.stash.note(&(self.today)(), &self.rates);
        let _ = store::save("stash.json", &self.stash);
        self.follow_history();
    }
}

fn stash_file(league: &str) -> String {
    let safe: String = league
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    format!("stash-{safe}.json")
}

fn worker(inbox: &Receiver<Job>, out: &Sender<Reply>, wake: &(dyn Fn() + Send + Sync)) {
    let http = Client::shared();
    let mut site = Trade::default();
    for job in inbox {
        let replies = match (&http, job) {
            (Ok(c), Job::Dictionaries(lang)) => {
                site.lang = lang;
                vec![
                    Reply::Leagues(store::leagues(c, lang)),
                    Reply::Db(store::load_db(c, lang).map(Arc::new)),
                ]
            }
            (Ok(_), Job::Session(tok)) => {
                site.set_session(tok);
                vec![]
            }
            (_, Job::Logout(lang)) => {
                if let Some(tok) = site.take_session() {
                    auth::revoke_async(lang, tok);
                }
                vec![]
            }
            (Ok(c), Job::Search { id, league, body }) => {
                vec![Reply::Searched(id, site.price_check(c, &league, &body))]
            }
            (Ok(c), Job::Lots { league, account }) => {
                vec![Reply::Lots(site.account(c, &league, &account))]
            }
            (Err(e), Job::Search { id, .. }) => vec![Reply::Searched(id, Err(e.clone().into()))],
            (Err(e), _) => vec![Reply::Db(Err(e.clone()))],
        };
        for r in replies {
            if out.send(r).is_err() {
                return;
            }
        }
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Rarity;
    use crate::stash::Shot;

    fn test_app() -> App {
        let mut app = App::new(|| "2026-12-31".into(), || {});
        // Keep unit tests offline: block network fetches via busy flags.
        app.rates_busy = true;
        app.names_busy = true;
        app.cfg.league = "LeagueA".into();
        app.stash.league = "LeagueA".into();
        app
    }

    #[test]
    fn set_league_round_trip_clears_session_and_open_tab() {
        let mut app = test_app();
        app.open = Some(1);
        app.session.add_expense(10.0, "chaos", "map".into());
        app.stash.tabs.push(Counted {
            id: 1,
            kind: Kind::Currency,
            label: None,
            name: Some("Currency".into()),
            time: 100,
            piles: vec![Pile {
                ids: vec!["chaos".into()],
                count: 5,
                check: false,
                cells: 1,
            }],
        });
        app.session.counted(
            1,
            &Shot {
                time: 100,
                counts: vec![("chaos".into(), 5)],
            },
            None,
        );

        app.set_league("LeagueB".into());
        assert_eq!(app.cfg.league, "LeagueB");
        assert!(app.session.bases.is_empty());
        assert!(app.session.expenses.is_empty());
        assert!(app.open.is_none());

        // Switching back to LeagueA loads parked stash but still resets session.
        app.session.add_expense(3.0, "divine", "trial".into());
        app.set_league("LeagueA".into());
        assert_eq!(app.cfg.league, "LeagueA");
        assert_eq!(app.stash.tabs.len(), 1);
        assert_eq!(app.stash.tabs[0].display_name(), Some("Currency"));
        assert!(app.session.expenses.is_empty());
        assert!(app.session.bases.is_empty());
    }

    #[test]
    fn put_on_deduplicates_legacy_worn_item_across_paired_slots() {
        let mut app = test_app();
        let ring = Item {
            category: Some("accessory.ring"),
            rarity: Rarity::Rare,
            name: Some("Doom Band".into()),
            base: "Ruby Ring".into(),
            ..Item::default()
        };
        let mut legacy = Shown::new(&ring);
        legacy.summary = None;
        app.wardrobe.worn.insert("Ring1".into(), legacy);
        app.check = Some(Check {
            id: 1,
            item: ring,
            search: Search::new(&Item::default(), 90),
            look: Look::Idle,
            rate_id: None,
            added: false,
            advice: None,
            compare_place: None,
            add: false,
            inspect_only: false,
        });
        app.put_on("Ring2");
        assert!(!app.wardrobe.worn.contains_key("Ring1"));
        assert!(app.wardrobe.worn.contains_key("Ring2"));
        assert!(app.wardrobe.worn["Ring2"].summary.is_some());
    }

    #[test]
    fn set_language_and_expenses_update_app_state() {
        let mut app = test_app();
        app.cfg.lang = Lang::Ru;
        app.cfg.tablets.toggle_kind(
            "delirium".into(),
            "Плитка Делириума".into(),
            crate::tablets::Mark::Keep,
        );
        app.set_language(Lang::En);
        assert_eq!(app.cfg.lang, Lang::En);
        assert_eq!(app.cfg.tablets.kinds[0].text, "Delirium Precursor Tablet");

        app.expense_amount = 12.0;
        app.expense_currency = "chaos";
        app.expense_note = "  фрагмент  ".into();
        app.add_expense();
        assert_eq!(app.expense_amount, 0.0);
        assert_eq!(app.session.active_expenses().len(), 1);
        app.remove_expense(0);
        assert!(app.session.active_expenses().is_empty());
    }
}
