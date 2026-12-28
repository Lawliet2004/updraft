//! The Linux backend, for KDE Plasma on Wayland. It uses only interfaces that a
//! normal program may use: the desktop portal for input and pictures (the user
//! allows it in a dialog), the accessibility bus for the content of windows,
//! and KWin's scripting for the windows themselves.
//! It builds to nothing on other systems.
#![cfg(target_os = "linux")]

mod bus;
mod cast;
mod clipboard;
mod idle;
mod keys;
mod kwin;
mod launch;
mod portal;
mod shortcuts;
mod tree;
mod watch;

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use updraft_core::{Point, Rect};
use updraft_platform::{
    CHROMIUM_LAG, Capture, CaptureArea, Chord, Clip, Desktop, Frame, InputEvent, InputSink,
    PlatformError, Signal, UiTree, WindowInfo,
};

pub use shortcuts::{Press, Shortcuts};
pub use watch::InputWatcher;

/// The identity that the portal shows to the user.
pub const APP_ID: &str = "io.github.lawliet2004.updraft";

/// One connection to the desktop, shared by everything that needs it.
#[derive(Clone)]
pub struct Linux(Arc<Inner>);

struct Inner {
    bus: bus::Bus,
    kwin: kwin::KWin,
    tree: tree::Reader,
    portal: portal::Portal,
    cast: Mutex<Option<cast::Cast>>,
    shortcuts: Shortcuts,
}

impl Linux {
    /// `dir` keeps the token with which the portal remembers the user's answer.
    /// Shows no dialog.
    pub fn new(dir: &Path) -> Result<Self, PlatformError> {
        let bus = bus::Bus::connect()?;
        let kwin = kwin::KWin::start(&bus)?;
        let tree = tree::Reader::start(&bus)?;
        let portal = portal::Portal::new(&bus, dir);
        let shortcuts = Shortcuts::new(&bus);
        Ok(Self(Arc::new(Inner { bus, kwin, tree, portal, cast: Mutex::default(), shortcuts })))
    }

    /// Asks for permission to control the desktop, unless it was given before.
    /// The dialog can be open for a long time, so this waits for minutes.
    pub fn allow(&self) -> Result<(), PlatformError> {
        self.0.portal.open(&self.0.bus, &self.0.kwin.screens())
    }

    /// Gives the permission back until the next task. KDE stops showing that
    /// the desktop is controlled.
    pub fn release(&self) {
        *self.cast() = None;
        self.0.portal.close(&self.0.bus);
    }

    /// Reports the stop key, Esc twice, and any sign of the user, until it is
    /// dropped.
    pub fn watch(
        &self,
        stop: Chord,
        on_signal: impl Fn(Signal) + Send + Sync + 'static,
    ) -> Result<InputWatcher, PlatformError> {
        InputWatcher::start(self, stop, Arc::new(on_signal))
    }

    /// Shortcuts that work in every window.
    pub fn shortcuts(&self) -> &Shortcuts {
        &self.0.shortcuts
    }

    /// The window with the keyboard. `None` if that is our bar.
    pub fn front(&self) -> Option<u64> {
        self.0.kwin.focused().filter(|w| !w.ours).map(|w| w.handle)
    }

    pub fn focus(&self, window: u64) -> bool {
        self.0.kwin.focus(&self.0.bus, window)
    }

    /// Gives the keyboard to our bar.
    pub fn focus_bar(&self) -> bool {
        self.0.kwin.focus_bar(&self.0.bus)
    }

    pub fn cursor(&self) -> Point {
        self.0.kwin.cursor()
    }

    /// In the units of the desktop, which are larger than pixels when the user
    /// scales the screen.
    pub fn monitors(&self) -> Vec<Rect> {
        self.0.kwin.screens()
    }

    /// The user has said yes before, so there will be no dialog.
    pub fn remembers(&self) -> bool {
        self.0.portal.remembers()
    }

    fn cast(&self) -> std::sync::MutexGuard<'_, Option<cast::Cast>> {
        self.0.cast.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl InputSink for Linux {
    fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
        self.send_all(std::slice::from_ref(event))
    }

    fn send_all(&self, events: &[InputEvent]) -> Result<(), PlatformError> {
        self.0.portal.send(&self.0.bus, events)
    }

    fn wait_turn(&self, events: &[InputEvent], open: &dyn Fn() -> bool) {
        self.0.portal.leave_a_gap(events, open);
    }

    fn lend_clipboard(&self, text: &str) -> Result<Option<Box<dyn Clip>>, PlatformError> {
        let front = self.0.kwin.active().ok_or(PlatformError::NoWindow)?;
        if !clipboard::is_chromium(front.pid) {
            return Ok(None);
        }
        Ok(Some(Box::new(clipboard::Loan::new(text)?)))
    }
}

impl Desktop for Linux {
    fn read_tree(&self, limit: Duration) -> Result<UiTree, PlatformError> {
        let windows = self.0.kwin.windows();
        let front = self.0.kwin.active().ok_or(PlatformError::NoWindow)?;
        self.0.tree.read(&self.0.bus, &front, &windows, limit)
    }

    fn position_lag(&self) -> Duration {
        let front = self.0.kwin.active();
        let late = front.is_some_and(|w| clipboard::is_chromium(w.pid));
        if late { CHROMIUM_LAG } else { Duration::ZERO }
    }

    fn active_window(&self) -> Result<WindowInfo, PlatformError> {
        self.0.kwin.active().map(|w| w.info()).ok_or(PlatformError::NoWindow)
    }

    fn visible_windows(&self) -> Result<Vec<WindowInfo>, PlatformError> {
        Ok(self.0.kwin.windows().iter().rev().map(kwin::Window::info).collect())
    }

    fn window_at(&self, point: Point) -> Result<WindowInfo, PlatformError> {
        self.0.kwin.at(point).map(|w| w.info()).ok_or(PlatformError::NoWindow)
    }

    fn change_count(&self) -> u64 {
        self.0.kwin.changes() + self.0.tree.changes()
    }

    fn open_app(&self, name: &str) -> Result<(), PlatformError> {
        launch::app(&self.0.bus, name)?;
        self.0.kwin.raise_next(&self.0.bus);
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        launch::url(url)?;
        self.0.kwin.raise_next(&self.0.bus);
        Ok(())
    }
}

impl Capture for Linux {
    fn capture(&self, area: CaptureArea) -> Result<Frame, PlatformError> {
        let area = match area {
            CaptureArea::Region(r) => Some(r),
            CaptureArea::ActiveWindow => {
                Some(self.0.kwin.active().ok_or(PlatformError::NoWindow)?.frame)
            }
            CaptureArea::FullDesktop => None,
        };
        let mut cast = self.cast();
        if cast.as_ref().is_none_or(|c| !c.fits(&self.0.portal.streams())) {
            let (fd, streams) = self.0.portal.video(&self.0.bus)?;
            *cast = Some(cast::Cast::start(fd, streams)?);
        }
        match &*cast {
            Some(cast) => cast.frame(area),
            None => Err(PlatformError::Unsupported("pictures of the screen")),
        }
    }
}
