use std::time::Duration;

use serde::{Deserialize, Serialize};
use updraft_core::{Point, Rect};

use crate::Key;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    /// The app did not answer in time. Its UI thread may be stuck.
    #[error("{app} is not responding")]
    AppHung { app: String },
    /// A normal process cannot see into or control this window.
    #[error("{app} runs as administrator, so only you can use it")]
    Elevated { app: String },
    /// The lock screen or a permission prompt is showing.
    #[error("the computer is showing a secure screen that only you can use")]
    SecureDesktop,
    #[error("no window is open in front")]
    NoWindow,
    #[error("could not find {0:?}")]
    NotFound(String),
    #[error("this system cannot do that: {0}")]
    Unsupported(&'static str),
    #[error("{0}")]
    Os(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Button,
    CheckBox,
    ComboBox,
    Edit,
    Document,
    /// Text typed here can run as a command, also in a panel of an editor.
    Terminal,
    Link,
    ListItem,
    MenuItem,
    RadioButton,
    Slider,
    Tab,
    TreeItem,
    Cell,
    Image,
    Text,
    Progress,
    Group,
    Other,
}

impl Role {
    /// Something a person would click or type into.
    pub const fn is_interactive(self) -> bool {
        !matches!(self, Self::Image | Self::Text | Self::Progress | Self::Group | Self::Other)
    }

    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Edit | Self::Document | Self::Terminal | Self::ComboBox)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::CheckBox => "checkbox",
            Self::ComboBox => "combobox",
            Self::Edit => "edit",
            Self::Document => "document",
            Self::Terminal => "terminal",
            Self::Link => "link",
            Self::ListItem => "listitem",
            Self::MenuItem => "menuitem",
            Self::RadioButton => "radio",
            Self::Slider => "slider",
            Self::Tab => "tab",
            Self::TreeItem => "treeitem",
            Self::Cell => "cell",
            Self::Image => "image",
            Self::Text => "text",
            Self::Progress => "progress",
            Self::Group => "group",
            Self::Other => "element",
        }
    }
}

/// One node of the accessibility tree, already copied out of the other process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The same element keeps the same key between reads.
    pub key: String,
    pub role: Role,
    pub name: String,
    /// Backends must leave this `None` for password fields, without reading it.
    pub value: Option<String>,
    pub bounds: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub password: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WindowInfo {
    pub handle: u64,
    pub title: String,
    /// Lower-case executable name, for example `olk.exe`.
    pub app: String,
    pub bounds: Rect,
    /// Belongs to this program. The agent may never touch it.
    pub ours: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTree {
    pub window: WindowInfo,
    pub elements: Vec<Element>,
    /// The page address, when the window is a browser that shows one.
    pub url: Option<String>,
    /// The time limit cut the read short, so elements may be missing.
    pub partial: bool,
}

impl UiTree {
    /// The element that gets the keys. A page can have the focus together with
    /// one of its fields, and then the field is meant.
    pub fn focused(&self) -> Option<&Element> {
        let mut all = self.elements.iter().filter(|e| e.focused);
        let first = all.next()?;
        if first.role != Role::Document {
            return Some(first);
        }
        Some(all.find(|e| e.role != Role::Document).unwrap_or(first))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// The smallest unit of input. A click is a move, a press and a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Move(Point),
    Press(Button),
    Release(Button),
    /// Positive is up or right.
    Scroll {
        dx: i32,
        dy: i32,
    },
    KeyDown(Key),
    KeyUp(Key),
    /// Types one character without using the keyboard layout.
    Char(char),
}

/// Sends input that this program's own hooks can recognise.
pub trait InputSink: Send + Sync {
    fn send(&self, event: &InputEvent) -> Result<(), PlatformError>;

    /// Sends events that belong together, such as a shortcut. A system that can
    /// take them in one piece should: then nothing the user presses gets in
    /// between, and no key stays down if this program dies at that moment.
    fn send_all(&self, events: &[InputEvent]) -> Result<(), PlatformError> {
        events.iter().try_for_each(|e| self.send(e))
    }

    /// Runs before `send_all`, while the user can still stop it. A system that
    /// has to listen for the user in between waits here, until `open` is false.
    fn wait_turn(&self, _events: &[InputEvent], _open: &dyn Fn() -> bool) {}

    /// Makes Ctrl+V paste this text, if the program in front cannot take it as
    /// keys. `None` means that it can.
    fn lend_clipboard(&self, _text: &str) -> Result<Option<Box<dyn Clip>>, PlatformError> {
        Ok(None)
    }
}

/// Text in the clipboard. What the user had copied is back once this is dropped.
pub trait Clip {
    /// Waits until a program has fetched the text. False if none did.
    fn taken(&self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureArea {
    ActiveWindow,
    FullDesktop,
    Region(Rect),
}

/// Tightly packed RGB pixels. Never written to disk.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    /// Where on the desktop the picture was taken.
    pub area: Rect,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{} at {:?})", self.width, self.height, self.area)
    }
}

pub trait Capture: Send + Sync {
    /// Never contains this program's own windows.
    fn capture(&self, area: CaptureArea) -> Result<Frame, PlatformError>;
}

/// Chrome, and every program built on it, tells about the first movement at once
/// and about the next ones only half a second later. Until then its elements
/// seem to be where they were in the middle of the movement.
pub const CHROMIUM_LAG: Duration = Duration::from_millis(560);

/// Reads and controls windows. Calls may block, so run them off the UI thread.
pub trait Desktop: Send + Sync {
    /// Gives up after `limit` and returns what it has, marked as partial.
    fn read_tree(&self, limit: Duration) -> Result<UiTree, PlatformError>;

    fn active_window(&self) -> Result<WindowInfo, PlatformError>;

    /// How long the positions from `read_tree` can be out of date after something
    /// moved in the app in front. See [`CHROMIUM_LAG`].
    fn position_lag(&self) -> Duration {
        Duration::ZERO
    }

    /// Every visible window, front first. Used to black out private ones.
    fn visible_windows(&self) -> Result<Vec<WindowInfo>, PlatformError>;

    /// The top window at a point, for refusing clicks on our own windows.
    fn window_at(&self, point: Point) -> Result<WindowInfo, PlatformError>;

    /// Goes up every time any UI changes. Cheap enough to poll.
    fn change_count(&self) -> u64;

    fn open_app(&self, name: &str) -> Result<(), PlatformError>;

    /// The caller has already checked that this is an `http` or `https` address.
    fn open_url(&self, url: &str) -> Result<(), PlatformError>;
}
