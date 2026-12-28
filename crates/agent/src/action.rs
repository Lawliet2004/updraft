use serde::Deserialize;
use updraft_core::ElementId;
use updraft_platform::{Button, Element};

/// One entry of `actions`, exactly as the model sends it. Unknown operations
/// and unknown fields are errors, so nothing is ever half understood.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Click { target: Target, button: Button, count: u8 },
    Hover { target: Target },
    Type { target: Option<Target>, text: String, replace: bool },
    Key { keys: String },
    Scroll { target: Option<Target>, direction: Direction, notches: i32 },
    Drag { from: Target, to: Target },
    OpenApp { name: String },
    OpenUrl { url: String },
    Wait { r#for: Condition, timeout_ms: u64 },
    Annotate { shape: Shape, target: Target, text: Option<String> },
    ClearAnnotations {},
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Target {
    Element { el: ElementId },
    Image { image: String, x: i32, y: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Circle,
    Box,
    Arrow,
    Highlight,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub kind: ConditionKind,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionKind {
    ElementAppears,
    ElementGone,
    WindowTitleContains,
    ValueEquals,
    ScreenChanges,
    None,
}

impl std::fmt::Display for Condition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let v = self.value.as_deref().unwrap_or_default();
        match self.kind {
            ConditionKind::ElementAppears => write!(f, "\"{v}\" appears"),
            ConditionKind::ElementGone => write!(f, "\"{v}\" is gone"),
            ConditionKind::WindowTitleContains => write!(f, "the window title contains \"{v}\""),
            ConditionKind::ValueEquals => write!(f, "a field contains exactly \"{v}\""),
            ConditionKind::ScreenChanges => f.write_str("the screen changes"),
            ConditionKind::None => f.write_str("nothing to check"),
        }
    }
}

impl Action {
    /// What the user sees. Made from the action and the element on the screen,
    /// never from the model's own words. `private` leaves out typed text.
    pub fn label(&self, target: Option<&Element>, private: bool) -> String {
        let on = |t: &Target| match (target, t) {
            (Some(e), _) if !e.name.trim().is_empty() => format!("\"{}\"", clip(&e.name, 50)),
            (Some(e), _) => format!("an unnamed {}", e.role.label()),
            (None, Target::Image { x, y, .. }) => format!("the image at {x}, {y}"),
            (None, Target::Element { el }) => el.to_string(),
        };
        match self {
            Self::Click { target, button, count } => {
                let verb = match (button, count) {
                    (Button::Right, _) => "Right-click",
                    (Button::Middle, _) => "Middle-click",
                    (Button::Left, 2) => "Double-click",
                    (Button::Left, 3) => "Triple-click",
                    (Button::Left, _) => "Click",
                };
                format!("{verb} {}", on(target))
            }
            Self::Hover { target } => format!("Point at {}", on(target)),
            Self::Type { text, target, .. } => {
                let place = target.as_ref().map(|t| format!(" in {}", on(t))).unwrap_or_default();
                if private {
                    format!("Type {} characters{place}", text.chars().count())
                } else {
                    format!("Type \"{}\"{place}", clip(text, 60))
                }
            }
            Self::Key { keys } => format!("Press {}", clip(keys, 30)),
            Self::Scroll { direction, notches, .. } => {
                format!("Scroll {} {notches}", format!("{direction:?}").to_lowercase())
            }
            Self::Drag { from, .. } => format!("Drag {}", on(from)),
            Self::OpenApp { name } => format!("Open {}", clip(name, 40)),
            Self::OpenUrl { url } => {
                // The address itself can hold private text.
                let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned));
                match (private, host) {
                    (true, host) => format!("Open {}", host.unwrap_or_else(|| "a web page".into())),
                    (false, _) => format!("Open {}", clip(url, 80)),
                }
            }
            Self::Wait { r#for, .. } if !private => format!("Wait until {}", r#for),
            Self::Wait { .. } => "Wait".into(),
            Self::Annotate { target, .. } => format!("Mark {}", on(target)),
            Self::ClearAnnotations {} => "Clear the marks".into(),
        }
    }

    /// Does it send input to another program, or only draw and wait?
    pub const fn op(&self) -> &'static str {
        match self {
            Self::Click { .. } => "click",
            Self::Type { .. } => "type",
            Self::Key { .. } => "key",
            Self::Scroll { .. } => "scroll",
            Self::Drag { .. } => "drag",
            Self::Hover { .. } => "hover",
            Self::OpenApp { .. } => "open_app",
            Self::OpenUrl { .. } => "open_url",
            Self::Wait { .. } => "wait",
            Self::Annotate { .. } => "annotate",
            Self::ClearAnnotations {} => "clear_annotations",
        }
    }

    /// Whether it moves what a window shows.
    pub fn scrolls(&self) -> bool {
        const KEYS: [&str; 5] = ["pageup", "pagedown", "home", "end", "space"];
        match self {
            Self::Scroll { .. } => true,
            Self::Key { keys } => keys.rsplit('+').next().is_some_and(|k| KEYS.contains(&k)),
            _ => false,
        }
    }

    pub fn sends_input(&self) -> bool {
        !matches!(self, Self::Wait { .. } | Self::Annotate { .. } | Self::ClearAnnotations {})
    }
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    let clean: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if clean.chars().count() <= max {
        return clean;
    }
    clean.chars().take(max.saturating_sub(1)).chain(['…']).collect()
}
