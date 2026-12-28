//! Reads what is inside a window from the accessibility bus (AT-SPI). Every
//! element is several small questions to the other program, so many are asked at
//! the same time, and hidden parts are left out.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde::{Serialize, de::DeserializeOwned};
use updraft_core::{Point, Rect};
use updraft_platform::{Element, PlatformError, Role, UiTree};
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Type};

use crate::{
    bus::{Bus, CALL, call, os},
    kwin::Window,
};

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";
/// More than this is a very large page. The rest is left out and marked.
const MAX_ELEMENTS: usize = 3000;
/// Lists longer than this are read only where they are visible.
const LONG_LIST: i32 = 200;
/// Spreadsheets answer slowly.
const MAX_CELLS: usize = 250;
/// Enough to see what a field contains.
const MAX_TEXT: i32 = 2000;
const MAX_DEPTH: usize = 80;
const AT_ONCE: usize = 96;
/// Chrome and programs made with it need this to build their first tree.
const WAKE_UP: Duration = Duration::from_millis(350);
/// Positions relative to the window. Programs on Wayland do not know where
/// their window is.
const IN_WINDOW: u32 = 1;

/// An element: the program's name on the bus, and the element's path.
type Ref = (String, OwnedObjectPath);

// Numbers from atspi-constants.h.
mod state {
    pub const ACTIVE: u32 = 1;
    pub const CHECKED: u32 = 4;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const FOCUSED: u32 = 12;
    pub const PRESSED: u32 = 20;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const CHECKABLE: u32 = 41;
}
const SCROLL_PANE: u32 = 49;
const PASSWORD_TEXT: u32 = 40;
const TABLE: u32 = 55;
const TOGGLE_BUTTON: u32 = 62;
const DOCUMENT_FRAME: u32 = 82;
const DOCUMENT_WEB: u32 = 95;

fn role(number: u32, editable: bool) -> Role {
    match number {
        43 | 62 | 129 => Role::Button,
        7 | 130 => Role::CheckBox,
        11 => Role::ComboBox,
        12 | 40 | 52 | 76 | 77 | 79 => Role::Edit,
        60 => Role::Terminal,
        82 | 92..=96 => Role::Document,
        61 if editable => Role::Edit,
        88 => Role::Link,
        13 | 32 => Role::ListItem,
        8 | 33 | 35 | 45 | 59 => Role::MenuItem,
        44 => Role::RadioButton,
        15 | 51 => Role::Slider,
        37 => Role::Tab,
        91 => Role::TreeItem,
        10 | 47 | 56..=58 => Role::Cell,
        6 | 18 | 26 | 27 | 80 | 100 => Role::Image,
        29 | 61 | 64 | 73 | 81 | 83 | 97 | 105 | 113 | 116 | 122..=124 => Role::Text,
        42 | 103 => Role::Progress,
        16
        | 20
        | 22..=24
        | 28
        | 30
        | 31
        | 34
        | 36
        | 38
        | 39
        | 41
        | 46
        | 49
        | 53..=55
        | 63
        | 65
        | 66
        | 68
        | 69
        | 71
        | 72
        | 85
        | 87
        | 90
        | 98
        | 99
        | 104
        | 109
        | 110 => Role::Group,
        _ if editable => Role::Edit,
        _ => Role::Other,
    }
}

/// Text that belongs to the element itself, where the name is often empty.
fn has_own_text(number: u32) -> bool {
    matches!(number, 29 | 32 | 56 | 61 | 73 | 81 | 83 | 85 | 105 | 116 | 122..=124)
}

fn is_long(number: u32) -> bool {
    matches!(number, 31 | 55 | 65 | 66 | 98)
}

pub(crate) struct Reader {
    a11y: Connection,
    changes: Arc<AtomicU64>,
    /// The program in front. Only its changes count.
    front: Arc<Mutex<Option<String>>>,
    pids: Arc<Mutex<HashMap<String, u32>>>,
    /// Programs that were read before.
    awake: Arc<Mutex<HashSet<String>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reader {
    pub fn start(bus: &Bus) -> Result<Self, PlatformError> {
        let session = bus.session.clone();
        let a11y = bus
            .wait(CALL, async move {
                let service = ("org.a11y.Bus", "/org/a11y/bus");
                // Programs publish their content only while somebody reads it.
                let on = ("org.a11y.Status", "IsEnabled", zbus::Variant::from(true));
                let properties = (service.0, service.1, "org.freedesktop.DBus.Properties");
                call::<_, ()>(&session, properties, "Set", &on).await?;
                let bus = (service.0, service.1, "org.a11y.Bus");
                let address: String = call(&session, bus, "GetAddress", &()).await?;
                zbus::connection::Builder::address(address.as_str()).build().await
            })?
            .map_err(|e| os(format!("the accessibility service does not work: {e}")))?;
        let (changes, front) = (Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(None)));
        let (connection, count, only) = (a11y.clone(), changes.clone(), front.clone());
        bus.spawn(async move {
            if let Err(e) = count_changes(&connection, &count, &only).await {
                tracing::warn!("changes on the screen are not reported: {e}");
            }
        });
        Ok(Self { a11y, changes, front, pids: Arc::default(), awake: Arc::default() })
    }

    pub fn changes(&self) -> u64 {
        self.changes.load(Relaxed)
    }

    pub fn read(
        &self,
        bus: &Bus,
        front: &Window,
        windows: &[Window],
        limit: Duration,
    ) -> Result<UiTree, PlatformError> {
        let walk = Arc::new(Walk::new(self.a11y.clone(), front));
        let (job, awake) = (walk.clone(), self.awake.clone());
        let state = (self.front.clone(), self.pids.clone());
        let (window, windows) = (front.clone(), windows.to_vec());
        // A little early, so that what was found is still returned in time.
        let inner = limit.saturating_sub(Duration::from_millis(15));
        let app = front.app.clone();
        bus.wait(limit, async move {
            let work = async {
                let Some(name) = program(&job.bus, &state.1, &window).await? else {
                    // It has no accessibility at all. A picture has to do.
                    return Ok(());
                };
                *lock(&state.0) = Some(name.clone());
                if job.wake(&name).await && lock(&awake).insert(name.clone()) {
                    tokio::time::sleep(WAKE_UP).await;
                }
                job.windows(&name, &window, &windows).await
            };
            match tokio::time::timeout(inner, work).await {
                Ok(Err(e)) => tracing::debug!("a window could not be read: {e}"),
                Ok(Ok(())) => return,
                Err(_) => {}
            }
            job.partial.store(true, Relaxed);
        })
        .map_err(|_| PlatformError::AppHung { app: app.clone() })?;
        let partial = walk.partial.load(Relaxed);
        let mut found = std::mem::take(&mut *lock(&walk.found));
        if found.is_empty() && partial {
            return Err(PlatformError::AppHung { app });
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        let elements = found.into_iter().map(|(_, e)| e).collect();
        Ok(UiTree { window: front.info(), elements, url: lock(&walk.url).take(), partial })
    }
}

async fn count_changes(
    a11y: &Connection,
    count: &AtomicU64,
    front: &Mutex<Option<String>>,
) -> zbus::Result<()> {
    let registry = (REGISTRY, "/org/a11y/atspi/registry", REGISTRY);
    for event in [
        "object:children-changed",
        "object:state-changed",
        "object:text-changed",
        "object:property-change",
        "object:bounds-changed",
        "object:visible-data-changed",
        "object:selection-changed",
        "document:load-complete",
    ] {
        call::<_, ()>(a11y, registry, "RegisterEvent", &(event, Vec::<String>::new(), "")).await?;
    }
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path_namespace("/org/a11y/atspi/accessible")
        .build()?;
    let mut events = MessageStream::for_match_rule(rule, a11y, None).await?;
    while let Some(event) = events.next().await {
        let event = event?;
        let sender = event.header().sender().map(ToString::to_string);
        if lock(front).as_ref().is_none_or(|f| Some(f) == sender.as_ref()) {
            count.fetch_add(1, Relaxed);
        }
    }
    Ok(())
}

/// The program that owns a window, by its process. Programs in a sandbox have
/// another process number here, so those are found by the title.
async fn program(
    a11y: &Connection,
    pids: &Mutex<HashMap<String, u32>>,
    window: &Window,
) -> zbus::Result<Option<String>> {
    let root = (REGISTRY, ROOT, ACCESSIBLE);
    let all: Vec<Ref> = call(a11y, root, "GetChildren", &()).await?;
    let known = lock(pids).clone();
    let pid_of = |name: String| {
        let known = known.get(&name).copied();
        async move {
            let bus = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
            let pid = match known {
                Some(pid) => pid,
                None => call(a11y, bus, "GetConnectionUnixProcessID", &name).await.unwrap_or(0),
            };
            (name, pid)
        }
    };
    let found: Vec<(String, u32)> =
        futures_util::future::join_all(all.into_iter().map(|(name, _)| pid_of(name))).await;
    lock(pids).clone_from(&found.iter().cloned().collect());
    if let Some((name, _)) = found.iter().find(|(_, pid)| *pid == window.pid) {
        return Ok(Some(name.clone()));
    }
    let titled = found.iter().map(|(name, _)| async move {
        let children: Vec<Ref> =
            call(a11y, (name, ROOT, ACCESSIBLE), "GetChildren", &()).await.unwrap_or_default();
        for child in children {
            if property::<String>(a11y, &child, ACCESSIBLE, "Name").await.ok().as_ref()
                == Some(&window.title)
            {
                return Some(name.clone());
            }
        }
        None
    });
    // A stuck program must not use up the time of all others.
    let search = futures_util::future::join_all(titled);
    let found = tokio::time::timeout(Duration::from_millis(300), search).await;
    Ok(found.unwrap_or_default().into_iter().flatten().next())
}

async fn ask<B, R>(
    a11y: &Connection,
    (name, path): &Ref,
    interface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: Serialize + Type + Sync,
    R: DeserializeOwned + Type,
{
    call(a11y, (name, path.as_str(), interface), method, body).await
}

async fn property<T: TryFrom<OwnedVariant>>(
    a11y: &Connection,
    of: &Ref,
    interface: &str,
    name: &str,
) -> zbus::Result<T> {
    let value: OwnedVariant =
        ask(a11y, of, "org.freedesktop.DBus.Properties", "Get", &(interface, name)).await?;
    T::try_from(value).map_err(|_| zbus::Error::InvalidReply)
}

/// Turns positions inside a window into positions on the desktop.
#[derive(Debug, Clone, Copy)]
struct Place {
    from: Rect,
    to: Rect,
}

impl Place {
    /// `whole` is the outermost element as the program itself counts it. Some
    /// programs include the shadow around the window, and some do not.
    fn new(whole: Rect, window: &Window) -> Self {
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        let same = |to: &Rect| near(to.w, whole.w) && near(to.h, whole.h);
        if let Some(to) = [window.client, window.buffer].into_iter().find(same) {
            return Self { from: Rect::new(whole.x, whole.y, to.w, to.h), to };
        }
        // An old X11 program counts in real pixels, the desktop does not. Then
        // both sides are larger by the same factor.
        let (w, h) = (whole.w as f32, whole.h as f32);
        let factor = |to: Rect| (w / to.w.max(1) as f32, h / to.h.max(1) as f32);
        let (x, y) = factor(window.client);
        let to = window.client;
        if (x - y).abs() < 0.02 && x > 1.0 {
            return Self { from: whole, to };
        }
        Self { from: Rect::new(whole.x, whole.y, to.w, to.h), to }
    }

    /// On a scaled screen, Chrome counts its own buttons in desktop units but
    /// everything inside a page in real pixels, also the way from the corner of
    /// the window. Its size of the page itself can be out of date. So take what
    /// fits better to the panel around the page.
    fn for_page(self, page: Rect, panel: Rect, scale: f64) -> Self {
        let times = |v: i32| (f64::from(v) * scale).round() as i32;
        let large = |r: Rect| Rect::new(times(r.x), times(r.y), times(r.w), times(r.h));
        let off = |a: Rect| {
            let parts = [a.x - page.x, a.y - page.y, a.w - page.w, a.h - page.h];
            parts.iter().map(|v| v.abs()).sum::<i32>()
        };
        if off(large(panel)) < off(panel) {
            return Self { from: large(self.from), to: self.to };
        }
        self
    }

    fn in_window(&self, p: Point) -> Point {
        let back = Self { from: self.to, to: self.from };
        let r = back.on_desktop(Rect::new(p.x, p.y, 0, 0));
        Point::new(r.x, r.y)
    }

    fn on_desktop(&self, r: Rect) -> Rect {
        let scale = |v: i32, from: i32, to: i32| {
            if from == to || from <= 0 {
                v
            } else {
                (f64::from(v) * f64::from(to) / f64::from(from)).round() as i32
            }
        };
        let (w, h) = (self.from.w, self.from.h);
        let x = |v| scale(v, w, self.to.w);
        let y = |v| scale(v, h, self.to.h);
        Rect::new(
            self.to.x + x(r.x - self.from.x),
            self.to.y + y(r.y - self.from.y),
            x(r.w),
            y(r.h),
        )
    }
}

/// One element to look at.
struct Step {
    at: Ref,
    /// The position in the tree, for the order of the result.
    order: Vec<u32>,
    place: Place,
    /// The parent, as the program counts it.
    parent: Rect,
    /// What the scrolling parents leave visible.
    clip: Rect,
}

struct Walk {
    bus: Connection,
    window: Rect,
    /// Pixels for one desktop unit.
    scale: f64,
    found: Mutex<Vec<(Vec<u32>, Element)>>,
    url: Mutex<Option<String>>,
    partial: AtomicBool,
}

struct Facts {
    states: Vec<u32>,
    role: u32,
    name: String,
    bounds: Rect,
    children: i32,
}

impl Facts {
    fn is(&self, state: u32) -> bool {
        let word = (state / 32) as usize;
        self.states.get(word).is_some_and(|w| w >> (state % 32) & 1 == 1)
    }

    /// WebKit puts its pages into a few elements that never say that they can be
    /// seen, although their only child can.
    fn is_wrapper(&self) -> bool {
        let silent = self.states.iter().all(|w| *w == 0);
        self.children == 1 && (silent || self.role == SCROLL_PANE)
    }
}

impl Walk {
    fn new(bus: Connection, window: &Window) -> Self {
        Self {
            bus,
            window: window.frame,
            scale: window.scale,
            found: Mutex::default(),
            url: Mutex::default(),
            partial: AtomicBool::new(false),
        }
    }

    /// Chrome publishes only its window until somebody asks for the attributes
    /// of it. Tells whether this is such a program.
    async fn wake(&self, name: &str) -> bool {
        let Ok(path) = OwnedObjectPath::try_from(ROOT) else { return false };
        let app = (name.to_owned(), path);
        let toolkit =
            property::<String>(&self.bus, &app, "org.a11y.atspi.Application", "ToolkitName").await;
        if toolkit.ok().as_deref() != Some("Chromium") {
            return false;
        }
        let tops: Vec<Ref> =
            ask(&self.bus, &app, ACCESSIBLE, "GetChildren", &()).await.unwrap_or_default();
        for top in tops {
            let attributes: zbus::Result<HashMap<String, String>> =
                ask(&self.bus, &top, ACCESSIBLE, "GetAttributes", &()).await;
            if let Err(e) = attributes {
                tracing::debug!("a browser window did not answer: {e}");
            }
        }
        true
    }

    async fn windows(&self, name: &str, front: &Window, all: &[Window]) -> zbus::Result<()> {
        let path = OwnedObjectPath::try_from(ROOT)?;
        let app = (name.to_owned(), path);
        let tops: Vec<Ref> = ask(&self.bus, &app, ACCESSIBLE, "GetChildren", &()).await?;
        let mut facts: Vec<(Ref, Facts)> = Vec::new();
        for top in tops {
            if let Ok(f) = self.facts(&top).await {
                facts.push((top, f));
            }
        }
        // The title is the best sign, but two windows can have the same one, and
        // programs change it a moment later than KWin.
        let signs = |f: &Facts| {
            let titled = !f.name.is_empty() && front.title == f.name;
            [titled, fits(front, f), f.is(state::ACTIVE), f.is(state::SHOWING)]
        };
        let best = facts.iter().map(|(_, f)| signs(f)).max().filter(|s| s.contains(&true));
        let main = best.and_then(|best| facts.iter().position(|(_, f)| signs(f) == best));
        let mut steps = Vec::new();
        for (i, (top, f)) in facts.into_iter().enumerate() {
            let window = if Some(i) == main {
                front
            } else if let Some(popup) = f
                .is(state::SHOWING)
                .then(|| all.iter().rev().find(|w| w.popup && w.pid == front.pid && fits(w, &f)))
                .flatten()
            {
                popup
            } else {
                continue;
            };
            let place = Place::new(f.bounds, window);
            let order = vec![u32::from(Some(i) == main), i as u32];
            steps.push(Step { at: top, order, place, parent: f.bounds, clip: window.frame });
        }
        self.walk(steps).await;
        Ok(())
    }

    async fn walk(&self, start: Vec<Step>) {
        let mut waiting = start;
        let mut running: FuturesUnordered<BoxFuture<'_, Vec<Step>>> = FuturesUnordered::new();
        loop {
            while running.len() < AT_ONCE
                && let Some(step) = waiting.pop()
            {
                running.push(Box::pin(self.visit(step)));
            }
            let Some(next) = running.next().await else { return };
            waiting.extend(next);
            if lock(&self.found).len() >= MAX_ELEMENTS {
                self.partial.store(true, Relaxed);
                return;
            }
        }
    }

    async fn facts(&self, at: &Ref) -> zbus::Result<Facts> {
        let bus = &self.bus;
        let (states, role, name, bounds, children) = tokio::join!(
            ask::<_, Vec<u32>>(bus, at, ACCESSIBLE, "GetState", &()),
            ask::<_, u32>(bus, at, ACCESSIBLE, "GetRole", &()),
            property::<String>(bus, at, ACCESSIBLE, "Name"),
            ask::<_, (i32, i32, i32, i32)>(bus, at, COMPONENT, "GetExtents", &IN_WINDOW),
            property::<i32>(bus, at, ACCESSIBLE, "ChildCount"),
        );
        let (x, y, w, h) = bounds.unwrap_or_default();
        Ok(Facts {
            states: states?,
            role: role?,
            name: name.unwrap_or_default(),
            bounds: Rect::new(x, y, w, h),
            children: children.unwrap_or(0),
        })
    }

    /// Notes one element and returns its children. Elements that vanish while
    /// we read are left out.
    async fn visit(&self, step: Step) -> Vec<Step> {
        let Ok(f) = self.facts(&step.at).await else { return Vec::new() };
        if !f.is(state::SHOWING) && !f.is_wrapper() {
            return Vec::new();
        }
        let place = match f.role {
            DOCUMENT_FRAME | DOCUMENT_WEB => step.place.for_page(f.bounds, step.parent, self.scale),
            _ => step.place,
        };
        let bounds = place.on_desktop(f.bounds);
        let visible = bounds.intersection(step.clip);
        // Some groups have no size of their own, but visible children.
        let has_size = f.bounds.w > 0 && f.bounds.h > 0;
        if has_size && visible.is_none() {
            return Vec::new();
        }
        let password = f.role == PASSWORD_TEXT;
        let editable = f.is(state::EDITABLE);
        let kind = match f.role {
            // A switch on a page. An ordinary button that stays down is not
            // marked like this.
            TOGGLE_BUTTON if f.is(state::CHECKABLE) => Role::CheckBox,
            other => role(other, editable),
        };
        if has_size && f.is(state::SHOWING) {
            let element = self.element(&step.at, &f, kind, password, bounds).await;
            lock(&self.found).push((step.order.clone(), element));
        }
        if password || f.children <= 0 || step.order.len() > MAX_DEPTH {
            return Vec::new();
        }
        // Only these cut off their content.
        let clips = matches!(f.role, 49 | 55 | 65 | 66 | 68 | 82 | 95 | 98) || is_long(f.role);
        let clip = if clips { visible.unwrap_or(step.clip) } else { step.clip };
        let children = if f.children > LONG_LIST && is_long(f.role) {
            self.visible_children(&step.at, &f, &place, clip).await
        } else {
            ask(&self.bus, &step.at, ACCESSIBLE, "GetChildren", &()).await.unwrap_or_default()
        };
        let next = |(i, at): (usize, Ref)| {
            let mut order = step.order.clone();
            order.push(i as u32);
            Step { at, order, place, parent: f.bounds, clip }
        };
        children.into_iter().enumerate().map(next).collect()
    }

    /// Asks what is at some points of a long list or a large table, instead of
    /// for thousands of rows that nobody can see.
    async fn visible_children(&self, at: &Ref, f: &Facts, place: &Place, clip: Rect) -> Vec<Ref> {
        self.partial.store(true, Relaxed);
        let area = place.on_desktop(f.bounds).intersection(clip).unwrap_or(clip);
        let down = (0..area.h / 12).map(|i| Point::new(area.x + area.w / 4, area.y + 6 + i * 12));
        let rows = self.at_points(at, place, down.collect()).await;
        if f.role != TABLE {
            return rows;
        }
        let across = (0..area.w / 24).map(|i| Point::new(area.x + 12 + i * 24, area.center().y));
        let columns = self.at_points(at, place, across.collect()).await;
        let (rows, columns) =
            tokio::join!(self.centers(&rows, place), self.centers(&columns, place));
        // Row by row from the top, so that the limit cuts off the bottom.
        let cells = rows.iter().flat_map(|r| columns.iter().map(|c| Point::new(c.x, r.y)));
        let cells = cells.filter(|p| area.contains(*p)).take(MAX_CELLS).collect();
        self.at_points(at, place, cells).await
    }

    async fn at_points(&self, at: &Ref, place: &Place, points: Vec<Point>) -> Vec<Ref> {
        let asks = points.into_iter().map(|p| {
            let p = place.in_window(p);
            let body = (p.x, p.y, IN_WINDOW);
            async move {
                ask::<_, Ref>(&self.bus, at, COMPONENT, "GetAccessibleAtPoint", &body).await.ok()
            }
        });
        let mut found: Vec<Ref> = Vec::new();
        for child in futures_util::future::join_all(asks).await.into_iter().flatten() {
            if child != *at && !child.1.as_str().ends_with("/null") && !found.contains(&child) {
                found.push(child);
            }
        }
        found
    }

    async fn centers(&self, all: &[Ref], place: &Place) -> Vec<Point> {
        let asks = all.iter().map(|at| async move {
            ask::<_, (i32, i32, i32, i32)>(&self.bus, at, COMPONENT, "GetExtents", &IN_WINDOW).await
        });
        let all = futures_util::future::join_all(asks).await;
        all.into_iter()
            .flatten()
            .map(|(x, y, w, h)| place.on_desktop(Rect::new(x, y, w, h)).center())
            .collect()
    }

    /// Some programs refuse an end behind the end of the text.
    async fn text(&self, at: &Ref, limit: i32) -> String {
        let length = property::<i32>(&self.bus, at, TEXT, "CharacterCount").await.unwrap_or(0);
        if length <= 0 {
            return String::new();
        }
        let text = ask::<_, String>(&self.bus, at, TEXT, "GetText", &(0, length.min(limit))).await;
        text.map(|t| own_text(&t)).unwrap_or_default()
    }

    async fn element(
        &self,
        at: &Ref,
        f: &Facts,
        kind: Role,
        password: bool,
        bounds: Rect,
    ) -> Element {
        let bus = &self.bus;
        let mut name = f.name.trim().to_owned();
        let mut value = None;
        // Never even asked for on a password field.
        if !password {
            if kind.is_editable() && !matches!(f.role, DOCUMENT_FRAME | DOCUMENT_WEB) {
                value = Some(self.text(at, MAX_TEXT).await);
            } else if matches!(kind, Role::Slider | Role::Progress) {
                let v = property::<f64>(bus, at, "org.a11y.atspi.Value", "CurrentValue").await;
                value = v.ok().map(|v| format!("{v}"));
            } else if kind == Role::Cell && !name.is_empty() {
                // A spreadsheet names the place, and the text is the content.
                value = Some(self.text(at, 500).await).filter(|t| !t.is_empty() && *t != name);
            } else if name.is_empty() && has_own_text(f.role) {
                name = self.text(at, 500).await;
            }
        }
        if name.is_empty() && kind.is_interactive() {
            let hint = property::<String>(bus, at, ACCESSIBLE, "Description").await;
            hint.unwrap_or_default().trim().clone_into(&mut name);
        }
        if matches!(f.role, DOCUMENT_FRAME | DOCUMENT_WEB) {
            let all: HashMap<String, String> =
                ask(bus, at, "org.a11y.atspi.Document", "GetAttributes", &())
                    .await
                    .unwrap_or_default();
            // Chrome has its own name for it.
            let url = ["DocURL", "URI"].into_iter().find_map(|name| all.get(name).cloned());
            if let Some(url) = url.filter(|u| !u.is_empty()) {
                // The outer page. Frames inside it come later in the tree, but
                // may answer first.
                let mut known = lock(&self.url);
                if known.is_none() || bounds.contains(self.window.center()) {
                    *known = Some(url);
                }
            }
        }
        let on = f.is(state::CHECKED) || (f.role == TOGGLE_BUTTON && f.is(state::PRESSED));
        Element {
            key: format!("{}{}", at.0, at.1),
            role: kind,
            name,
            value,
            bounds,
            enabled: f.is(state::ENABLED) || f.is(state::SENSITIVE),
            focused: f.is(state::FOCUSED),
            selected: f.is(state::SELECTED) || on,
            password,
        }
    }
}

/// Without the marks that stand for the elements inside the text.
fn own_text(text: &str) -> String {
    text.replace('\u{fffc}', "").trim_end_matches('\n').to_owned()
}

/// A menu has no other link to its window than the size.
fn fits(w: &Window, f: &Facts) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    [w.client, w.buffer].iter().any(|r| near(r.w, f.bounds.w) && near(r.h, f.bounds.h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(client: Rect, buffer: Rect) -> Window {
        Window {
            handle: 1,
            id: String::new(),
            title: String::new(),
            app: String::new(),
            class: String::new(),
            pid: 1,
            frame: client,
            client,
            buffer,
            scale: 1.25,
            active: true,
            popup: false,
            shell: false,
            ours: false,
        }
    }

    #[test]
    fn a_page_on_a_scaled_screen_counts_in_pixels() {
        // Measured in Chrome 158.
        let client = Rect::new(258, 31, 1018, 802);
        let window = window(client, Rect::new(242, 21, 1050, 844));
        let place = Place::new(Rect::new(0, 0, 1050, 844), &window);
        let panel = Rect::new(16, 97, 1018, 715);
        let page = Rect::new(20, 121, 1273, 894);
        // The page was there before the window got its size.
        let old = Rect::new(20, 121, 1600, 1000);
        for (page, button) in [
            (panel, Rect::new(316, 297, 120, 40)),
            (page, Rect::new(395, 371, 150, 50)),
            (old, Rect::new(395, 371, 150, 50)),
        ] {
            let b = place.for_page(page, panel, 1.25).on_desktop(button);
            assert_eq!(b, Rect::new(558, 318, 120, 40));
        }
        // A frame inside a page counts like the page.
        let inside =
            place.for_page(Rect::new(30, 200, 400, 300), Rect::new(29, 199, 402, 302), 1.25);
        assert_eq!(inside.from, place.from);
        assert_eq!(place.for_page(page, page, 1.0).from, place.from);
    }

    #[test]
    fn positions_follow_the_window_its_shadow_and_old_programs() {
        let client = Rect::new(100, 50, 800, 600);
        let plain = window(client, client);
        let place = |w: i32, h: i32, win: &Window| Place::new(Rect::new(0, 0, w, h), win);
        let spot = Rect::new(10, 20, 30, 40);
        assert_eq!(place(800, 600, &plain).on_desktop(spot), Rect::new(110, 70, 30, 40));
        // Draws its own shadow and counts from the edge of that.
        let shadow = window(client, Rect::new(85, 41, 830, 640));
        assert_eq!(place(830, 640, &shadow).on_desktop(spot), Rect::new(95, 61, 30, 40));
        // An X11 program at 125 %.
        let pixels = place(1000, 750, &plain).on_desktop(Rect::new(500, 375, 50, 25));
        assert_eq!(pixels, Rect::new(500, 350, 40, 20));
        assert_eq!(place(1000, 750, &plain).in_window(Point::new(500, 350)), Point::new(500, 375));
        // A size that means nothing changes nothing.
        assert_eq!(place(700, 10, &plain).on_desktop(spot), Rect::new(110, 70, 30, 40));
    }

    #[test]
    fn states_are_read_from_both_words() {
        let f = Facts {
            states: vec![1 << state::SHOWING, 1 << 9],
            role: 0,
            name: String::new(),
            bounds: Rect::new(0, 0, 0, 0),
            children: 0,
        };
        assert!(f.is(state::SHOWING) && f.is(41) && !f.is(state::FOCUSED));
    }

    #[test]
    fn a_text_field_is_a_field_only_when_it_can_be_edited() {
        assert_eq!(role(61, true), Role::Edit);
        assert_eq!(role(61, false), Role::Text);
        assert_eq!(role(PASSWORD_TEXT, true), Role::Edit);
        assert_eq!(role(23, false), Role::Group);
    }
}
