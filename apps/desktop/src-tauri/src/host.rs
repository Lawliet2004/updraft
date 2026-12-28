//! Everything that depends on the operating system.

use std::{path::Path, sync::Arc};

use updraft_core::{Point, Rect};
use updraft_platform::{Capture, Chord, Desktop, InputGate, Signal};
#[cfg(target_os = "linux")]
use updraft_platform_linux::Linux;

type Watch = Box<dyn Fn(Chord, OnSignal) -> Result<Watcher, String> + Send + Sync>;

pub struct Host {
    pub desktop: Arc<dyn Desktop>,
    pub capture: Arc<dyn Capture>,
    pub gate: Arc<InputGate>,
    watch: Watch,
    #[cfg(target_os = "linux")]
    pub linux: Option<Linux>,
}

pub type OnSignal = Box<dyn Fn(Signal) + Send + Sync>;

/// Watches the mouse and the keyboard until it is dropped.
pub struct Watcher(#[allow(dead_code, reason = "only its drop matters")] Box<dyn Send + Sync>);

impl Host {
    /// `dir` is the folder for the app's own data.
    #[cfg(windows)]
    pub fn new(_dir: &Path) -> Result<Self, String> {
        use updraft_platform_windows::{
            InputWatcher, WindowsCapture, WindowsDesktop, WindowsInput,
        };
        Ok(Self {
            desktop: Arc::new(WindowsDesktop::new().map_err(|e| e.to_string())?),
            capture: Arc::new(WindowsCapture),
            gate: Arc::new(InputGate::new(Arc::new(WindowsInput))),
            watch: Box::new(|stop, on_signal| {
                InputWatcher::start(stop, on_signal)
                    .map(|w| Watcher(Box::new(w)))
                    .map_err(|e| e.to_string())
            }),
        })
    }

    #[cfg(target_os = "linux")]
    #[cfg_attr(feature = "demo", allow(dead_code, reason = "the demo has its own desktop"))]
    pub fn new(dir: &Path) -> Result<Self, String> {
        let linux = Linux::new(dir).map_err(|e| {
            tracing::warn!("this desktop cannot be controlled: {e}");
            "Updraft cannot control this desktop. On Linux it needs KDE Plasma in a Wayland \
             session so far. You can still sign in and change settings here."
        })?;
        let watching = linux.clone();
        Ok(Self {
            desktop: Arc::new(linux.clone()),
            capture: Arc::new(linux.clone()),
            gate: Arc::new(InputGate::new(Arc::new(linux.clone()))),
            watch: Box::new(move |stop, on_signal| {
                watching
                    .watch(stop, on_signal)
                    .map(|w| Watcher(Box::new(w)))
                    .map_err(|e| e.to_string())
            }),
            linux: Some(linux),
        })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn new(_dir: &Path) -> Result<Self, String> {
        Err("Updraft cannot control this system yet. You can sign in and change settings here."
            .into())
    }

    /// A desktop that exists only in memory.
    #[cfg(any(test, feature = "demo"))]
    pub fn fake(desktop: &updraft_platform_fake::FakeDesktop) -> Self {
        Self {
            desktop: Arc::new(desktop.clone()),
            capture: Arc::new(desktop.clone()),
            gate: Arc::new(InputGate::new(Arc::new(desktop.clone()))),
            watch: Box::new(|_, _| Ok(Watcher(Box::new(())))),
            #[cfg(target_os = "linux")]
            linux: None,
        }
    }

    /// The stop key and the take-over detection. No task runs without them.
    pub fn watch(&self, stop: Chord, on_signal: OnSignal) -> Result<Watcher, String> {
        (self.watch)(stop, on_signal)
    }

    /// Before a task. The system may ask the user, so this can take minutes.
    pub fn begin(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Some(linux) = &self.linux {
            return linux.allow().map_err(|e| e.to_string());
        }
        Ok(())
    }

    /// The system will ask the user before the next task.
    pub fn will_ask(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(linux) = &self.linux {
            return !linux.remembers();
        }
        false
    }

    /// After a task. Nothing can be controlled until the next one.
    pub fn end(&self) {
        #[cfg(target_os = "linux")]
        if let Some(linux) = &self.linux {
            linux.release();
        }
    }

    /// The window that the user works in. `None` while that is our bar.
    pub fn front(&self) -> Option<u64> {
        #[cfg(windows)]
        return updraft_platform_windows::front();
        #[cfg(target_os = "linux")]
        return self.linux.as_ref()?.front();
        #[cfg(not(any(windows, target_os = "linux")))]
        None
    }

    pub fn focus(&self, window: u64) -> bool {
        #[cfg(windows)]
        return updraft_platform_windows::focus(window);
        #[cfg(target_os = "linux")]
        return self.linux.as_ref().is_some_and(|l| l.focus(window));
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = window;
            false
        }
    }

    /// Only where the windows library does not know them.
    pub fn monitors(&self) -> Option<Vec<Rect>> {
        #[cfg(target_os = "linux")]
        return self.linux.as_ref().map(Linux::monitors);
        #[cfg(not(target_os = "linux"))]
        None
    }

    /// Only where the windows library does not know it.
    pub fn cursor(&self) -> Option<Point> {
        #[cfg(target_os = "linux")]
        return self.linux.as_ref().map(Linux::cursor);
        #[cfg(not(target_os = "linux"))]
        None
    }
}
