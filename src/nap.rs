//! The small window sleeps: the mouse goes through it into the game. It wakes
//! up when the mouse has rested on a button, and falls asleep once it is left.

use std::time::{Duration, Instant};

use egui::{Pos2, Rect};

/// Long enough not to happen by accident in a fight.
const REST: Duration = Duration::from_secs(2);
/// The mouse may slip off the edge for a moment.
const LEAVE: Duration = Duration::from_millis(400);

pub struct Nap {
    pub awake: bool,
    /// How much of the waiting is over, from 0 to 1.
    pub rest: f32,
    /// Where the buttons are, in points of the window.
    pub spots: Vec<Rect>,
    /// The visible part of the window.
    pub area: Rect,
    since: Option<Instant>,
    left: Option<Instant>,
}

impl Default for Nap {
    fn default() -> Self {
        Self {
            awake: false,
            rest: 0.0,
            spots: vec![],
            area: Rect::NOTHING,
            since: None,
            left: None,
        }
    }
}

impl Nap {
    /// Where the mouse is now and whether one of its buttons is held. True if
    /// the window has to look different.
    pub fn mouse(&mut self, at: Pos2, held: bool, now: Instant) -> bool {
        if self.awake {
            // Nobody lets go of the window in the middle of dragging it.
            if held || self.area.expand(6.0).contains(at) {
                self.left = None;
                return false;
            }
            let left = *self.left.get_or_insert(now);
            if now.duration_since(left) < LEAVE {
                return false;
            }
            self.sleep();
            return true;
        }
        // Whoever clicks here is playing, not waiting.
        if held || !self.spots.iter().any(|s| s.contains(at)) {
            self.since = None;
            return std::mem::take(&mut self.rest) > 0.0;
        }
        let since = *self.since.get_or_insert(now);
        self.rest = (now.duration_since(since).as_secs_f32() / REST.as_secs_f32()).min(1.0);
        if self.rest >= 1.0 {
            self.awake = true;
            self.rest = 0.0;
            self.since = None;
        }
        true
    }

    pub fn sleep(&mut self) {
        self.awake = false;
        self.rest = 0.0;
        self.since = None;
        self.left = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn wakes_up_only_for_a_patient_mouse() {
        let mut n = Nap {
            spots: vec![Rect::from_min_max(pos2(10.0, 50.0), pos2(80.0, 70.0))],
            area: Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 80.0)),
            ..Nap::default()
        };
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (button, text, game) = (pos2(20.0, 60.0), pos2(20.0, 20.0), pos2(20.0, 300.0));

        // Over the text nothing happens however long it takes.
        assert!(!n.mouse(text, false, at(0)) && !n.mouse(text, false, at(9000)));
        // Passing by a button is not enough, and a click starts it all over.
        n.mouse(button, false, at(10_000));
        assert!(n.mouse(button, false, at(11_900)) && n.rest > 0.9 && !n.awake);
        assert!(n.mouse(button, true, at(11_950)) && n.rest == 0.0);
        n.mouse(button, false, at(12_000));
        n.mouse(button, false, at(13_900));
        assert!(!n.awake);
        assert!(n.mouse(button, false, at(14_000)) && n.awake);

        // Awake as long as the mouse is on it or drags it.
        assert!(!n.mouse(text, false, at(30_000)) && n.awake);
        assert!(!n.mouse(game, true, at(40_000)) && !n.mouse(game, true, at(50_000)));
        assert!(!n.mouse(game, false, at(50_100)) && n.awake);
        assert!(!n.mouse(text, false, at(50_200)));
        assert!(!n.mouse(game, false, at(51_000)));
        assert!(n.mouse(game, false, at(51_400)) && !n.awake);
        assert!(!n.mouse(button, false, at(51_500)) || n.rest < 0.1);
    }
}
