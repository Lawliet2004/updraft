//! The Windows backend. It builds to nothing on other systems.
#![cfg(windows)]

mod capture;
mod hook;
mod input;
mod launch;
mod tree;
mod window;

use std::time::Duration;

use updraft_core::Point;
use updraft_platform::{
    CHROMIUM_LAG, Capture, CaptureArea, Desktop, Frame, PlatformError, UiTree, WindowInfo,
};
use windows::Win32::{
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    },
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
};

pub use hook::InputWatcher;
pub use input::WindowsInput;
pub use window::{focus, front};

/// Reads windows and starts apps.
pub struct WindowsDesktop {
    tree: tree::TreeReader,
    changes: hook::ChangeCounter,
}

impl WindowsDesktop {
    pub fn new() -> Result<Self, PlatformError> {
        // Fails when a manifest already chose a mode, which is fine.
        // SAFETY: no preconditions.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Ok(Self { tree: tree::TreeReader::new(), changes: hook::ChangeCounter::start()? })
    }
}

impl Desktop for WindowsDesktop {
    fn read_tree(&self, limit: Duration) -> Result<UiTree, PlatformError> {
        let window = window::foreground()?;
        self.tree.read(window, limit)
    }

    fn position_lag(&self) -> Duration {
        if window::is_chromium() { CHROMIUM_LAG } else { Duration::ZERO }
    }

    fn active_window(&self) -> Result<WindowInfo, PlatformError> {
        window::foreground()
    }

    fn visible_windows(&self) -> Result<Vec<WindowInfo>, PlatformError> {
        window::visible()
    }

    fn window_at(&self, point: Point) -> Result<WindowInfo, PlatformError> {
        window::at(point)
    }

    fn change_count(&self) -> u64 {
        self.changes.get()
    }

    fn open_app(&self, name: &str) -> Result<(), PlatformError> {
        launch::app(name)
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        launch::url(url)
    }
}

/// Bytes that this process uses right now. For the soak test.
pub fn memory_in_use() -> Option<usize> {
    let mut info = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(size_of_val(&info)).ok()?;
    // SAFETY: the structure is ours, and `size` is its real size.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, size) }
        .as_bool()
        .then_some(info.WorkingSetSize)
}

/// Takes pictures of the screen, without this program's own windows. Those must
/// be excluded with `SetWindowDisplayAffinity` when they are created.
pub struct WindowsCapture;

impl Capture for WindowsCapture {
    fn capture(&self, area: CaptureArea) -> Result<Frame, PlatformError> {
        let area = match area {
            CaptureArea::ActiveWindow => window::foreground()?.bounds,
            CaptureArea::FullDesktop => window::virtual_screen(),
            CaptureArea::Region(r) => r,
        };
        capture::grab(area)
    }
}

fn os(e: windows::core::Error) -> PlatformError {
    PlatformError::Os(e.to_string())
}

/// Checks on a real Windows desktop. Run them with
/// `cargo test -p updraft-platform-windows -- --ignored --test-threads=1`.
#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use updraft_platform::{InputEvent, InputSink, Signal};

    use super::*;

    #[test]
    #[ignore = "needs an interactive desktop"]
    fn reads_the_front_window_in_time() {
        let desktop = WindowsDesktop::new().unwrap();
        let mut times = Vec::new();
        for _ in 0..20 {
            let start = std::time::Instant::now();
            let tree = desktop.read_tree(Duration::from_millis(900)).unwrap();
            times.push(start.elapsed());
            assert!(!tree.window.app.is_empty());
        }
        times.sort_unstable();
        println!("snapshot p50 {:?}, p95 {:?}", times[9], times[18]);
    }

    #[test]
    #[ignore = "needs an interactive desktop"]
    fn a_picture_has_the_size_of_its_area() {
        let f = WindowsCapture.capture(CaptureArea::FullDesktop).unwrap();
        assert_eq!(f.rgb.len(), f.width as usize * f.height as usize * 3);
        assert!(f.rgb.iter().any(|b| *b != 0), "the picture is black");
    }

    #[test]
    #[ignore = "moves the mouse"]
    fn our_own_input_is_not_mistaken_for_the_user() {
        let signals = Arc::new(Mutex::new(Vec::<Signal>::new()));
        let log = signals.clone();
        let chord = "ctrl+alt+backspace".parse().unwrap();
        let _watcher = InputWatcher::start(chord, move |s| log.lock().unwrap().push(s)).unwrap();
        for x in [100, 400, 800] {
            WindowsInput.send(&InputEvent::Move(Point::new(x, 300))).unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(signals.lock().unwrap().is_empty(), "do not touch the mouse during this test");
    }
}
