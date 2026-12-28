use std::{fmt, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Ctrl,
    Alt,
    Shift,
    Meta,
    Enter,
    Tab,
    Escape,
    Space,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// `F(1)` to `F(24)`.
    F(u8),
    /// A letter, digit or symbol key, in lower case.
    Char(char),
}

impl Key {
    pub const fn is_modifier(self) -> bool {
        matches!(self, Self::Ctrl | Self::Alt | Self::Shift | Self::Meta)
    }
}

/// Keys that are held together, for example `ctrl+shift+s`. Holds any number of
/// modifiers and exactly one other key, or a single modifier on its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Chord {
    /// Sorted and without repeats, so equal chords always compare equal.
    pub modifiers: Vec<Key>,
    pub key: Key,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a key combination")]
pub struct ParseChordError(pub String);

impl FromStr for Chord {
    type Err = ParseChordError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseChordError(s.to_owned());
        let lower = s.trim().to_lowercase();
        // "ctrl++" means the plus key itself.
        let (rest, plus) = match lower.strip_suffix("++") {
            Some(rest) => (rest, true),
            None if lower == "+" => ("", true),
            None => (lower.as_str(), false),
        };
        let mut keys = Vec::new();
        if !rest.is_empty() {
            for part in rest.split('+') {
                keys.push(parse_key(part.trim()).ok_or_else(err)?);
            }
        }
        if plus {
            keys.push(Key::Char('+'));
        }
        let key = keys.pop().ok_or_else(err)?;
        if !keys.iter().all(|k| k.is_modifier()) || (key.is_modifier() && !keys.is_empty()) {
            return Err(err());
        }
        keys.sort_unstable();
        keys.dedup();
        Ok(Self { modifiers: keys, key })
    }
}

fn parse_key(s: &str) -> Option<Key> {
    Some(match s {
        "ctrl" | "control" => Key::Ctrl,
        "alt" | "option" => Key::Alt,
        "shift" => Key::Shift,
        "win" | "meta" | "super" | "cmd" | "command" => Key::Meta,
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "space" | "spacebar" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "page up" | "pgup" => Key::PageUp,
        "pagedown" | "page down" | "pgdn" => Key::PageDown,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "plus" => Key::Char('+'),
        _ => {
            let mut chars = s.chars();
            match (chars.next()?, chars.as_str()) {
                (c, "") if !c.is_whitespace() && !c.is_control() => Key::Char(c),
                ('f', n) if !n.starts_with('0') => {
                    Key::F(n.parse().ok().filter(|n| (1..=24).contains(n))?)
                }
                _ => return None,
            }
        }
    })
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Char(c) => write!(f, "{}", c.to_uppercase()),
            Self::Meta => f.write_str(if cfg!(windows) { "Win" } else { "Meta" }),
            Self::Escape => f.write_str("Esc"),
            Self::PageUp => f.write_str("Page Up"),
            Self::PageDown => f.write_str("Page Down"),
            Self::F(n) => write!(f, "F{n}"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{m}+")?;
        }
        write!(f, "{}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_parse_in_any_order_and_case() {
        let a: Chord = "Ctrl+Shift+S".parse().unwrap();
        assert_eq!(a, "shift + control + s".parse().unwrap());
        assert_eq!(a.to_string(), "Ctrl+Shift+S");
        assert_eq!("ctrl++".parse::<Chord>().unwrap().key, Key::Char('+'));
        assert_eq!("+".parse::<Chord>().unwrap().key, Key::Char('+'));
        assert_eq!("f12".parse::<Chord>().unwrap().key, Key::F(12));
        assert_eq!("f".parse::<Chord>().unwrap().key, Key::Char('f'));
        assert_eq!("win".parse::<Chord>().unwrap().key, Key::Meta);
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in ["", "ctrl+", "a+b", "s+ctrl", "f0", "f25", "ctrl+shift", "hello", "ctrl++s"] {
            assert!(bad.parse::<Chord>().is_err(), "{bad:?} was accepted");
        }
    }
}
