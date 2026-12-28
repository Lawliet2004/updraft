//! Decides from raw input whether the user wants the agent to stop or to let go.
//! It runs inside the operating system's input hook, so it never blocks.

use updraft_core::Point;

use crate::{Chord, Key};

/// A bumped desk moves the mouse a little. That is not a take-over.
const MOVE_LIMIT: f64 = 8.0;
/// Small moves add up only if they happen close together.
const MOVE_WINDOW_MS: u64 = 500;
const DOUBLE_ESC_MS: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawKind {
    KeyDown(Key),
    KeyUp(Key),
    MouseMove(Point),
    /// A button or the wheel.
    MouseAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawInput {
    pub kind: RawKind,
    pub at_ms: u64,
    /// The system marked it as made by software **and** it has our own tag.
    /// Input from other programs counts as the user.
    pub ours: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    StopEscTwice,
    StopKey,
    TookOver,
}

#[derive(Debug)]
pub struct UserDetector {
    stop: Chord,
    down: Vec<Key>,
    last_esc: Option<u64>,
    /// Where the current small movement started, and when.
    anchor: Option<(Point, u64)>,
}

impl UserDetector {
    pub fn new(stop: Chord) -> Self {
        Self { stop, down: Vec::new(), last_esc: None, anchor: None }
    }

    pub fn push(&mut self, input: RawInput) -> Option<Signal> {
        if input.ours {
            // The agent moved the pointer, so measure the user from there.
            if let RawKind::MouseMove(p) = input.kind {
                self.anchor = Some((p, input.at_ms));
            }
            return None;
        }
        match input.kind {
            RawKind::KeyDown(key) => {
                // Holding a key repeats it. Only the first one is a press.
                let repeat = self.down.contains(&key);
                if !repeat {
                    self.down.push(key);
                }
                if key == Key::Escape {
                    if repeat {
                        return None;
                    }
                    let twice = self
                        .last_esc
                        .is_some_and(|t| input.at_ms.saturating_sub(t) <= DOUBLE_ESC_MS);
                    self.last_esc = (!twice).then_some(input.at_ms);
                    return Some(if twice { Signal::StopEscTwice } else { Signal::TookOver });
                }
                self.last_esc = None;
                if key == self.stop.key && self.stop.modifiers.iter().all(|m| self.down.contains(m))
                {
                    return Some(Signal::StopKey);
                }
                // A modifier alone may be the start of our own shortcut.
                (!key.is_modifier()).then_some(Signal::TookOver)
            }
            RawKind::KeyUp(key) => {
                self.down.retain(|k| *k != key);
                None
            }
            RawKind::MouseAction => Some(Signal::TookOver),
            RawKind::MouseMove(p) => {
                match self.anchor {
                    Some((from, at)) if input.at_ms.saturating_sub(at) <= MOVE_WINDOW_MS => {
                        if from.distance(p) >= MOVE_LIMIT {
                            self.anchor = Some((p, input.at_ms));
                            return Some(Signal::TookOver);
                        }
                    }
                    // A new movement. If it jumped far at once, that counts too.
                    Some((from, _)) if from.distance(p) >= MOVE_LIMIT => {
                        self.anchor = Some((p, input.at_ms));
                        return Some(Signal::TookOver);
                    }
                    _ => self.anchor = Some((p, input.at_ms)),
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detector() -> UserDetector {
        UserDetector::new("ctrl+alt+backspace".parse().unwrap())
    }

    fn user(at_ms: u64, kind: RawKind) -> RawInput {
        RawInput { kind, at_ms, ours: false }
    }

    fn tap(d: &mut UserDetector, at: u64, key: Key) -> Option<Signal> {
        let signal = d.push(user(at, RawKind::KeyDown(key)));
        d.push(user(at + 20, RawKind::KeyUp(key)));
        signal
    }

    #[test]
    fn esc_twice_within_a_second_stops() {
        let mut d = detector();
        assert_eq!(tap(&mut d, 0, Key::Escape), Some(Signal::TookOver));
        assert_eq!(tap(&mut d, 1000, Key::Escape), Some(Signal::StopEscTwice));
        // The pair is used up, and a slow pair does not count.
        assert_eq!(tap(&mut d, 1100, Key::Escape), Some(Signal::TookOver));
        assert_eq!(tap(&mut d, 2101, Key::Escape), Some(Signal::TookOver));
        // Another key in between breaks the pair.
        tap(&mut d, 2200, Key::Char('a'));
        assert_eq!(tap(&mut d, 2300, Key::Escape), Some(Signal::TookOver));
    }

    #[test]
    fn holding_esc_is_one_press() {
        let mut d = detector();
        d.push(user(0, RawKind::KeyDown(Key::Escape)));
        for t in 1..20 {
            assert_eq!(d.push(user(t * 30, RawKind::KeyDown(Key::Escape))), None);
        }
    }

    #[test]
    fn the_stop_key_needs_every_modifier() {
        let mut d = detector();
        assert_eq!(d.push(user(0, RawKind::KeyDown(Key::Ctrl))), None);
        assert_eq!(tap(&mut d, 1, Key::Backspace), Some(Signal::TookOver));
        assert_eq!(d.push(user(30, RawKind::KeyDown(Key::Alt))), None);
        assert_eq!(tap(&mut d, 40, Key::Backspace), Some(Signal::StopKey));
    }

    #[test]
    fn a_bump_is_ignored_but_a_real_move_is_not() {
        let mut d = detector();
        let at = |x| RawKind::MouseMove(Point::new(x, 100));
        assert_eq!(d.push(user(0, at(100))), None);
        assert_eq!(d.push(user(10, at(104))), None);
        assert_eq!(d.push(user(20, at(101))), None);
        // Slow, tiny steps that do add up inside the window.
        assert_eq!(d.push(user(30, at(108))), Some(Signal::TookOver));
    }

    #[test]
    fn our_own_input_is_ignored_and_becomes_the_reference() {
        let mut d = detector();
        let ours = |at_ms, kind| RawInput { kind, at_ms, ours: true };
        let at = |x| RawKind::MouseMove(Point::new(x, 0));
        assert_eq!(d.push(user(0, at(0))), None);
        assert_eq!(d.push(ours(5, at(900))), None);
        assert_eq!(d.push(ours(6, RawKind::MouseAction)), None);
        assert_eq!(d.push(ours(7, RawKind::KeyDown(Key::Escape))), None);
        assert_eq!(d.push(user(9, at(903))), None, "a bump after the agent moved");
        assert_eq!(d.push(user(12, at(920))), Some(Signal::TookOver));
        // Another program's synthetic click is not ours.
        assert_eq!(d.push(user(20, RawKind::MouseAction)), Some(Signal::TookOver));
    }
}
