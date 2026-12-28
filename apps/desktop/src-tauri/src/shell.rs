//! The windows: the bar, one see-through overlay per monitor, and settings.

use std::sync::{Mutex, PoisonError};

use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, webview::NewWindowResponse,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use updraft_core::{Rect, StopSource};

use crate::{App, host, marks::Mark};

pub const BAR: &str = "bar";
pub const SETTINGS: &str = "settings";
const BAR_WIDTH: f64 = 640.0;
const BAR_HEIGHT: f64 = 72.0;
/// Size of the close button on a mark, before scaling.
const CLOSE: f64 = 28.0;

/// The window that gets the focus back, and what the overlays cover.
#[derive(Default)]
pub struct Shell {
    previous: Mutex<Option<u64>>,
    monitors: Mutex<Vec<(PhysicalPosition<i32>, tauri::PhysicalSize<u32>)>>,
    marks: Mutex<Vec<Mark>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Our pages are the only ones that our windows may ever show.
fn is_our_page(url: &Url) -> bool {
    let page = (url.scheme(), url.host_str());
    matches!(page, ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost")))
        || (cfg!(debug_assertions) && page == ("http", Some("localhost")))
}

fn builder<'a>(app: &'a AppHandle, label: &str) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Updraft")
        .visible(false)
        // Nothing of ours may show up in a picture for the model.
        .content_protected(true)
        .on_navigation(is_our_page)
        .on_new_window(|_, _| NewWindowResponse::Deny)
}

fn floating<'a>(
    app: &'a AppHandle,
    label: &str,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    builder(app, label)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focused(false)
        .focusable(false)
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    floating(app, BAR).inner_size(BAR_WIDTH, BAR_HEIGHT).build()?;
    cover_monitors(app)
}

fn bar(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(BAR)
}

/// Logs instead of failing: a window call that fails must never stop the agent
/// from being stopped.
fn check<T>(what: &str, result: tauri::Result<T>) -> Option<T> {
    result.map_err(|e| tracing::warn!("{what}: {e}")).ok()
}

// ---- Bar ------------------------------------------------------------------

/// Shows the bar and puts the cursor into it.
pub fn open_bar(app: &AppHandle) {
    let Some(bar) = bar(app) else { return };
    if check("bar", bar.is_visible()) != Some(true) {
        place_bar(app, &bar);
    }
    check("bar", bar.show());
    focus_bar(app);
    let service = app.state::<App>().service.clone();
    tauri::async_runtime::spawn(async move { service.warm_up().await });
}

/// Shows the bar without taking the focus away from the user's app.
pub fn show_bar(app: &AppHandle) {
    if let Some(bar) = bar(app)
        && check("bar", bar.is_visible()) == Some(false)
    {
        place_bar(app, &bar);
        check("bar", bar.show());
    }
}

pub fn focus_bar(app: &AppHandle) {
    let Some(bar) = bar(app) else { return };
    if let Some(window) = host::front_window() {
        *locked(&app.state::<App>().shell.previous) = Some(window);
    }
    check("bar focus", bar.set_focusable(true));
    check("bar focus", bar.set_focus());
    check("bar focus", bar.emit_to(BAR, "focus-input", ()));
}

pub fn hide_bar(app: &AppHandle) {
    if let Some(bar) = bar(app) {
        give_focus_back(app);
        check("bar", bar.hide());
    }
}

/// The agent works in the window with the focus, so that must be the user's
/// app and not our bar.
pub fn give_focus_back(app: &AppHandle) {
    let Some(bar) = bar(app) else { return };
    check("bar focus", bar.set_focusable(false));
    if let Some(window) = locked(&app.state::<App>().shell.previous).take()
        && host::front_window().is_none()
        && !host::focus_window(window)
    {
        tracing::info!("the previous window could not get the focus back");
    }
}

fn place_bar(app: &AppHandle, bar: &WebviewWindow) {
    let settings = app.state::<App>().service.settings().overlay;
    if let Some((x, y)) = settings.position
        && check("monitors", app.available_monitors())
            .is_some_and(|all| all.iter().any(|m| on_monitor(m, x + 40, y + 20)))
    {
        check("bar position", bar.set_position(PhysicalPosition::new(x, y)));
        return;
    }
    let monitor = check("cursor", app.cursor_position())
        .and_then(|p| check("monitor", app.monitor_from_point(p.x, p.y)).flatten())
        .or_else(|| check("monitor", app.primary_monitor()).flatten());
    if let (Some(m), Some(size)) = (monitor, check("bar size", bar.outer_size())) {
        let free = i32::try_from(m.size().width.saturating_sub(size.width)).unwrap_or(0);
        let gap = 16.0 * m.scale_factor();
        #[expect(clippy::cast_possible_truncation, reason = "a small number of pixels")]
        let y = m.work_area().position.y + gap as i32;
        let x = m.position().x + free / 2;
        check("bar position", bar.set_position(PhysicalPosition::new(x, y)));
    }
}

fn on_monitor(m: &Monitor, x: i32, y: i32) -> bool {
    let (p, s) = (m.position(), m.size());
    let inside = |v: i32, start: i32, len: u32| {
        i64::from(v) >= i64::from(start) && i64::from(v) < i64::from(start) + i64::from(len)
    };
    inside(x, p.x, s.width) && inside(y, p.y, s.height)
}

/// The page knows how tall it is.
pub fn resize_bar(app: &AppHandle, height: f64) {
    let scale = f64::from(app.state::<App>().service.settings().overlay.scale);
    if let Some(bar) = bar(app) {
        tracing::debug!("the bar is {height} high");
        let size = tauri::LogicalSize::new(BAR_WIDTH * scale, height.clamp(40.0, 900.0));
        check("bar size", bar.set_size(size));
    }
}

/// The place where the user left the bar, if it was moved.
pub fn bar_position(app: &AppHandle) -> Option<(i32, i32)> {
    check("bar position", bar(app)?.outer_position()).map(|p| (p.x, p.y))
}

// ---- Settings -------------------------------------------------------------

pub fn open_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(SETTINGS) {
        check("settings", window.show());
        check("settings", window.set_focus());
        return;
    }
    let made = builder(app, SETTINGS)
        .title("Updraft settings")
        .inner_size(860.0, 680.0)
        .min_inner_size(560.0, 480.0)
        .center()
        .visible(true)
        .build();
    check("settings", made);
}

// ---- Overlays -------------------------------------------------------------

/// One overlay per monitor, because each can have its own scale. Does nothing
/// if the monitors are the same as before.
pub fn cover_monitors(app: &AppHandle) -> tauri::Result<()> {
    if app.state::<App>().service.host.is_err() {
        return Ok(());
    }
    let monitors = app.available_monitors()?;
    let now: Vec<_> = monitors.iter().map(|m| (*m.position(), *m.size())).collect();
    let state = app.state::<App>();
    let shell = &state.shell;
    if *locked(&shell.monitors) == now {
        return Ok(());
    }
    for (label, window) in app.webview_windows() {
        let index = label.strip_prefix("overlay-").and_then(|n| n.parse::<usize>().ok());
        if index.is_some_and(|i| i >= now.len()) {
            window.close()?;
        }
    }
    for (i, (position, size)) in now.iter().enumerate() {
        let label = format!("overlay-{i}");
        let window = match app.get_webview_window(&label) {
            Some(window) => window,
            None => floating(app, &label).build()?,
        };
        window.set_position(*position)?;
        window.set_size(*size)?;
        if cfg!(target_os = "linux") {
            // GTK has no window to change before it is shown, and tao panics.
            window.show()?;
            window.set_ignore_cursor_events(true)?;
        } else {
            // Never on the screen while it could still catch a click.
            window.set_ignore_cursor_events(true)?;
            window.show()?;
        }
    }
    *locked(&shell.monitors) = now;
    Ok(())
}

pub fn show_marks(app: &AppHandle, marks: &[Mark]) {
    check("marks", app.emit("marks", marks));
    let state = app.state::<App>();
    let mut current = locked(&state.shell.marks);
    let start_watching = current.is_empty() && !marks.is_empty();
    *current = marks.to_vec();
    drop(current);
    if start_watching {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { watch_close_buttons(&app).await });
    }
}

/// Overlays let every click through, except on the close button of a mark
/// while the pointer is on it.
async fn watch_close_buttons(app: &AppHandle) {
    let mut open: Option<String> = None;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let marks = locked(&app.state::<App>().shell.marks).clone();
        let target = check("cursor", app.cursor_position()).and_then(|p| {
            app.webview_windows().into_iter().find_map(|(label, w)| {
                label.strip_prefix("overlay-")?;
                let scale = check("scale", w.scale_factor())?;
                marks.iter().any(|m| on_close_button(m.area, scale, p.x, p.y)).then_some(label)
            })
        });
        if target != open {
            for (label, clickable) in [(&open, false), (&target, true)] {
                if let Some(w) = label.as_ref().and_then(|l| app.get_webview_window(l)) {
                    check("overlay", w.set_ignore_cursor_events(!clickable));
                }
            }
            open = target;
        }
        if marks.is_empty() {
            return;
        }
    }
}

/// The button sits on the top right corner of the mark.
fn on_close_button(area: Rect, scale: f64, x: f64, y: f64) -> bool {
    let half = CLOSE * scale / 2.0;
    (x - f64::from(area.right())).abs() <= half && (y - f64::from(area.y)).abs() <= half
}

// ---- Shortcuts ------------------------------------------------------------

/// Returns the shortcuts that another program already uses.
pub fn register_shortcuts(app: &AppHandle) -> Vec<String> {
    let shortcuts = app.global_shortcut();
    if let Err(e) = shortcuts.unregister_all() {
        tracing::warn!("old shortcuts could not be removed: {e}");
    }
    let keys = app.state::<App>().service.settings().shortcuts;
    let mut failed = Vec::new();
    let mut taken = None;
    let mut register = |keys: &str, run: fn(&AppHandle)| {
        let result = shortcuts.on_shortcut(keys, move |app, _, event| {
            if event.state == ShortcutState::Pressed {
                run(app);
            }
        });
        if let Err(e) = result {
            tracing::warn!("shortcut {keys}: {e}");
            failed.push(keys.to_owned());
        }
    };
    register(&keys.open, open_bar);
    register(&keys.resume, |app| {
        give_focus_back(app);
        app.state::<App>().service.resume();
    });
    if app.state::<App>().service.settings().voice.enabled {
        let talk = shortcuts.on_shortcut(keys.push_to_talk.as_str(), |app, _, event| {
            let speech = &app.state::<App>().speech;
            match event.state {
                ShortcutState::Pressed => {
                    show_bar(app);
                    speech.press();
                }
                ShortcutState::Released => speech.release(),
            }
        });
        if let Err(e) = talk {
            tracing::warn!("shortcut {}: {e}", keys.push_to_talk);
            taken = Some(keys.push_to_talk.clone());
        }
    }
    // The input hook sees this key too. Two ways to stop are better than one.
    register(&keys.stop, |app| app.state::<App>().service.stop(StopSource::GlobalKey));
    failed.extend(taken);
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_pages_open() {
        for (url, ok) in [
            ("tauri://localhost/index.html", true),
            ("http://tauri.localhost/", true),
            ("https://evil.example/", false),
            ("http://localhost.evil.example/", false),
            ("file:///etc/passwd", false),
            ("data:text/html,x", false),
        ] {
            assert_eq!(is_our_page(&Url::parse(url).unwrap()), ok, "{url}");
        }
    }

    #[test]
    fn the_close_button_scales_with_the_monitor() {
        let area = Rect::new(100, 100, 200, 50);
        assert!(on_close_button(area, 1.0, 310.0, 90.0));
        assert!(!on_close_button(area, 1.0, 318.0, 90.0));
        assert!(on_close_button(area, 1.5, 318.0, 90.0));
        assert!(!on_close_button(area, 1.0, 200.0, 125.0), "clicks on the mark go through");
    }
}
