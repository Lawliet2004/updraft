//! KWin knows where every window and the pointer are, which no ordinary Wayland
//! program does. A small script inside KWin reports it (`kwin.js`).

use std::{
    io::Write,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use serde::Deserialize;
use tokio::sync::broadcast;
use updraft_core::{Point, Rect};
use updraft_platform::{PlatformError, WindowInfo};
use zbus::{Connection, OwnedObjectPath};

use crate::bus::{Bus, CALL, call, os};

const PATH: &str = "/io/github/lawliet2004/updraft/KWin";
const SERVICE: &str = "org.kde.KWin";
/// Held by the first copy of the app.
const NAME: &str = "io.github.lawliet2004.updraft.Desktop";
const SCRIPTING: (&str, &str, &str) = (SERVICE, "/Scripting", "org.kde.kwin.Scripting");
/// How long a new window may take to appear after an app was started.
const NEW_WINDOW: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Window {
    pub handle: u64,
    pub id: String,
    pub title: String,
    pub app: String,
    pub pid: u32,
    /// With the title bar.
    pub frame: Rect,
    /// What the app itself draws.
    pub client: Rect,
    /// The same with the shadow, if the app draws that too.
    pub buffer: Rect,
    /// Pixels for one desktop unit, on its monitor.
    pub scale: f64,
    pub active: bool,
    pub popup: bool,
    /// Panels, notifications and the desktop.
    pub shell: bool,
    pub ours: bool,
}

impl Window {
    pub fn info(&self) -> WindowInfo {
        WindowInfo {
            handle: self.handle,
            title: self.title.clone(),
            app: self.app.clone(),
            bounds: self.frame,
            ours: self.ours,
        }
    }

    /// The layer on which the highlights are drawn. It covers a whole monitor,
    /// and clicks go through it to what is below.
    fn is_drawing(&self, screens: &[Rect]) -> bool {
        self.ours && self.shell && screens.contains(&self.frame)
    }
}

#[derive(Deserialize)]
struct Raw {
    id: String,
    title: String,
    class: String,
    file: String,
    pid: u32,
    frame: [f64; 4],
    client: [f64; 4],
    buffer: [f64; 4],
    scale: f64,
    active: bool,
    popup: bool,
    shell: bool,
}

struct State {
    /// The last one is on top.
    windows: Vec<Window>,
    /// The window that keeps the focus while a panel or a menu has it.
    last_active: Option<u64>,
    cursor: Point,
    /// The monitors, in the units of the desktop and not in pixels.
    screens: Vec<Rect>,
    ready: bool,
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
    changes: AtomicU64,
    cursor: broadcast::Sender<(Point, Instant)>,
    /// KWin's own name on the bus. Nobody else may report anything.
    kwin: Mutex<String>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct KWin {
    shared: Arc<Shared>,
    /// Reports for as long as this lives.
    _script: Script,
}

/// The names of windows are remembered, because asking the system each time is
/// slow.
fn app_name(pid: u32, class: &str, file: &str) -> String {
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    let exe = exe.as_deref().and_then(|p| p.file_name()?.to_str()).unwrap_or_default();
    let exe = exe.trim_end_matches(" (deleted)").to_lowercase();
    // These run other programs, so their own name says nothing.
    let wraps = ["python", "java", "electron", "bwrap", "node", "wine", "gjs", "perl", "ruby"];
    if !exe.is_empty() && !wraps.iter().any(|w| exe.starts_with(w)) {
        return exe;
    }
    let name = if class.is_empty() { file } else { class };
    name.to_lowercase()
}

fn rect([x, y, w, h]: [f64; 4]) -> Rect {
    #[expect(clippy::cast_possible_truncation, reason = "positions on a screen are small")]
    let r = |v: f64| v.round() as i32;
    Rect::new(r(x), r(y), r(w), r(h))
}

/// The same for as long as the window lives.
fn handle(id: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

struct Listener(Arc<Shared>);

impl Listener {
    fn is_kwin(&self, header: &zbus::message::Header<'_>) -> bool {
        let kwin = self.0.kwin.lock().unwrap_or_else(PoisonError::into_inner);
        header.sender().is_some_and(|s| s.as_str() == *kwin)
    }
}

#[zbus::interface(name = "io.github.lawliet2004.updraft.KWin")]
impl Listener {
    fn windows(&self, all: &str, #[zbus(header)] header: zbus::message::Header<'_>) {
        if !self.is_kwin(&header) {
            return;
        }
        let raw: Vec<Raw> = match serde_json::from_str(all) {
            Ok(raw) => raw,
            Err(e) => return tracing::warn!("KWin's window list was not understood: {e}"),
        };
        let mut state = self.0.state();
        let known: std::collections::HashMap<String, String> =
            state.windows.iter().map(|w| (w.id.clone(), w.app.clone())).collect();
        let me = std::process::id();
        let windows: Vec<Window> = raw
            .into_iter()
            .map(|r| Window {
                handle: handle(&r.id),
                app: known
                    .get(&r.id)
                    .cloned()
                    .unwrap_or_else(|| app_name(r.pid, &r.class, &r.file)),
                // KWin tells no names of panels. Ours are the ones without a
                // title.
                shell: r.shell || (r.pid == me && r.title.is_empty()),
                title: r.title,
                pid: r.pid,
                frame: rect(r.frame),
                client: rect(r.client),
                buffer: rect(r.buffer),
                scale: r.scale,
                active: r.active,
                popup: r.popup,
                ours: r.pid == me,
                id: r.id,
            })
            .collect();
        if let Some(w) = windows.iter().find(|w| w.active && !w.shell && !w.popup) {
            state.last_active = Some(w.handle);
        }
        if state.windows != windows {
            state.windows = windows;
            self.0.changes.fetch_add(1, Relaxed);
        }
        state.ready = true;
        self.0.ready.notify_all();
    }

    fn screens(&self, all: &str, #[zbus(header)] header: zbus::message::Header<'_>) {
        if !self.is_kwin(&header) {
            return;
        }
        match serde_json::from_str::<Vec<[f64; 4]>>(all) {
            Ok(all) => self.0.state().screens = all.into_iter().map(rect).collect(),
            Err(e) => tracing::warn!("KWin's list of monitors was not understood: {e}"),
        }
    }

    fn cursor(&self, x: i32, y: i32, #[zbus(header)] header: zbus::message::Header<'_>) {
        if self.is_kwin(&header) {
            let p = Point::new(x, y);
            self.0.state().cursor = p;
            // Nobody listens outside a task.
            let _ = self.0.cursor.send((p, Instant::now()));
        }
    }
}

/// A script that runs in KWin until this is dropped.
pub(crate) struct Script {
    bus: Bus,
    name: String,
}

impl Script {
    pub fn load(bus: &Bus, name: &str, code: String) -> Result<Self, PlatformError> {
        let name = format!("updraft-{name}");
        let (connection, plugin) = (bus.session.clone(), name.clone());
        bus.wait(CALL, async move { load(&connection, &plugin, &code).await })??;
        Ok(Self { bus: bus.clone(), name })
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let (connection, name) = (self.bus.session.clone(), self.name.clone());
        let done = self.bus.wait(CALL, async move {
            call::<_, bool>(&connection, SCRIPTING, "unloadScript", &name).await
        });
        if let Err(e) | Ok(Err(e)) = done.map(|r| r.map_err(os)) {
            tracing::warn!("a script stays in KWin until the next login: {e}");
        }
    }
}

async fn load(connection: &Connection, name: &str, code: &str) -> Result<(), PlatformError> {
    // KWin reads the file when the script starts, so it may go right after.
    let mut file = tempfile::Builder::new().suffix(".js").tempfile().map_err(os)?;
    file.write_all(code.as_bytes()).map_err(os)?;
    let path = file.path().to_str().ok_or_else(|| os("a strange temporary folder"))?;
    // Left over from a crash.
    let _: bool = call(connection, SCRIPTING, "unloadScript", &name).await.map_err(os)?;
    let id: i32 = call(connection, SCRIPTING, "loadScript", &(path, name)).await.map_err(os)?;
    if id < 0 {
        return Err(os("KWin did not take the script"));
    }
    let object = OwnedObjectPath::try_from(format!("/Scripting/Script{id}")).map_err(os)?;
    let script = (SERVICE, object.as_str(), "org.kde.kwin.Script");
    call(connection, script, "run", &()).await.map_err(os)
}

impl KWin {
    pub fn start(bus: &Bus) -> Result<Self, PlatformError> {
        let missing = |_| {
            PlatformError::Unsupported(
                "Updraft works only on KDE Plasma with Wayland so far, and this is another desktop",
            )
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                windows: Vec::new(),
                last_active: None,
                cursor: Point::new(0, 0),
                screens: Vec::new(),
                ready: false,
            }),
            ready: Condvar::new(),
            changes: AtomicU64::new(0),
            cursor: broadcast::channel(256).0,
            kwin: Mutex::default(),
        });
        let (connection, listener) = (bus.session.clone(), Listener(shared.clone()));
        let kwin: String = bus
            .wait(CALL, async move {
                let bus = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
                let kwin = call(&connection, bus, "GetNameOwner", &SERVICE).await?;
                connection.object_server().at(PATH, listener).await?;
                Ok::<_, zbus::Error>(kwin)
            })?
            .map_err(missing)?;
        *shared.kwin.lock().unwrap_or_else(PoisonError::into_inner) = kwin;
        let me = bus.session.unique_name().map(ToString::to_string).unwrap_or_default();
        let code = include_str!("kwin.js")
            .replace("%SERVICE%", &me)
            .replace("%PID%", &std::process::id().to_string());
        // The first copy of the app always has the same name, and so replaces
        // what a crash may have left behind.
        let connection = bus.session.clone();
        let first = bus.wait(CALL, async move {
            let bus = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
            // Do not wait for the name if somebody has it.
            call::<_, u32>(&connection, bus, "RequestName", &(NAME, 4u32)).await
        })?;
        let part =
            if first.is_ok_and(|r| r == 1) { String::new() } else { me.replace([':', '.'], "-") };
        let script = Script::load(bus, &format!("windows{part}"), code)?;
        let state = shared.state();
        let (state, late) = shared
            .ready
            .wait_timeout_while(state, CALL, |s| !s.ready)
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        if late.timed_out() {
            return Err(os("KWin did not report its windows"));
        }
        Ok(Self { shared, _script: script })
    }

    pub fn windows(&self) -> Vec<Window> {
        self.shared.state().windows.clone()
    }

    pub fn changes(&self) -> u64 {
        self.shared.changes.load(Relaxed)
    }

    pub fn screens(&self) -> Vec<Rect> {
        self.shared.state().screens.clone()
    }

    pub fn cursor(&self) -> Point {
        self.shared.state().cursor
    }

    pub fn cursor_moves(&self) -> broadcast::Receiver<(Point, Instant)> {
        self.shared.cursor.subscribe()
    }

    /// The window that keys go to. Menus belong to the window that opened them.
    pub fn active(&self) -> Option<Window> {
        let state = self.shared.state();
        let active = state.windows.iter().find(|w| w.active && !w.popup && !w.shell);
        active
            .or_else(|| state.windows.iter().find(|w| Some(w.handle) == state.last_active))
            .cloned()
    }

    /// Like `active`, but only while no menu, panel or bar has the keyboard.
    pub fn focused(&self) -> Option<Window> {
        self.shared.state().windows.iter().find(|w| w.active && !w.shell && !w.popup).cloned()
    }

    /// The top window that gets a click there.
    pub fn at(&self, p: Point) -> Option<Window> {
        let state = self.shared.state();
        let hit = |w: &&Window| w.frame.contains(p) && !w.is_drawing(&state.screens);
        state.windows.iter().rev().find(hit).cloned()
    }

    /// Gives the keyboard to our bar.
    pub fn focus_bar(&self, bus: &Bus) -> bool {
        let screens = self.screens();
        let mut all = self.windows().into_iter();
        let bar = all.find(|w| w.ours && w.shell && !w.is_drawing(&screens));
        bar.is_some_and(|w| activate(bus, &w.id))
    }

    pub fn focus(&self, bus: &Bus, window: u64) -> bool {
        let Some(w) = self.windows().into_iter().find(|w| w.handle == window) else { return false };
        activate(bus, &w.id)
    }

    /// Brings the next new window to the front. KWin keeps windows of programs
    /// that were not started by a click in the background.
    pub fn raise_next(&self, bus: &Bus) {
        let known: Vec<u64> = self.windows().iter().map(|w| w.handle).collect();
        let (shared, bus) = (self.shared.clone(), bus.clone());
        let task = bus.clone();
        task.spawn(async move {
            let start = Instant::now();
            while start.elapsed() < NEW_WINDOW {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let new = shared.state().windows.iter().rev().find_map(|w| {
                    let is_new = !known.contains(&w.handle) && !w.ours && !w.shell && !w.popup;
                    is_new.then(|| (w.id.clone(), w.active))
                });
                if let Some((id, active)) = new {
                    if !active {
                        // Waits for an answer, so not on this thread.
                        std::thread::spawn(move || activate(&bus, &id));
                    }
                    return;
                }
            }
        });
    }
}

fn activate(bus: &Bus, id: &str) -> bool {
    // The ID comes from KWin, but goes into code, so look at it.
    if !id.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '{' | '}' | '-')) {
        return false;
    }
    let code = format!(
        "const w = workspace.stackingOrder.find((w) => String(w.internalId) === \"{id}\");
         if (w) {{ w.minimized = false; workspace.activeWindow = w; }}"
    );
    Script::load(bus, "activate", code).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_have_their_program_name() {
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_str().unwrap().to_lowercase();
        assert_eq!(app_name(std::process::id(), "org.kde.kate", ""), name);
        // Nothing is known about the process.
        assert_eq!(app_name(0, "org.kde.Kate", ""), "org.kde.kate");
        assert_eq!(app_name(0, "", "Firefox"), "firefox");
    }
}
