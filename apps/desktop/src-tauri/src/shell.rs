//! The windows: the bar, one see-through overlay per monitor, and settings.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, webview::NewWindowResponse,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tokio::sync::broadcast::error::RecvError;
use updraft_core::{EventKind, EventReceiver, Point, Rect, StopSource};

#[cfg(target_os = "linux")]
use crate::panel;
use crate::{App, host::Host, marks::Mark};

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
    monitors: Mutex<Vec<Area>>,
    marks: Mutex<Vec<Mark>>,
    /// Where the bar is, if it is a panel.
    place: Mutex<Option<Point>>,
    dragging: AtomicBool,
    /// Where the bar was before it had to step aside.
    home: Mutex<Option<(i32, i32)>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The host, if the bar and the overlays are panels of the desktop.
fn panels(app: &AppHandle) -> Option<Arc<Host>> {
    let host = app.state::<App>().service.host.as_ref().ok()?.clone();
    host.monitors().is_some().then_some(host)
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
    let bar = floating(app, BAR).inner_size(BAR_WIDTH, BAR_HEIGHT).build()?;
    #[cfg(target_os = "linux")]
    if panels(app).is_some() {
        #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
        panel::make_bar(&bar, BAR_WIDTH as i32, BAR_HEIGHT as i32);
    }
    drop(bar);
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
    let state = app.state::<App>();
    if let Some(window) = state.service.host.as_ref().ok().and_then(|h| h.front()) {
        *locked(&state.shell.previous) = Some(window);
    }
    // First of all, so that no letter is lost if the user types at once.
    check("bar focus", bar.emit_to(BAR, "focus-input", ()));
    #[cfg(target_os = "linux")]
    if let Some(host) = panels(app) {
        panel::keyboard(&bar, true);
        tauri::async_runtime::spawn_blocking(move || {
            let Some(linux) = &host.linux else { return };
            // The desktop may not have seen yet that the bar takes the keyboard.
            for _ in 0..6 {
                linux.focus_bar();
                for _ in 0..10 {
                    if host.front().is_none() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            tracing::warn!("the bar did not get the keyboard");
        });
        return;
    }
    check("bar focus", bar.set_focusable(true));
    check("bar focus", bar.set_focus());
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
    #[cfg(target_os = "linux")]
    if panels(app).is_some() {
        panel::keyboard(&bar, false);
    }
    check("bar focus", bar.set_focusable(false));
    let state = app.state::<App>();
    let Ok(host) = &state.service.host else { return };
    if let Some(window) = locked(&state.shell.previous).take()
        && host.front().is_none()
        && !host.focus(window)
    {
        tracing::info!("the previous window could not get the focus back");
    }
}

/// Puts the bar at a place on the desktop, or at the top centre.
#[cfg(target_os = "linux")]
fn place_panel(app: &AppHandle, bar: &WebviewWindow, host: &Host, at: Option<Point>) {
    let monitors = host.monitors().unwrap_or_default();
    let on = |p: Point| monitors.iter().find(|m| m.contains(p)).copied();
    // A saved place can be on a monitor that is gone.
    let kept = at.and_then(|p| on(Point::new(p.x + 40, p.y + 20)).map(|m| (m, p)));
    let (monitor, p) = match kept {
        Some(found) => found,
        None => {
            let here = host.cursor().and_then(on).or_else(|| monitors.first().copied());
            let Some(m) = here else { return };
            let scale = f64::from(app.state::<App>().service.settings().overlay.scale);
            #[expect(clippy::cast_possible_truncation, reason = "a small number")]
            let width = (BAR_WIDTH * scale) as i32;
            (m, Point::new(m.x + (m.w - width) / 2, m.y + 16))
        }
    };
    panel::place(bar, monitor, p.x - monitor.x, p.y - monitor.y);
    *locked(&app.state::<App>().shell.place) = Some(p);
}

fn place_bar(app: &AppHandle, bar: &WebviewWindow) {
    let settings = app.state::<App>().service.settings().overlay;
    #[cfg(target_os = "linux")]
    if let Some(host) = panels(app) {
        place_panel(app, bar, &host, settings.position.map(|(x, y)| Point::new(x, y)));
        return;
    }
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

/// A panel cannot be dragged by the desktop, so it follows the pointer itself.
/// `x` and `y` say where in the page the user holds it. Returns false if the
/// desktop can do it.
#[cfg_attr(not(target_os = "linux"), expect(unused_variables, reason = "only panels need it"))]
pub fn drag_bar(app: &AppHandle, x: f64, y: f64) -> bool {
    #[cfg(target_os = "linux")]
    if let (Some(host), Some(bar)) = (panels(app), bar(app)) {
        let state = app.state::<App>();
        #[expect(clippy::cast_possible_truncation, reason = "inside the small bar")]
        let held = Point::new(x.round() as i32, y.round() as i32);
        state.shell.dragging.store(true, Relaxed);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let start = std::time::Instant::now();
            let mut last = None;
            // Not for ever, in case the end of the drag is never reported.
            while app.state::<App>().shell.dragging.load(Relaxed) && start.elapsed().as_secs() < 60
            {
                let now = host.cursor();
                if let Some(p) = now.filter(|_| now != last) {
                    let to = Point::new(p.x - held.x, p.y - held.y);
                    place_panel(&app, &bar, &host, Some(to));
                    last = now;
                }
                tokio::time::sleep(std::time::Duration::from_millis(8)).await;
            }
        });
        return true;
    }
    false
}

pub fn drop_bar(app: &AppHandle) {
    let state = app.state::<App>();
    state.shell.dragging.store(false, Relaxed);
    // Where the user puts it is where it stays.
    *locked(&state.shell.home) = None;
}

/// The page knows how tall it is.
pub fn resize_bar(app: &AppHandle, height: f64) {
    let scale = f64::from(app.state::<App>().service.settings().overlay.scale);
    if let Some(bar) = bar(app) {
        tracing::debug!("the bar is {height} high");
        #[cfg(target_os = "linux")]
        if panels(app).is_some() {
            #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
            let (w, h) = ((BAR_WIDTH * scale) as i32, height.clamp(40.0, 900.0).ceil() as i32);
            panel::resize(&bar, w, h);
            return;
        }
        let size = tauri::LogicalSize::new(BAR_WIDTH * scale, height.clamp(40.0, 900.0));
        check("bar size", bar.set_size(size));
    }
}

/// The place where the user left the bar, if it was moved.
pub fn bar_position(app: &AppHandle) -> Option<(i32, i32)> {
    if panels(app).is_some() {
        return locked(&app.state::<App>().shell.place).map(|p| (p.x, p.y));
    }
    check("bar position", bar(app)?.outer_position()).map(|p| (p.x, p.y))
}

// ---- Stepping aside -------------------------------------------------------

/// The bar can grow to about this while a task runs.
const TALL: i32 = 340;

/// Where the bar covers nothing of `target`: at the bottom, at the top, or in a
/// corner. `gap` is the distance to the edge of the monitor.
fn free_place(monitor: Rect, (w, h): (i32, i32), target: Rect, gap: i32) -> Option<Point> {
    let near = Rect::new(target.x - gap, target.y - gap, target.w + 2 * gap, target.h + 2 * gap);
    let (left, right) = (monitor.x + gap, monitor.right() - w - gap);
    let (top, bottom) = (monitor.y + gap, monitor.bottom() - h - gap);
    let middle = monitor.x + (monitor.w - w) / 2;
    [(middle, bottom), (middle, top), (left, bottom), (right, bottom), (left, top), (right, top)]
        .into_iter()
        .find(|(x, y)| !Rect::new(*x, *y, w, h).intersects(near))
        .map(|(x, y)| Point::new(x, y))
}

/// Moves the bar for as long as the task runs. The place is not saved.
fn step_aside(app: &AppHandle, target: Rect) {
    let Some(bar) = bar(app) else { return };
    let Some(home) = bar_position(app) else { return };
    let shell = &app.state::<App>().shell;
    let at = target.center();
    #[cfg(target_os = "linux")]
    if let Some(host) = panels(app) {
        let monitors = host.monitors().unwrap_or_default();
        let Some(m) = monitors.into_iter().find(|m| m.contains(at)) else { return };
        let scale = f64::from(app.state::<App>().service.settings().overlay.scale);
        #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
        let size = ((BAR_WIDTH * scale) as i32, (f64::from(TALL) * scale) as i32);
        if let Some(p) = free_place(m, size, target, 16) {
            locked(&shell.home).get_or_insert(home);
            place_panel(app, &bar, &host, Some(p));
        }
        return;
    }
    let found = check("monitor", app.monitor_from_point(f64::from(at.x), f64::from(at.y)));
    let (Some(m), Some(size)) = (found.flatten(), check("bar size", bar.outer_size())) else {
        return;
    };
    let (corner, area) = (m.position(), m.size());
    let monitor =
        Rect::new(corner.x, corner.y, area.width.cast_signed(), area.height.cast_signed());
    #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
    let tall = (f64::from(TALL) * m.scale_factor()) as i32;
    let size = (size.width.cast_signed(), size.height.cast_signed().max(tall));
    if let Some(p) = free_place(monitor, size, target, 16) {
        locked(&shell.home).get_or_insert(home);
        check("bar position", bar.set_position(PhysicalPosition::new(p.x, p.y)));
    }
}

/// Back to where the user had it.
fn step_back(app: &AppHandle) {
    let Some((x, y)) = locked(&app.state::<App>().shell.home).take() else { return };
    let Some(bar) = bar(app) else { return };
    #[cfg(target_os = "linux")]
    if let Some(host) = panels(app) {
        place_panel(app, &bar, &host, Some(Point::new(x, y)));
        return;
    }
    check("bar position", bar.set_position(PhysicalPosition::new(x, y)));
}

/// Keeps the bar away from what the agent needs.
pub async fn make_room(app: AppHandle, mut events: EventReceiver) {
    loop {
        match events.recv().await.map(|e| e.kind) {
            Ok(EventKind::BarInTheWay { area }) => step_aside(&app, area),
            Ok(EventKind::TaskEnded { .. } | EventKind::Stopped { .. }) => step_back(&app),
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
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

type Area = (PhysicalPosition<i32>, tauri::PhysicalSize<u32>);

fn monitors(app: &AppHandle) -> tauri::Result<Vec<Area>> {
    if let Some(all) = panels(app).and_then(|h| h.monitors()) {
        let area = |r: Rect| {
            let size = (r.w.unsigned_abs(), r.h.unsigned_abs());
            (PhysicalPosition::new(r.x, r.y), size.into())
        };
        return Ok(all.into_iter().map(area).collect());
    }
    Ok(app.available_monitors()?.iter().map(|m| (*m.position(), *m.size())).collect())
}

/// Where an overlay is, and how many desktop units one unit of its page is.
pub fn overlay_place(app: &AppHandle, window: &WebviewWindow) -> tauri::Result<(i32, i32, f64)> {
    if panels(app).is_some() {
        let index = window.label().strip_prefix("overlay-").and_then(|n| n.parse::<usize>().ok());
        let state = app.state::<App>();
        let all = locked(&state.shell.monitors);
        let corner = index.and_then(|i| all.get(i)).map(|(p, _)| (p.x, p.y)).unwrap_or_default();
        return Ok((corner.0, corner.1, 1.0));
    }
    let p = window.outer_position()?;
    Ok((p.x, p.y, window.scale_factor()?))
}

/// One overlay per monitor, because each can have its own scale. Does nothing
/// if the monitors are the same as before.
pub fn cover_monitors(app: &AppHandle) -> tauri::Result<()> {
    if app.state::<App>().service.host.is_err() {
        return Ok(());
    }
    let now = monitors(app)?;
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
        #[cfg(target_os = "linux")]
        if panels(app).is_some() {
            let (w, h) = (size.width.cast_signed(), size.height.cast_signed());
            panel::cover(&window, Rect::new(position.x, position.y, w, h));
            window.show()?;
            continue;
        }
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
    #[cfg(target_os = "linux")]
    if panels(app).is_some() {
        // The desktop lets exactly these areas catch a click.
        for (i, (corner, _)) in locked(&state.shell.monitors).iter().enumerate() {
            let buttons = marks.iter().map(|m| close_button(m.area, *corner)).collect();
            if let Some(w) = app.get_webview_window(&format!("overlay-{i}")) {
                panel::catch_clicks(&w, buttons);
            }
        }
        return;
    }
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

/// The same place as in `on_close_button`, as seen from the corner of a monitor.
#[cfg(target_os = "linux")]
fn close_button(area: Rect, corner: PhysicalPosition<i32>) -> Rect {
    #[expect(clippy::cast_possible_truncation, reason = "a small number")]
    let size = CLOSE as i32;
    let (x, y) = (area.right() - corner.x, area.y - corner.y);
    Rect::new(x - size / 2, y - size / 2, size, size)
}

/// The button sits on the top right corner of the mark.
fn on_close_button(area: Rect, scale: f64, x: f64, y: f64) -> bool {
    let half = CLOSE * scale / 2.0;
    (x - f64::from(area.right())).abs() <= half && (y - f64::from(area.y)).abs() <= half
}

// ---- Shortcuts ------------------------------------------------------------

type Run = fn(&AppHandle, ShortcutState);

/// Returns the shortcuts that another program already uses.
pub fn register_shortcuts(app: &AppHandle) -> Vec<String> {
    let settings = app.state::<App>().service.settings();
    let keys = settings.shortcuts;
    let mut all: Vec<(&str, &str, String, Run)> = vec![
        ("open", "Open the bar", keys.open, |app, state| {
            if state == ShortcutState::Pressed {
                open_bar(app);
            }
        }),
        ("resume", "Let the agent continue", keys.resume, |app, state| {
            if state == ShortcutState::Pressed {
                give_focus_back(app);
                app.state::<App>().service.resume();
            }
        }),
    ];
    if settings.voice.enabled {
        all.push(("talk", "Hold to speak", keys.push_to_talk, |app, state| {
            let speech = &app.state::<App>().speech;
            match state {
                ShortcutState::Pressed => {
                    show_bar(app);
                    speech.press();
                }
                ShortcutState::Released => speech.release(),
            }
        }));
    }
    #[cfg(target_os = "linux")]
    if let Some(linux) = panels(app).and_then(|h| h.linux.clone()) {
        // The watcher of each task takes the stop key itself.
        return register_with_kde(app, linux.shortcuts(), all);
    }
    // The input hook sees this key too. Two ways to stop are better than one.
    all.push(("stop", "Stop the agent", keys.stop, |app, state| {
        if state == ShortcutState::Pressed {
            app.state::<App>().service.stop(StopSource::GlobalKey);
        }
    }));
    let shortcuts = app.global_shortcut();
    if let Err(e) = shortcuts.unregister_all() {
        tracing::warn!("old shortcuts could not be removed: {e}");
    }
    let mut failed = Vec::new();
    for (_, _, keys, run) in all {
        let set = shortcuts.on_shortcut(keys.as_str(), move |app, _, event| run(app, event.state));
        if let Err(e) = set {
            tracing::warn!("shortcut {keys}: {e}");
            failed.push(keys);
        }
    }
    failed
}

#[cfg(target_os = "linux")]
fn register_with_kde(
    app: &AppHandle,
    shortcuts: &updraft_platform_linux::Shortcuts,
    all: Vec<(&str, &str, String, Run)>,
) -> Vec<String> {
    use updraft_platform_linux::Press;

    for name in ["open", "resume", "talk"] {
        shortcuts.remove(name);
    }
    let mut failed = Vec::new();
    for (name, title, keys, run) in all {
        let app = app.clone();
        let set = keys.parse().map_err(|e| format!("{e}")).and_then(|chord| {
            let run = move |press| {
                let state = match press {
                    Press::Down => ShortcutState::Pressed,
                    Press::Up => ShortcutState::Released,
                };
                run(&app, state);
            };
            shortcuts.set(name, title, &chord, run).map_err(|e| e.to_string())
        });
        if let Err(e) = set {
            tracing::warn!("shortcut {keys}: {e}");
            failed.push(keys);
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_finds_a_place_that_covers_nothing_of_the_target() {
        let (screen, bar) = (Rect::new(1920, 0, 1536, 864), (640, 340));
        let place = |target| free_place(screen, bar, target, 16).map(|p| (p.x, p.y));
        // The search field of a page, at the top.
        assert_eq!(place(Rect::new(2500, 20, 400, 30)), Some((2368, 508)));
        // A button at the bottom.
        assert_eq!(place(Rect::new(2500, 800, 100, 30)), Some((2368, 16)));
        // A tall list in the middle.
        assert_eq!(place(Rect::new(2600, 0, 300, 864)), Some((1936, 508)));
        assert_eq!(place(screen), None, "then the agent says that it cannot do it");
    }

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
