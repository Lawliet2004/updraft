//! Spoken corrections: "Click A, no wait, click B" means "click B".

/// What to do with an utterance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meaning {
    Do(String),
    /// The user took it back, or stopped in the middle of a correction.
    Nothing,
}

/// Words that begin a correction, longest first.
const TURNS: &[&[&str]] = &[
    &["no", "wait", "actually"],
    &["scratch", "that"],
    &["hold", "on"],
    &["hang", "on"],
    &["no", "wait"],
    // What "no wait" is often heard as. Harmless: a command has to follow.
    &["no", "way"],
    &["no", "weight"],
    &["wait", "no"],
    &["no", "sorry"],
    &["sorry", "no"],
    &["no", "actually"],
    &["oh", "wait"],
    &["i", "mean"],
    &["no", "no"],
    &["actually"],
    &["sorry"],
    &["wait"],
    &["no"],
];

const TAKEN_BACK: &[&str] = &[
    "never mind",
    "nevermind",
    "forget it",
    "forget that",
    "don't",
    "dont",
    "do not",
    "don't do it",
    "don't do that",
    "stop",
    "cancel",
    "cancel that",
    "nothing",
];

/// Commands that can stand on their own.
const COMMANDS: &[&str] = &[
    "click", "press", "open", "close", "scroll", "go", "select", "switch", "launch", "start",
    "show", "hide", "find", "search", "type", "write", "delete", "save", "copy", "paste", "undo",
    "move", "drag", "play", "pause", "check", "uncheck", "choose", "pick", "tap", "hit", "double",
    "right", "minimize", "maximize",
];

/// After these, the words may be meant literally: "type no wait".
const LITERAL: &[&str] = &[
    "type", "write", "say", "reply", "tell", "send", "search", "dictate", "enter", "ask", "answer",
    "message", "email", "find", "add",
];

struct Word<'a> {
    text: &'a str,
    plain: String,
}

fn words(text: &str) -> Vec<Word<'_>> {
    text.split_whitespace()
        .map(|text| Word {
            text,
            plain: text
                .trim_matches(|c: char| !c.is_alphanumeric())
                .replace('\u{2019}', "'")
                .to_lowercase(),
        })
        .collect()
}

fn turn_at(words: &[Word]) -> Option<usize> {
    TURNS
        .iter()
        .find(|t| words.len() >= t.len() && t.iter().zip(words).all(|(t, w)| *t == w.plain))
        .map(|t| t.len())
}

fn join(words: &[Word]) -> String {
    words.iter().map(|w| w.text).collect::<Vec<_>>().join(" ")
}

/// Works out what the user wants in the end. If that is not completely clear,
/// all the words are kept: the model understands corrections too, while nothing
/// that runs without a model may guess (see [`is_corrected`]).
pub fn resolve(text: &str) -> Meaning {
    let all = words(text);
    let mut rest = &all[..];
    loop {
        // Never look for a correction inside words that may be meant literally.
        let first = rest.iter().find(|w| w.plain != "please").map(|w| w.plain.as_str());
        if first.is_none_or(|w| LITERAL.contains(&w)) {
            break;
        }
        let Some((at, len)) = (0..rest.len()).find_map(|i| turn_at(&rest[i..]).map(|n| (i, n)))
        else {
            break;
        };
        let after = &rest[at + len..];
        // "no wait, no, ..." is one turn, not two.
        let after = &after
            [(0..after.len()).find(|i| turn_at(&after[*i..]).is_none()).unwrap_or(after.len())..];
        let said = after.iter().map(|w| w.plain.as_str()).collect::<Vec<_>>().join(" ");
        if after.is_empty() || TAKEN_BACK.contains(&said.as_str()) {
            return Meaning::Nothing;
        }
        if !COMMANDS.contains(&after[0].plain.as_str()) {
            break;
        }
        rest = after;
    }
    let said = rest.iter().map(|w| w.plain.as_str()).collect::<Vec<_>>().join(" ");
    let taken_back = ["never mind", "nevermind", "forget it", "scratch that"].iter().any(|t| {
        said == *t
            || (said.ends_with(&format!(" {t}")) && !LITERAL.contains(&rest[0].plain.as_str()))
    });
    if rest.is_empty() || taken_back { Meaning::Nothing } else { Meaning::Do(join(rest)) }
}

/// The words still hold a correction that [`resolve`] left to the model.
pub fn is_corrected(text: &str) -> bool {
    let all = words(text);
    (0..all.len()).any(|i| turn_at(&all[i..]).is_some())
}

/// The first words of someone who is speaking while a task runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    Stop,
    /// A correction begins. Nothing more should happen until it is clear.
    Wait,
}

pub fn interruption(partial: &str) -> Option<Interruption> {
    let all = words(partial);
    let first = all.first()?.plain.as_str();
    if matches!(first, "stop" | "cancel" | "থামো" | "থামুন" | "रुको" | "रुकिए")
    {
        return Some(Interruption::Stop);
    }
    let native = matches!(first, "না" | "দাঁড়াও" | "नहीं" | "ठहरो");
    (native || turn_at(&all).is_some()).then_some(Interruption::Wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str) -> String {
        match resolve(text) {
            Meaning::Do(t) => t,
            Meaning::Nothing => "-".into(),
        }
    }

    #[test]
    fn the_last_command_counts() {
        for (said, want) in [
            ("Click A, no wait, click B.", "click B."),
            ("click a no wait click b", "click b"),
            ("Click A. No, wait. Click B.", "Click B."),
            ("Click A, actually click B, no, click C", "click C"),
            ("Click A no no no click B", "click B"),
            ("Open Chrome, sorry, open Firefox", "open Firefox"),
            ("click save i mean press escape", "press escape"),
            ("okay, no way, click B.", "click B."),
            ("open the mail from Asha", "open the mail from Asha"),
        ] {
            assert_eq!(done(said), want, "{said}");
        }
    }

    #[test]
    fn an_unfinished_correction_does_nothing() {
        for said in [
            "Click A, no wait",
            "click delete, no, don't",
            "click send never mind",
            "Never mind.",
            "click A, wait, stop",
            "open chrome no cancel that",
            "",
            "no",
            "Delete it, scratch that",
        ] {
            assert_eq!(resolve(said), Meaning::Nothing, "{said}");
        }
    }

    #[test]
    fn words_that_are_meant_literally_stay() {
        for said in [
            "type no wait",
            "Reply to Asha: no, actually Friday works",
            "search for sorry seems to be",
            "please write actually click here",
            "tell him never mind",
        ] {
            assert_eq!(done(said), said, "{said}");
        }
    }

    #[test]
    fn unclear_corrections_go_to_the_model_whole() {
        let said = "open chrome, no wait, firefox";
        assert_eq!(done(said), said);
        assert!(is_corrected(said));
        assert!(!is_corrected("open the notes app"));
    }

    #[test]
    fn notices_an_interruption_from_the_first_words() {
        assert_eq!(interruption("Stop"), Some(Interruption::Stop));
        assert_eq!(interruption("No, the other"), Some(Interruption::Wait));
        assert_eq!(interruption("hold on"), Some(Interruption::Wait));
        assert_eq!(interruption("थामो"), None);
        assert_eq!(interruption("रुको"), Some(Interruption::Stop));
        for fine in ["also add Ravi", "nobody", "nothing else", "notes", "", "hold"] {
            assert_eq!(interruption(fine), None, "{fine}");
        }
    }
}
