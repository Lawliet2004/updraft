//! Tier 0: short commands that need no model and no network. A phrase must match
//! completely. Anything else goes to a model, so a miss costs time but never
//! does the wrong thing.

use crate::action::{Action, Direction};

/// KDE and GNOME programs do not know Ctrl+Y.
const REDO: &str = if cfg!(target_os = "linux") { "ctrl+shift+z" } else { "ctrl+y" };

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalCommand {
    Stop,
    Resume,
    Run(Vec<Action>),
}

pub fn parse(input: &str) -> Option<LocalCommand> {
    let lower = input.trim().to_lowercase();
    let mut text = lower.trim_end_matches(['.', '!', '?', '।', ' ']);
    // Speech recognition writes "Okay, paste it, please."
    let edge = [',', ' '];
    for filler in ["please", "now", "ok", "okay"] {
        let rest = text.strip_prefix(filler).filter(|r| r.starts_with(edge));
        text = rest.unwrap_or(text).trim_start_matches(edge);
    }
    let text = text.strip_suffix("please").filter(|r| r.ends_with(edge)).unwrap_or(text);
    let text = text.trim_end_matches(edge);
    let key = |k: &str| Some(LocalCommand::Run(vec![Action::Key { keys: k.into() }]));
    match text {
        "stop" | "cancel" | "stop it" | "stop that" | "থামো" | "रुको" | "रुकिए" =>
        {
            return Some(LocalCommand::Stop);
        }
        "continue" | "resume" | "go on" | "keep going" => return Some(LocalCommand::Resume),
        "copy" | "copy that" | "copy this" | "copy it" => return key("ctrl+c"),
        "cut" | "cut that" | "cut this" => return key("ctrl+x"),
        "paste" | "paste that" | "paste it" | "paste here" => return key("ctrl+v"),
        "undo" | "undo that" => return key("ctrl+z"),
        "redo" | "redo that" => return key(REDO),
        "select all" | "select everything" => return key("ctrl+a"),
        "save" | "save it" | "save this" => return key("ctrl+s"),
        "new tab" | "open a new tab" => return key("ctrl+t"),
        "close tab" | "close this tab" | "close the tab" => return key("ctrl+w"),
        "next tab" => return key("ctrl+tab"),
        "previous tab" => return key("ctrl+shift+tab"),
        "go back" | "back" => return key("alt+left"),
        "go forward" | "forward" => return key("alt+right"),
        "refresh" | "reload" | "refresh the page" | "reload the page" => return key("f5"),
        "zoom in" => return key("ctrl+plus"),
        "zoom out" => return key("ctrl+-"),
        "page up" => return key("pageup"),
        "page down" => return key("pagedown"),
        "go to the top" | "scroll to the top" | "go to top" => return key("ctrl+home"),
        "go to the bottom" | "scroll to the bottom" | "go to bottom" => return key("ctrl+end"),
        "switch window" | "switch windows" | "next window" => return key("alt+tab"),
        "show desktop" | "show the desktop" => return key("win+d"),
        _ => {}
    }
    if let Some(rest) = text.strip_prefix("scroll ") {
        return scroll(rest);
    }
    if let Some(rest) = text.strip_prefix("press ").or(text.strip_prefix("hit ")) {
        return press(rest);
    }
    for verb in ["go to ", "visit ", "open "] {
        if let Some(rest) = text.strip_prefix(verb)
            // From the original text: the path of an address is case-sensitive.
            && let Some(at) = lower.rfind(rest)
            && let Some(url) = address(input.trim().get(at..at + rest.len()).unwrap_or(rest))
        {
            return Some(LocalCommand::Run(vec![Action::OpenUrl { url }]));
        }
    }
    let app = ["open ", "launch ", "start "].iter().find_map(|v| text.strip_prefix(v))?;
    is_app_name(app).then(|| LocalCommand::Run(vec![Action::OpenApp { name: app.into() }]))
}

fn scroll(rest: &str) -> Option<LocalCommand> {
    let mut words = rest.split_whitespace();
    let direction = match words.next()? {
        "up" => Direction::Up,
        "down" => Direction::Down,
        "left" => Direction::Left,
        "right" => Direction::Right,
        _ => return None,
    };
    let notches = match words.collect::<Vec<_>>()[..] {
        [] => 5,
        ["a", "bit"] | ["a", "little"] | ["slightly"] => 2,
        ["a", "lot"] | ["more"] => 12,
        [n] | [n, "times"] => n.parse().ok().filter(|n| (1..=50).contains(n))?,
        _ => return None,
    };
    Some(LocalCommand::Run(vec![Action::Scroll { target: None, direction, notches }]))
}

/// "press control shift s" and "press ctrl+shift+s".
fn press(rest: &str) -> Option<LocalCommand> {
    let rest = rest.strip_prefix("the ").unwrap_or(rest);
    let rest = rest.strip_suffix(" key").unwrap_or(rest);
    let joined = rest.replace(" plus ", "+").replace(" and ", "+");
    let candidates = [joined.clone(), joined.split_whitespace().collect::<Vec<_>>().join("+")];
    let keys = candidates.into_iter().find(|c| c.parse::<updraft_platform::Chord>().is_ok())?;
    Some(LocalCommand::Run(vec![Action::Key { keys }]))
}

/// Something that is clearly a web address: no spaces, and a dot in the host.
fn address(s: &str) -> Option<String> {
    let s = s.replace(" dot ", ".");
    if s.contains(char::is_whitespace) || !s.contains('.') || s.ends_with(".exe") {
        return None;
    }
    let full = if s.contains("://") { s } else { format!("https://{s}") };
    let url = url::Url::parse(&full).ok()?;
    let host_ok = url
        .host_str()?
        .rsplit('.')
        .next()
        .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(char::is_alphabetic));
    (matches!(url.scheme(), "http" | "https") && host_ok).then(|| url.to_string())
}

/// "notepad" or "google chrome", but not "the mail from Asha".
fn is_app_name(s: &str) -> bool {
    const NOT_A_NAME: &[&str] = &[
        "the", "a", "an", "my", "this", "that", "it", "from", "in", "on", "and", "with", "to",
        "for", "of", "new", "last", "first", "next", "file", "folder", "link", "tab", "window",
        "settings", "email", "mail", // Spoken corrections are for the model.
        "no", "wait", "actually", "sorry", "mean", "never", "not",
    ];
    let words: Vec<_> = s.split_whitespace().collect();
    (1..=3).contains(&words.len())
        && words.iter().all(|w| {
            !NOT_A_NAME.contains(w) && w.chars().all(|c| c.is_alphanumeric() || "+-.".contains(c))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(input: &str) -> Option<Action> {
        match parse(input)? {
            LocalCommand::Run(mut a) => a.pop(),
            _ => None,
        }
    }

    /// Part of the Milestone 1 gate: at least 20 commands work with no model.
    #[test]
    fn common_commands() {
        let key = |k: &str| Action::Key { keys: k.into() };
        for (input, want) in [
            ("Copy that.", "ctrl+c"),
            ("cut", "ctrl+x"),
            ("paste", "ctrl+v"),
            ("undo", "ctrl+z"),
            ("redo", REDO),
            ("Okay, paste it, please.", "ctrl+v"),
            ("Please copy", "ctrl+c"),
            ("select all", "ctrl+a"),
            ("save", "ctrl+s"),
            ("new tab", "ctrl+t"),
            ("close tab", "ctrl+w"),
            ("next tab", "ctrl+tab"),
            ("previous tab", "ctrl+shift+tab"),
            ("go back", "alt+left"),
            ("go forward", "alt+right"),
            ("refresh", "f5"),
            ("zoom in", "ctrl+plus"),
            ("zoom out", "ctrl+-"),
            ("page down", "pagedown"),
            ("page up", "pageup"),
            ("scroll to the top", "ctrl+home"),
            ("go to the bottom", "ctrl+end"),
            ("switch window", "alt+tab"),
            ("show desktop", "win+d"),
            ("Press Enter", "enter"),
            ("press control shift s", "control+shift+s"),
            ("hit the escape key", "escape"),
        ] {
            assert_eq!(one(input), Some(key(want)), "{input}");
            assert!(want.parse::<updraft_platform::Chord>().is_ok(), "{want}");
        }
        assert_eq!(parse("Stop!"), Some(LocalCommand::Stop));
        assert_eq!(parse("continue"), Some(LocalCommand::Resume));
        assert_eq!(one("open Notepad"), Some(Action::OpenApp { name: "notepad".into() }));
        assert_eq!(
            one("go to en.wikipedia.org/wiki/Glider"),
            Some(Action::OpenUrl { url: "https://en.wikipedia.org/wiki/Glider".into() })
        );
        let scroll = |direction, notches| Some(Action::Scroll { target: None, direction, notches });
        assert_eq!(one("scroll down"), scroll(Direction::Down, 5));
        assert_eq!(one("please scroll up a bit"), scroll(Direction::Up, 2));
        assert_eq!(one("scroll down 10 times"), scroll(Direction::Down, 10));
    }

    #[test]
    fn anything_unclear_goes_to_a_model() {
        for input in [
            "",
            "open the mail from Asha",
            "open my last file",
            "scroll to the comments",
            "press send",
            "press the blue button",
            "copy the table into Excel",
            "stop the music",
            "open settings",
            "go to the next page",
            "scroll down 500",
            "open file:///etc/passwd",
            "save as report",
            "please",
        ] {
            assert_eq!(parse(input), None, "{input}");
        }
    }
}
