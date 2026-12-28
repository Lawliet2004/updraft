//! Everything that depends on the operating system.

use std::sync::Arc;

use updraft_platform::{Capture, Chord, Desktop, InputGate, Signal};

pub struct Host {
    pub desktop: Arc<dyn Desktop>,
    pub capture: Arc<dyn Capture>,
    pub gate: Arc<InputGate>,
    watch: fn(Chord, OnSignal) -> Result<Watcher, String>,
}

pub type OnSignal = Box<dyn Fn(Signal) + Send>;

/// Watches the mouse and the keyboard until it is dropped.
pub struct Watcher(#[allow(dead_code, reason = "only its drop matters")] Box<dyn Send + Sync>);

impl Host {
    #[cfg(windows)]
    pub fn new() -> Result<Self, String> {
        use updraft_platform_windows::{
            InputWatcher, WindowsCapture, WindowsDesktop, WindowsInput,
        };
        Ok(Self {
            desktop: Arc::new(WindowsDesktop::new().map_err(|e| e.to_string())?),
            capture: Arc::new(WindowsCapture),
            gate: Arc::new(InputGate::new(Arc::new(WindowsInput))),
            watch: |stop, on_signal| {
                InputWatcher::start(stop, on_signal)
                    .map(|w| Watcher(Box::new(w)))
                    .map_err(|e| e.to_string())
            },
        })
    }

    #[cfg(not(windows))]
    #[cfg_attr(feature = "demo", allow(dead_code, reason = "the demo has its own desktop"))]
    pub fn new() -> Result<Self, String> {
        Err("Updraft can only control Windows so far. You can sign in and change settings here, \
             but it cannot run a task on this computer."
            .into())
    }

    /// A desktop that exists only in memory.
    #[cfg(any(test, feature = "demo"))]
    pub fn fake(desktop: &updraft_platform_fake::FakeDesktop) -> Self {
        Self {
            desktop: Arc::new(desktop.clone()),
            capture: Arc::new(desktop.clone()),
            gate: Arc::new(InputGate::new(Arc::new(desktop.clone()))),
            watch: |_, _| Ok(Watcher(Box::new(()))),
        }
    }

    /// The stop key and the take-over detection. No task runs without them.
    pub fn watch(&self, stop: Chord, on_signal: OnSignal) -> Result<Watcher, String> {
        (self.watch)(stop, on_signal)
    }
}

/// The window that the user worked in before our bar opened.
pub fn front_window() -> Option<u64> {
    #[cfg(windows)]
    return updraft_platform_windows::front();
    #[cfg(not(windows))]
    None
}

pub fn focus_window(window: u64) -> bool {
    #[cfg(windows)]
    return updraft_platform_windows::focus(window);
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}
