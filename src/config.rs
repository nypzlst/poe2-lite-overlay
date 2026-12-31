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

    /// Plain letters would steal the key from the game and its chat, and
    /// system shortcuts like Ctrl+C/V/X or Alt+F4 must never be hijacked.
    pub fn is_safe(self) -> bool {
        let has_mod = self.mods & (ALT | CTRL) != 0;
        let is_fn = (0x70..=0x87).contains(&self.key);
        if !has_mod && !is_fn {
            return false;
        }
        let dangerous = (self.mods == CTRL && matches!(self.key, 0x43 | 0x56 | 0x58))
            || (self.mods == ALT && self.key == 0x73);
        !dangerous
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

    /// Clamps persisted numeric settings to valid ranges so a hand-edited or
    /// corrupted `config.json` cannot produce NaN/zero scales or broken filters.
    pub fn sanitized(mut self) -> Self {
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(0.75, 1.5)
        } else {
            1.0
        };
        self.min_percent = self.min_percent.min(100);
        if !self.junk.is_finite() || self.junk < 0.0 {
            self.junk = 5.0;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_safety_blocks_plain_keys_and_system_shortcuts() {
        assert!(Hotkey::new(CTRL, b'D').is_safe());
        assert!(Hotkey::new(0, 0x74 /* F5 */).is_safe());
        assert!(Hotkey::new(CTRL | ALT, b'C').is_safe());
        assert!(!Hotkey::new(0, b'D').is_safe());
        assert!(!Hotkey::new(SHIFT, b'D').is_safe());
        assert!(!Hotkey::new(CTRL, b'C').is_safe());
        assert!(!Hotkey::new(CTRL, b'V').is_safe());
        assert!(!Hotkey::new(CTRL, b'X').is_safe());
        assert!(!Hotkey::new(ALT, 0x73 /* F4 */).is_safe());
    }

    #[test]
    fn config_sanitizes_scale_and_numeric_bounds() {
        let cfg = Config {
            scale: f32::NAN,
            min_percent: 250,
            junk: -10.0,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(cfg.scale, 1.0);
        assert_eq!(cfg.min_percent, 100);
        assert_eq!(cfg.junk, 5.0);

        let tiny = Config {
            scale: 0.1,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(tiny.scale, 0.75);
    }
}
