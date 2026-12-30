use serde::{Deserialize, Serialize};

use crate::lang::Lang;
use crate::maps::Danger;
use crate::ninja::Unit;
use crate::tablets;

pub const ALT: u8 = 1;
pub const CTRL: u8 = 2;
pub const SHIFT: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub mods: u8,
    /// Windows virtual-key code: does not depend on the keyboard layout.
    pub key: u16,
}

impl Hotkey {
    const fn new(mods: u8, key: u8) -> Self {
        Self {
            mods,
            key: key as u16,
        }
    }

    pub fn label(self) -> String {
        let mut s = String::new();
        for (bit, name) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")] {
            if self.mods & bit != 0 {
                s += name;
            }
        }
        match self.key {
            k @ (0x30..=0x39 | 0x41..=0x5a) => s.push(k as u8 as char),
            k @ 0x70..=0x87 => s += &format!("F{}", k - 0x6f),
            0x20 => s += "Пробел",
            0x21 => s += "PageUp",
            0x22 => s += "PageDown",
            0x23 => s += "End",
            0x24 => s += "Home",
            0x2d => s += "Insert",
            0x2e => s += "Delete",
            0xc0 => s.push('~'),
            k => s += &format!("клавиша {k}"),
        }
        s
    }

    /// Plain letters would steal the key from the game and its chat.
    pub fn is_safe(self) -> bool {
        self.mods & (ALT | CTRL) != 0 || (0x70..=0x87).contains(&self.key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Price,
    Inspect,
    Snapshot,
    Add,
    Panel,
}

impl Slot {
    pub const ALL: [Self; 5] = [
        Self::Price,
        Self::Inspect,
        Self::Snapshot,
        Self::Add,
        Self::Panel,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Price => "Узнать цену предмета",
            Self::Inspect => "Проверить карту / плитку",
            Self::Snapshot => "Посчитать вкладку тайника",
            Self::Add => "Добавить предмет к стешу",
            Self::Panel => "Открыть или закрыть окно",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub league: String,
    /// Of the game; noticed by itself on the first item.
    pub lang: Lang,
    pub instant_only: bool,
    pub auto_search: bool,
    pub min_percent: u32,
    pub scale: f32,
    /// Where the player has put the window, in pixels of the screen. `None`
    /// is beside the inventory or the stash, whichever is under the mouse.
    pub place: Option<(i32, i32)>,
    pub account: String,
    pub auto_update: bool,
    /// The player allowed reading the game's own log.
    pub read_log: bool,
    /// The player allowed looking for trade requests in the chat.
    pub deals: bool,
    /// The player has said yes or no to that.
    pub deals_asked: bool,
    /// Where the small window with them has been put.
    pub deals_place: Option<(i32, i32)>,
    pub game_dir: String,
    /// In exalted orbs: cheaper things are not worth the trouble of selling.
    pub junk: f64,
    /// What sums are shown in.
    pub unit: Unit,
    /// An item has been checked at least once.
    pub tried: bool,
    /// The first steps are not to be shown any more.
    pub no_hints: bool,
    /// Waystone modifiers the player does not want to meet.
    pub dangers: Vec<Danger>,
    /// Player marks on Precursor Tablets (by kind and by modifier).
    pub tablets: tablets::Rules,
    pub price: Hotkey,
    pub inspect: Hotkey,
    pub snapshot: Hotkey,
    pub add: Hotkey,
    pub panel: Hotkey,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            league: String::new(),
            lang: Lang::default(),
            instant_only: true,
            auto_search: true,
            min_percent: 90,
            scale: 1.0,
            place: None,
            account: String::new(),
            auto_update: true,
            read_log: false,
            deals: false,
            deals_asked: false,
            deals_place: None,
            game_dir: String::new(),
            junk: 5.0,
            unit: Unit::Auto,
            tried: false,
            no_hints: false,
            dangers: vec![],
            tablets: tablets::Rules::default(),
            price: Hotkey::new(CTRL, b'D'),
            inspect: Hotkey::new(CTRL | ALT, b'D'),
            snapshot: Hotkey::new(CTRL | ALT, b'S'),
            add: Hotkey::new(CTRL | ALT, b'A'),
            panel: Hotkey::new(CTRL | ALT, b'O'),
        }
    }
}

impl Config {
    pub fn key(&self, s: Slot) -> Hotkey {
        match s {
            Slot::Price => self.price,
            Slot::Inspect => self.inspect,
            Slot::Snapshot => self.snapshot,
            Slot::Add => self.add,
            Slot::Panel => self.panel,
        }
    }

    pub fn set_key(&mut self, s: Slot, k: Hotkey) {
        match s {
            Slot::Price => self.price = k,
            Slot::Inspect => self.inspect = k,
            Slot::Snapshot => self.snapshot = k,
            Slot::Add => self.add = k,
            Slot::Panel => self.panel = k,
        }
    }

    pub fn status(&self) -> &'static str {
        if self.instant_only {
            "securable"
        } else {
            "available"
        }
    }
}
