//! The desktop portal: the user allows once that this app may click, type and
//! take pictures. KDE shows a sign for as long as the session is open, and the
//! user can end it there at any time.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use updraft_core::{Point, Rect};
use updraft_platform::{Button, InputEvent, Key, PlatformError};
use zbus::{Connection, MatchRule, MessageStream, OwnedFd, OwnedObjectPath, OwnedVariant, Variant};

use crate::{
    APP_ID,
    bus::{Bus, CALL, call, os},
    keys,
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const REMOTE: &str = "org.freedesktop.portal.RemoteDesktop";
const CAST: &str = "org.freedesktop.portal.ScreenCast";
/// The user reads the dialog first.
const DIALOG: Duration = Duration::from_secs(180);
/// While text is typed without a break, the user's own keys cannot be told
/// apart. A letter that meets the user's Ctrl would even become a shortcut. So
/// only a few are sent at once, and most of the time is silence, to listen.
/// That still makes about 65 characters a second.
const LETTERS: u32 = 3;
const LISTEN: Duration = Duration::from_millis(45);
/// A busy computer reports our own input at most this late. Normally it takes
/// less than a millisecond.
const LATE: Duration = Duration::from_millis(600);
/// Input is reported again after this long without any. See `idle.rs`.
const DELAY: Duration = Duration::from_millis(5);
/// The watcher finds out in this time whether the user did something.
const DOUBT: Duration = Duration::from_millis(250);
/// Somebody who holds Ctrl this long without a take-over has a stuck key.
const PATIENCE: Duration = Duration::from_secs(1);

type Options<'a> = HashMap<&'a str, Variant<'a>>;

/// One monitor. `node` is its picture in PipeWire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stream {
    pub node: u32,
    pub area: Rect,
}

struct Session {
    path: OwnedObjectPath,
    streams: Vec<Stream>,
    /// What the portal calls one step of the wheel.
    notch: i32,
}

type OnEnd = Box<dyn Fn() + Send>;

pub(crate) struct Portal {
    session: Arc<Mutex<Option<Session>>>,
    token: PathBuf,
    sent: Arc<Sent>,
    ended: Arc<Mutex<Option<OnEnd>>>,
    guard: Mutex<Option<Arc<dyn Guard>>>,
}

/// What this app sent last, so that the watcher can tell the user's input from
/// ours.
pub(crate) struct Sent {
    start: Instant,
    /// Milliseconds since `start`. `u64::MAX` while something is being sent.
    until: AtomicU64,
    /// Where the pointer was put lately.
    pointer: Mutex<VecDeque<(Point, Instant)>>,
    /// Letters since the last silence.
    burst: AtomicU32,
    /// Somebody did something, and the watcher still finds out who.
    unclear: AtomicBool,
    modifiers: Mutex<Modifiers>,
    /// When something was sent after a silence. Each will be reported once.
    expected: Mutex<VecDeque<Instant>>,
    /// How long the last few of these reports took.
    delays: Mutex<VecDeque<Duration>>,
}

#[derive(Default)]
struct Modifiers {
    /// What KWin said last.
    down: Vec<Key>,
    /// Held by the user.
    user: Vec<Key>,
    /// Pressed (or released) by the agent and not reported yet, and when.
    ours: Vec<(Key, bool, Instant)>,
}

/// Runs before anything is sent.
pub(crate) trait Guard: Send + Sync {
    /// `escape` says that the agent is about to press Esc itself.
    fn before(&self, escape: bool) -> Result<(), PlatformError>;
}

impl Sent {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            until: AtomicU64::new(0),
            pointer: Mutex::default(),
            burst: AtomicU32::new(0),
            unclear: AtomicBool::new(false),
            modifiers: Mutex::default(),
            expected: Mutex::default(),
            delays: Mutex::default(),
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX - 1)
    }

    /// How long nothing was sent.
    pub fn quiet_for(&self) -> Duration {
        match self.until.load(Relaxed) {
            u64::MAX => Duration::ZERO,
            until => Duration::from_millis(self.now().saturating_sub(until)),
        }
    }

    /// Called right before each input. `last` is when the one before was sent.
    fn note(&self, last: Option<Instant>) {
        let silence = last.map_or_else(|| self.quiet_for(), |t| t.elapsed());
        if silence >= DELAY {
            lock(&self.expected).push_back(Instant::now());
        }
    }

    /// Whether a report of some input is about our own. Each input of ours that
    /// follows a silence explains one report, however late that comes.
    pub fn explains_input(&self) -> bool {
        let mut expected = lock(&self.expected);
        expected.retain(|t| t.elapsed() < LATE);
        let Some(at) = expected.pop_front() else { return self.quiet_for() <= DELAY };
        let mut delays = lock(&self.delays);
        delays.push_back(at.elapsed());
        if delays.len() > 12 {
            delays.pop_front();
        }
        true
    }

    /// After this much silence a report cannot be about our own input. On a busy
    /// computer it can come late.
    pub fn sure_after(&self) -> Duration {
        let slowest = lock(&self.delays).iter().max().copied().unwrap_or_default();
        (DELAY + slowest * 3).min(LISTEN - DELAY)
    }

    /// Notes whether Ctrl, Alt or Meta is down. Tells whether the user pressed it.
    pub fn user_modifier(&self, key: Key, down: bool) -> bool {
        let mut m = lock(&self.modifiers);
        // KWin tells about all of them whenever one changes.
        if m.down.contains(&key) == down {
            return false;
        }
        m.down.retain(|k| *k != key);
        if down {
            m.down.push(key);
        }
        m.ours.retain(|(_, _, at)| at.elapsed() < LATE);
        // Reports arrive in order, so one that we expect takes the older ones,
        // which KWin did not report because nothing changed, with it.
        if let Some(i) = m.ours.iter().position(|(k, d, _)| (*k, *d) == (key, down)) {
            let mut place = 0;
            m.ours.retain(|(k, _, _)| {
                place += 1;
                *k != key || place > i + 1
            });
            return false;
        }
        m.user.retain(|k| *k != key);
        if down {
            m.user.push(key);
        }
        down
    }

    /// Called before sending, because the report can come in between.
    fn note_modifiers(&self, events: &[InputEvent]) {
        let mut m = lock(&self.modifiers);
        for event in events {
            let (key, down) = match event {
                InputEvent::KeyDown(k) => (*k, true),
                InputEvent::KeyUp(k) => (*k, false),
                _ => continue,
            };
            if key.is_modifier() {
                m.ours.push((key, down, Instant::now()));
            }
        }
    }

    fn user_holds_modifier(&self) -> bool {
        !lock(&self.modifiers).user.is_empty()
    }

    pub fn set_unclear(&self, on: bool) {
        self.unclear.store(on, Relaxed);
    }

    /// Whether the agent put the pointer here a moment ago. Reports arrive
    /// late, so the last few places count.
    pub fn was_at(&self, p: Point) -> bool {
        let recent = |t: &Instant| t.elapsed() < Duration::from_secs(1);
        let mut places = lock(&self.pointer);
        while places.len() > 1 && !places.front().is_some_and(|(_, t)| recent(t)) {
            places.pop_front();
        }
        places.iter().any(|(q, _)| q.distance(p) < 1.5)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Portal {
    pub fn new(bus: &Bus, dir: &Path) -> Self {
        // Before anything else on this connection, so that the dialog can name
        // the app. It fails if the app is not installed, and then the dialog
        // only shows less.
        let session = bus.session.clone();
        let named = bus.wait(CALL, async move {
            let registry = (SERVICE, PATH, "org.freedesktop.host.portal.Registry");
            call::<_, ()>(&session, registry, "Register", &(APP_ID, Options::new())).await
        });
        if let Ok(Err(e)) = named {
            tracing::info!("the portal does not know this app: {e}");
        }
        Self {
            session: Arc::default(),
            token: dir.join("desktop-permission"),
            sent: Arc::new(Sent::new()),
            ended: Arc::default(),
            guard: Mutex::default(),
        }
    }

    pub fn remembers(&self) -> bool {
        self.token.exists()
    }

    pub fn sent(&self) -> Arc<Sent> {
        self.sent.clone()
    }

    /// Called when the user ends the session from the outside.
    pub fn on_end(&self, f: Option<OnEnd>) {
        *lock(&self.ended) = f;
    }

    pub fn set_guard(&self, guard: Option<Arc<dyn Guard>>) {
        *lock(&self.guard) = guard;
    }

    pub fn streams(&self) -> Vec<Stream> {
        lock(&self.session).as_ref().map(|s| s.streams.clone()).unwrap_or_default()
    }

    /// `screens` are the monitors as KWin counts them.
    pub fn open(&self, bus: &Bus, screens: &[Rect]) -> Result<(), PlatformError> {
        if lock(&self.session).is_some() {
            return Ok(());
        }
        let connection = bus.session.clone();
        // Not a secret: it works only for this app, on this desktop.
        let old = std::fs::read_to_string(&self.token).ok();
        let (mut session, token) =
            bus.wait(DIALOG, async move { start(&connection, old).await })??;
        // The portal tells the size in pixels, but takes positions in the units
        // of the desktop. The corner is the same in both.
        for stream in &mut session.streams {
            let same = |s: &&Rect| (s.x, s.y) == (stream.area.x, stream.area.y);
            stream.area = *screens.iter().find(same).ok_or_else(|| os("a monitor is gone"))?;
        }
        match token {
            Some(token) => {
                if let Err(e) = updraft_core::config::write_atomic(&self.token, token.as_bytes()) {
                    tracing::warn!("the permission could not be remembered: {e}");
                }
            }
            None => tracing::info!("the desktop will ask again next time"),
        }
        let (connection, path) = (bus.session.clone(), session.path.clone());
        *lock(&self.session) = Some(session);
        let (state, ended) = (self.session.clone(), self.ended.clone());
        bus.spawn(async move {
            if wait_for_end(&connection, &path).await.is_ok() {
                let mut state = lock(&state);
                // Ours to end only if it is still the same one.
                if state.as_ref().is_some_and(|s| s.path == path) {
                    *state = None;
                    drop(state);
                    tracing::info!("the desktop ended the permission");
                    if let Some(f) = &*lock(&ended) {
                        f();
                    }
                }
            }
        });
        Ok(())
    }

    pub fn close(&self, bus: &Bus) {
        let Some(session) = lock(&self.session).take() else { return };
        let connection = bus.session.clone();
        bus.spawn(async move {
            let object = (SERVICE, session.path.as_str(), "org.freedesktop.portal.Session");
            if let Err(e) = call::<_, ()>(&connection, object, "Close", &()).await {
                tracing::warn!("the desktop session was not closed: {e}");
            }
        });
    }

    /// The connection to PipeWire, and what can be seen there.
    pub fn video(&self, bus: &Bus) -> Result<(OwnedFd, Vec<Stream>), PlatformError> {
        let (path, streams) = {
            let session = lock(&self.session);
            let session = session.as_ref().ok_or_else(not_allowed)?;
            (session.path.clone(), session.streams.clone())
        };
        let connection = bus.session.clone();
        let fd = bus.wait(CALL, async move {
            let body = (path, Options::new());
            call::<_, OwnedFd>(&connection, (SERVICE, PATH, CAST), "OpenPipeWireRemote", &body)
                .await
        })?;
        Ok((fd.map_err(os)?, streams))
    }

    /// Returns when the portal has taken all events, in order.
    pub fn send(&self, bus: &Bus, events: &[InputEvent]) -> Result<(), PlatformError> {
        let (path, streams, notch) = {
            let session = lock(&self.session);
            let session = session.as_ref().ok_or_else(not_allowed)?;
            (session.path.clone(), session.streams.clone(), session.notch)
        };
        let guard = lock(&self.guard).clone();
        if let Some(guard) = guard {
            guard.before(events.iter().any(|e| {
                matches!(e, InputEvent::KeyDown(Key::Escape) | InputEvent::KeyUp(Key::Escape))
            }))?;
        }
        let mut calls = Vec::with_capacity(events.len());
        for event in events {
            if let InputEvent::Move(p) = event {
                lock(&self.sent.pointer).push_back((*p, Instant::now()));
            }
            add(&mut calls, &streams, notch, event)?;
        }
        let connection = bus.session.clone();
        self.sent.note(None);
        self.sent.until.store(u64::MAX, Relaxed);
        self.sent.note_modifiers(events);
        let sent = self.sent.clone();
        let result = bus.wait(CALL, async move {
            // One after the other. The portal may work on several calls at once,
            // and then a key could be released before it is pressed.
            let mut last = None;
            for call in calls {
                if last.is_some() {
                    sent.note(last);
                }
                call.send(&connection, &path).await?;
                last = Some(Instant::now());
            }
            Ok::<(), zbus::Error>(())
        });
        self.sent.until.store(self.sent.now(), Relaxed);
        result?.map_err(os)
    }

    /// Keeps the agent's own typing short enough to hear the user in between.
    pub fn leave_a_gap(&self, events: &[InputEvent], open: &dyn Fn() -> bool) {
        self.listen(events);
        // The answer takes a few milliseconds. It may close the gate.
        let start = Instant::now();
        while open()
            && ((self.sent.unclear.load(Relaxed) && start.elapsed() < DOUBT)
                || (self.sent.user_holds_modifier() && start.elapsed() < PATIENCE))
        {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn listen(&self, events: &[InputEvent]) {
        if !matches!(events, [InputEvent::Char(_)]) || self.sent.quiet_for() >= LISTEN {
            self.sent.burst.store(0, Relaxed);
        } else if self.sent.burst.fetch_add(1, Relaxed) + 1 >= LETTERS {
            std::thread::sleep(LISTEN);
            self.sent.burst.store(0, Relaxed);
        }
    }
}

fn not_allowed() -> PlatformError {
    PlatformError::Os("this app may not control the desktop. Allow it in the dialog".into())
}

enum Call {
    Move { stream: u32, x: f64, y: f64 },
    Button { button: i32, down: bool },
    Wheel { axis: u32, steps: i32 },
    Key { keysym: i32, down: bool },
}

impl Call {
    async fn send(&self, on: &Connection, session: &OwnedObjectPath) -> zbus::Result<()> {
        let (portal, o) = ((SERVICE, PATH, REMOTE), Options::new());
        match *self {
            Self::Move { stream, x, y } => {
                let body = (session, o, stream, x, y);
                call(on, portal, "NotifyPointerMotionAbsolute", &body).await
            }
            Self::Button { button, down } => {
                let body = (session, o, button, u32::from(down));
                call(on, portal, "NotifyPointerButton", &body).await
            }
            Self::Wheel { axis, steps } => {
                call(on, portal, "NotifyPointerAxisDiscrete", &(session, o, axis, steps)).await
            }
            Self::Key { keysym, down } => {
                let body = (session, o, keysym, u32::from(down));
                call(on, portal, "NotifyKeyboardKeysym", &body).await
            }
        }
    }
}

/// Up to Plasma 6.8, KDE moves by one pixel for each "step", and programs take
/// ten pixels for one step of a real wheel. Later versions do real steps.
fn notch(about_kwin: &str) -> i32 {
    let version = about_kwin.lines().find_map(|l| l.strip_prefix("KWin version: "));
    let mut numbers = version.unwrap_or_default().split('.').map(|n| n.trim().parse::<u32>());
    let mut next = || numbers.next().and_then(Result::ok).unwrap_or(0);
    // Before a release, its versions are called 6.8.80 and so on.
    if (next(), next(), next()) >= (6, 8, 80) { 1 } else { 10 }
}

fn add(
    calls: &mut Vec<Call>,
    streams: &[Stream],
    notch: i32,
    event: &InputEvent,
) -> Result<(), PlatformError> {
    // From linux/input-event-codes.h.
    let code = |b: &Button| match b {
        Button::Left => 0x110,
        Button::Right => 0x111,
        Button::Middle => 0x112,
    };
    match event {
        InputEvent::Move(p) => {
            let on = streams.iter().find(|s| s.area.contains(*p)).or(streams.first());
            let on = on.ok_or(PlatformError::Unsupported("no monitor is shared"))?;
            let (x, y) = (f64::from(p.x - on.area.x), f64::from(p.y - on.area.y));
            calls.push(Call::Move { stream: on.node, x, y });
        }
        InputEvent::Press(b) => calls.push(Call::Button { button: code(b), down: true }),
        InputEvent::Release(b) => calls.push(Call::Button { button: code(b), down: false }),
        InputEvent::Scroll { dx, dy } => {
            // The portal counts down and right as positive.
            for (axis, steps) in [(0, -dy), (1, *dx)] {
                if steps != 0 {
                    calls.push(Call::Wheel { axis, steps: steps * notch });
                }
            }
        }
        InputEvent::KeyDown(k) => calls.push(Call::Key { keysym: keys::keysym(*k), down: true }),
        InputEvent::KeyUp(k) => calls.push(Call::Key { keysym: keys::keysym(*k), down: false }),
        InputEvent::Char(c) => {
            for down in [true, false] {
                calls.push(Call::Key { keysym: keys::char_code(*c), down });
            }
        }
    }
    Ok(())
}

/// Portal methods answer through a signal on an object with a known name.
async fn request<B>(
    connection: &Connection,
    interface: &str,
    method: &str,
    body: impl FnOnce(Options<'static>) -> B,
    mut options: Options<'static>,
) -> Result<HashMap<String, OwnedVariant>, PlatformError>
where
    B: serde::Serialize + zbus::DynamicType + Sync,
{
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let token = format!("updraft{}_{}", std::process::id(), COUNT.fetch_add(1, Relaxed));
    let me = connection.unique_name().map(ToString::to_string).unwrap_or_default();
    let sender = me.trim_start_matches(':').replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");
    options.insert("handle_token", token.into());
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .member("Response")
        .path(path)
        .build()
        .map_err(os)?;
    let mut answers = MessageStream::for_match_rule(rule, connection, None).await.map_err(os)?;
    let _: OwnedObjectPath =
        call(connection, (SERVICE, PATH, interface), method, &body(options)).await.map_err(os)?;
    let answer = answers.next().await.ok_or_else(|| os("the portal is gone"))?.map_err(os)?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) =
        answer.body().deserialize().map_err(os)?;
    match code {
        0 => Ok(results),
        1 => Err(not_allowed()),
        _ => Err(os("the desktop did not give the permission")),
    }
}

async fn start(
    connection: &Connection,
    old_token: Option<String>,
) -> Result<(Session, Option<String>), PlatformError> {
    let made = request(
        connection,
        REMOTE,
        "CreateSession",
        |o| (o,),
        Options::from([("session_handle_token", "updraft".into())]),
    )
    .await?;
    let path: String = made
        .get("session_handle")
        .and_then(|v| v.try_clone().ok()?.try_into().ok())
        .ok_or_else(|| os("the portal gave no session"))?;
    let path = OwnedObjectPath::try_from(path).map_err(os)?;
    // 1 is the keyboard, 2 the pointer. Remember the answer until it is taken
    // back.
    let mut devices = Options::from([("types", 3u32.into()), ("persist_mode", 2u32.into())]);
    if let Some(token) = old_token {
        devices.insert("restore_token", token.into());
    }
    request(connection, REMOTE, "SelectDevices", |o| (path.clone(), o), devices).await?;
    // 1 means whole monitors.
    let sources = Options::from([("types", 1u32.into()), ("multiple", true.into())]);
    request(connection, CAST, "SelectSources", |o| (path.clone(), o), sources).await?;
    let started =
        request(connection, REMOTE, "Start", |o| (path.clone(), "", o), Options::new()).await?;
    let token = started.get("restore_token").and_then(|v| v.try_clone().ok()?.try_into().ok());
    let streams: Vec<(u32, HashMap<String, OwnedVariant>)> = started
        .get("streams")
        .and_then(|v| v.try_clone().ok()?.try_into().ok())
        .unwrap_or_default();
    let pair = |all: &HashMap<String, OwnedVariant>, name: &str| -> Option<(i32, i32)> {
        all.get(name)?.try_clone().ok()?.try_into().ok()
    };
    let streams: Vec<Stream> = streams
        .iter()
        .filter_map(|(node, all)| {
            let (w, h) = pair(all, "size")?;
            let (x, y) = pair(all, "position").unwrap_or_default();
            Some(Stream { node: *node, area: Rect::new(x, y, w, h) })
        })
        .collect();
    let devices: u32 =
        started.get("devices").and_then(|v| v.try_clone().ok()?.try_into().ok()).unwrap_or(0);
    if devices & 3 != 3 || streams.is_empty() {
        return Err(os("the dialog allowed only a part. The app needs the screen, the mouse and \
                       the keyboard"));
    }
    let about: String =
        call(connection, ("org.kde.KWin", "/KWin", "org.kde.KWin"), "supportInformation", &())
            .await
            .unwrap_or_default();
    Ok((Session { path, streams, notch: notch(&about) }, token))
}

async fn wait_for_end(connection: &Connection, session: &OwnedObjectPath) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Session")
        .member("Closed")
        .path(session)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, connection, None).await?;
    signals.next().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_reports_are_ours_only_as_often_as_we_sent_something() {
        let sent = Sent::new();
        let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
        pause(10);
        assert!(!sent.explains_input(), "nothing was sent yet");
        assert_eq!(sent.sure_after(), DELAY);
        sent.note(None);
        sent.note(Some(Instant::now()));
        pause(20);
        assert!(sent.explains_input(), "late, but expected");
        assert!(!sent.explains_input(), "the second one followed without a silence");
        assert!(sent.sure_after() > Duration::from_millis(38), "the computer is busy");
        assert!(sent.sure_after() < LISTEN, "there is always time to hear the user");
    }

    #[test]
    fn the_users_ctrl_is_told_apart_from_ours() {
        let sent = Sent::new();
        let ctrl = [InputEvent::KeyDown(Key::Ctrl), InputEvent::KeyUp(Key::Ctrl)];
        sent.note_modifiers(&ctrl);
        assert!(!sent.user_modifier(Key::Ctrl, true));
        assert!(!sent.user_modifier(Key::Ctrl, true), "said again because of another key");
        assert!(!sent.user_modifier(Key::Ctrl, false));
        assert!(sent.user_modifier(Key::Ctrl, true), "right after ours, and still noticed");
        assert!(sent.user_holds_modifier());
        assert!(!sent.user_modifier(Key::Ctrl, false));
        assert!(!sent.user_holds_modifier());
        // The user holds it while we press and release it: nothing changes.
        assert!(sent.user_modifier(Key::Ctrl, true));
        sent.note_modifiers(&ctrl);
        assert!(!sent.user_modifier(Key::Ctrl, false));
        assert!(sent.user_modifier(Key::Alt, true));
    }

    #[test]
    fn a_step_of_the_wheel_depends_on_the_version() {
        assert_eq!(notch("KWin Support\nKWin version: 6.6.7\nQt Version: 6.10"), 10);
        assert_eq!(notch("KWin version: 6.8.5"), 10);
        assert_eq!(notch("KWin version: 6.8.80"), 1);
        assert_eq!(notch("KWin version: 6.9.0"), 1);
        assert_eq!(notch("KWin version: 7.0"), 1);
        assert_eq!(notch(""), 10);
    }
}
