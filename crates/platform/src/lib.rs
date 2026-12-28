//! What the agent needs from an operating system, and the safety logic that is
//! the same on all of them. Backends live in their own crates.

mod desktop;
mod gate;
mod keys;
mod watch;

pub use desktop::{
    Button, CHROMIUM_LAG, Capture, CaptureArea, Clip, Desktop, Element, Frame, InputEvent,
    InputSink, PlatformError, Role, UiTree, WindowInfo,
};
pub use gate::{GateClosed, InputGate, Permit};
pub use keys::{Chord, Key, ParseChordError};
pub use watch::{RawInput, RawKind, Signal, UserDetector};
