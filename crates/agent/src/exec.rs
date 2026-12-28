//! Carries out one action. Everything is checked again right before input is
//! sent, because the screen may have changed since the model saw it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use updraft_core::{Point, Rect};
use updraft_platform::{
    Button, Chord, Desktop, Element, GateClosed, InputEvent, InputGate, Key, Permit, PlatformError,
    UiTree,
};

use crate::{
    action::{Action, Condition, ConditionKind, Direction, Target},
    snapshot::Snapshot,
};

pub(crate) const READ_LIMIT: Duration = Duration::from_millis(900);
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExecError {
    #[error("stopped")]
    Interrupted,
    /// The target is not where the model saw it. The rest of the batch is off.
    #[error("the target changed: {0}")]
    Stale(String),
    #[error("{0}")]
    Invalid(String),
    /// Our bar lies on the target.
    #[error("the agent may not use its own windows")]
    Covered(Rect),
    #[error(transparent)]
    Platform(#[from] PlatformError),
}

impl From<GateClosed> for ExecError {
    fn from(e: GateClosed) -> Self {
        match e {
            GateClosed::Closed => Self::Interrupted,
            GateClosed::Platform(p) => Self::Platform(p),
        }
    }
}

/// A target found on the screen as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub element: Option<Element>,
    pub point: Point,
    pub outline: Rect,
}

/// The action's targets, and the screen they were found on.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub screen: UiTree,
    pub target: Option<Found>,
    /// Only for a drag.
    pub to: Option<Found>,
}

/// How pixels of an image map back to the desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageMap {
    pub id: String,
    pub area: Rect,
    pub width: u32,
    pub height: u32,
}

impl ImageMap {
    pub fn to_screen(&self, x: i32, y: i32) -> Option<Point> {
        let (w, h) = (i32::try_from(self.width).ok()?, i32::try_from(self.height).ok()?);
        if !(0..w).contains(&x) || !(0..h).contains(&y) {
            return None;
        }
        // The middle of the pixel, which matters after shrinking an image.
        let scale = |v: i32, from: i32, to: i32| {
            ((f64::from(v) + 0.5) * f64::from(to) / f64::from(from)).floor() as i32
        };
        Some(Point::new(
            self.area.x + scale(x, w, self.area.w),
            self.area.y + scale(y, h, self.area.h),
        ))
    }
}

#[derive(Clone)]
pub struct Executor {
    pub desktop: Arc<dyn Desktop>,
    pub gate: Arc<InputGate>,
    places: Arc<Mutex<Places>>,
}

/// Where everything was, to notice that something moves.
#[derive(Default)]
struct Places {
    of: HashMap<String, Rect>,
    /// The last time that something was at another place than before.
    moved: Option<Instant>,
}

impl Executor {
    pub fn new(desktop: Arc<dyn Desktop>, gate: Arc<InputGate>) -> Self {
        Self { desktop, gate, places: Arc::default() }
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the screen, and notes whether something moved since the last time.
    pub fn read(&self) -> Result<UiTree, PlatformError> {
        let tree = self.desktop.read_tree(READ_LIMIT)?;
        let mut places = self.places();
        if tree.elements.iter().any(|e| places.of.get(&e.key).is_some_and(|b| *b != e.bounds)) {
            places.moved = Some(Instant::now());
        }
        places.of = tree.elements.iter().map(|e| (e.key.clone(), e.bounds)).collect();
        Ok(tree)
    }

    /// Some apps tell late where things are. Waits until that is over, if
    /// something moved. Returns whether it had to wait. Blocking.
    pub fn rest(&self) -> bool {
        let Some(moved) = self.places().moved else { return false };
        let left = self.desktop.position_lag().saturating_sub(moved.elapsed());
        std::thread::sleep(left);
        !left.is_zero()
    }

    /// Finds the action's targets on the live screen. Blocking.
    pub fn resolve(
        &self,
        action: &Action,
        seen: &Snapshot,
        images: &[ImageMap],
    ) -> Result<Resolved, ExecError> {
        let (target, to) = match action {
            Action::Click { target, .. }
            | Action::Hover { target }
            | Action::Annotate { target, .. } => (Some(target), None),
            Action::Type { target, .. } | Action::Scroll { target, .. } => (target.as_ref(), None),
            Action::Drag { from, to } => (Some(from), Some(to)),
            _ => (None, None),
        };
        // Always read again. Some apps change without telling anyone, and a
        // click on the wrong thing costs more than this read.
        let mut screen = self.read()?;
        if target.is_some() && self.rest() {
            screen = self.read()?;
        }
        let find = |t: Option<&Target>| t.map(|t| self.find(t, seen, &screen, images)).transpose();
        Ok(Resolved { target: find(target)?, to: find(to)?, screen })
    }

    fn find(
        &self,
        target: &Target,
        seen: &Snapshot,
        screen: &UiTree,
        images: &[ImageMap],
    ) -> Result<Found, ExecError> {
        let found = match target {
            Target::Element { el } => {
                let old = seen
                    .element(*el)
                    .ok_or_else(|| ExecError::Stale(format!("{el} is not in {}", seen.id)))?;
                let now = screen
                    .elements
                    .iter()
                    .find(|e| e.key == old.key)
                    .filter(|e| e.role == old.role && e.name == old.name)
                    .ok_or_else(|| ExecError::Stale(format!("\"{}\" is gone", old.name)))?;
                if !now.enabled {
                    return Err(ExecError::Invalid(format!("\"{}\" is disabled", now.name)));
                }
                let outline = now
                    .bounds
                    .intersection(screen.window.bounds)
                    .ok_or_else(|| ExecError::Stale(format!("\"{}\" is out of view", now.name)))?;
                Found { element: Some(now.clone()), point: outline.center(), outline }
            }
            Target::Image { image, x, y } => {
                let map = images
                    .iter()
                    .find(|m| m.id == *image)
                    .ok_or_else(|| ExecError::Stale(format!("image {image} is too old")))?;
                let point = map.to_screen(*x, *y).ok_or_else(|| {
                    ExecError::Invalid(format!("{x}, {y} is outside image {image}"))
                })?;
                let live =
                    Snapshot { id: seen.id, tree: screen.clone(), changes: 0, allowed: true };
                Found {
                    element: live.element_at(point).cloned(),
                    point,
                    outline: Rect::new(point.x - 12, point.y - 12, 24, 24),
                }
            }
        };
        // Something else may lie on top: a pop-up, or one of our own windows.
        let top = self.desktop.window_at(found.point)?;
        if top.ours {
            return Err(ExecError::Covered(found.outline));
        }
        // A menu is its own window, but belongs to the same app.
        if top.handle != screen.window.handle && top.app != screen.window.app {
            return Err(ExecError::Stale(format!("{} is covering the target", top.app)));
        }
        Ok(found)
    }

    /// Sends the input. Blocking. Stops between any two events once the gate
    /// has closed.
    pub fn perform(&self, permit: Permit, action: &Action, at: &Resolved) -> Result<(), ExecError> {
        let send = |e: InputEvent| self.gate.send(permit, &e).map_err(ExecError::from);
        let need = |f: &Option<Found>| {
            f.as_ref().map(|f| f.point).ok_or_else(|| ExecError::Invalid("no target".into()))
        };
        if action.scrolls() {
            // The app itself may tell it too late.
            self.places().moved = Some(Instant::now());
        }
        match action {
            Action::Click { button, count, .. } => {
                self.click(permit, need(&at.target)?, *button, (*count).clamp(1, 3))
            }
            Action::Hover { .. } => send(InputEvent::Move(need(&at.target)?)),
            Action::Type { text, replace, .. } => {
                if let Some(target) = &at.target {
                    self.focus(permit, target)?;
                }
                if *replace {
                    self.chord(permit, &Chord { modifiers: vec![Key::Ctrl], key: Key::Char('a') })?;
                }
                if text.is_empty() && *replace {
                    return self.chord(permit, &Chord { modifiers: vec![], key: Key::Backspace });
                }
                for (i, line) in text.replace("\r\n", "\n").split(['\n', '\r']).enumerate() {
                    if i > 0 {
                        self.chord(permit, &Chord { modifiers: vec![], key: Key::Enter })?;
                    }
                    if !self.paste(permit, line)? {
                        line.chars().try_for_each(|c| send(InputEvent::Char(c)))?;
                    }
                }
                Ok(())
            }
            Action::Key { keys } => {
                let chord = keys.parse().map_err(|e| ExecError::Invalid(format!("{e}")))?;
                self.chord(permit, &chord)
            }
            Action::Scroll { direction, notches, .. } => {
                let middle = at.screen.window.bounds.center();
                send(InputEvent::Move(at.target.as_ref().map_or(middle, |t| t.point)))?;
                // Chrome ignores the wheel until it knows that the pointer is there.
                self.pause(permit, Duration::from_millis(40))?;
                let (dx, dy) = match direction {
                    Direction::Up => (0, 1),
                    Direction::Down => (0, -1),
                    Direction::Left => (-1, 0),
                    Direction::Right => (1, 0),
                };
                for _ in 0..(*notches).clamp(1, 50) {
                    send(InputEvent::Scroll { dx, dy })?;
                    self.pause(permit, Duration::from_millis(8))?;
                }
                Ok(())
            }
            Action::Drag { .. } => {
                let (from, to) = (need(&at.target)?, need(&at.to)?);
                send(InputEvent::Move(from))?;
                send(InputEvent::Press(Button::Left))?;
                // Apps start a drag only after they see the pointer move.
                for step in 1..=12 {
                    let part = |a: i32, b: i32| a + (b - a) * step / 12;
                    send(InputEvent::Move(Point::new(part(from.x, to.x), part(from.y, to.y))))?;
                    self.pause(permit, Duration::from_millis(12))?;
                }
                send(InputEvent::Release(Button::Left))
            }
            Action::OpenApp { name } => {
                self.allowed(permit)?;
                let before = self.desktop.active_window().map(|w| w.handle).ok();
                self.desktop.open_app(name)?;
                self.wait_for(permit, Duration::from_secs(5), || {
                    self.desktop.active_window().map(|w| w.handle).ok() != before
                })?;
                Ok(())
            }
            Action::OpenUrl { url } => {
                self.allowed(permit)?;
                Ok(self.desktop.open_url(url)?)
            }
            Action::Wait { r#for, timeout_ms } => {
                let limit = Duration::from_millis((*timeout_ms).min(30_000));
                self.wait_for(permit, limit, || {
                    self.desktop
                        .read_tree(READ_LIMIT)
                        .is_ok_and(|now| holds(r#for, &at.screen, &now) == Some(true))
                })?;
                Ok(())
            }
            Action::Annotate { .. } | Action::ClearAnnotations {} => Ok(()),
        }
    }

    fn allowed(&self, permit: Permit) -> Result<(), ExecError> {
        if self.gate.allows(permit) { Ok(()) } else { Err(ExecError::Interrupted) }
    }

    fn pause(&self, permit: Permit, time: Duration) -> Result<(), ExecError> {
        std::thread::sleep(time);
        self.allowed(permit)
    }

    /// Polls until `done`, or gives up quietly after `limit`.
    fn wait_for(
        &self,
        permit: Permit,
        limit: Duration,
        mut done: impl FnMut() -> bool,
    ) -> Result<bool, ExecError> {
        let start = Instant::now();
        loop {
            self.allowed(permit)?;
            if done() {
                return Ok(true);
            }
            if start.elapsed() >= limit {
                return Ok(false);
            }
            std::thread::sleep(POLL * 3);
        }
    }

    fn click(&self, permit: Permit, at: Point, button: Button, count: u8) -> Result<(), ExecError> {
        self.gate.send(permit, &InputEvent::Move(at))?;
        for _ in 0..count {
            let click = [InputEvent::Press(button), InputEvent::Release(button)];
            self.gate.send_all(permit, &click)?;
        }
        Ok(())
    }

    fn chord(&self, permit: Permit, chord: &Chord) -> Result<(), ExecError> {
        let down = chord.modifiers.iter().chain([&chord.key]);
        let up = [&chord.key].into_iter().chain(chord.modifiers.iter().rev());
        let events: Vec<InputEvent> = down
            .map(|k| InputEvent::KeyDown(*k))
            .chain(up.map(|k| InputEvent::KeyUp(*k)))
            .collect();
        Ok(self.gate.send_all(permit, &events)?)
    }

    /// For letters that the program cannot take as keys. Returns false if it can.
    fn paste(&self, permit: Permit, text: &str) -> Result<bool, ExecError> {
        self.allowed(permit)?;
        if text.is_ascii() {
            return Ok(false);
        }
        let Some(clip) = self.gate.lend_clipboard(text)? else { return Ok(false) };
        self.chord(permit, &Chord { modifiers: vec![Key::Ctrl], key: Key::Char('v') })?;
        if clip.taken() {
            return Ok(true);
        }
        Err(ExecError::Invalid("the program did not take the text".into()))
    }

    /// Clicks into a field and makes sure that it, and not another one, has the
    /// focus before a single character is typed.
    fn focus(&self, permit: Permit, target: &Found) -> Result<(), ExecError> {
        if target.element.as_ref().is_some_and(|e| e.focused) {
            return Ok(());
        }
        self.click(permit, target.point, Button::Left, 1)?;
        let Some(wanted) = &target.element else { return Ok(()) };
        let mut other = None;
        let ok = self.wait_for(permit, Duration::from_millis(400), || {
            let Ok(now) = self.desktop.read_tree(READ_LIMIT) else { return false };
            let focused = now.focused();
            other = focused.filter(|e| e.key != wanted.key && e.role.is_editable()).cloned();
            focused.is_some_and(|e| e.key == wanted.key)
        })?;
        // Some apps never report focus. Only a wrong field is a reason to stop.
        match other {
            Some(e) if !ok => {
                Err(ExecError::Stale(format!("\"{}\" has the focus instead", e.name)))
            }
            _ => Ok(()),
        }
    }

    /// Waits until the screen has been quiet for a moment. Returns false when
    /// it was still changing, or still loading, at the limit. Blocking.
    pub fn settle(&self, quiet: Duration, limit: Duration, stop: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        let mut last = (self.desktop.change_count(), Instant::now());
        loop {
            let now = self.desktop.change_count();
            if now != last.0 {
                last = (now, Instant::now());
            } else if last.1.elapsed() >= quiet {
                return true;
            }
            if start.elapsed() >= limit || stop() {
                return false;
            }
            std::thread::sleep(POLL);
        }
    }
}

/// `None` when there is nothing to check.
pub fn holds(condition: &Condition, before: &UiTree, now: &UiTree) -> Option<bool> {
    let value = condition.value.as_deref().unwrap_or_default().trim().to_lowercase();
    let named = |t: &UiTree| {
        t.elements.iter().any(|e| {
            e.name.to_lowercase().contains(&value)
                || e.value.as_ref().is_some_and(|v| v.to_lowercase().contains(&value))
        })
    };
    let needs_value = !matches!(condition.kind, ConditionKind::ScreenChanges | ConditionKind::None);
    if needs_value && value.is_empty() {
        return None;
    }
    Some(match condition.kind {
        ConditionKind::ElementAppears => named(now),
        ConditionKind::ElementGone => !named(now),
        ConditionKind::WindowTitleContains => now.window.title.to_lowercase().contains(&value),
        ConditionKind::ValueEquals => now
            .elements
            .iter()
            .any(|e| e.value.as_ref().is_some_and(|v| v.trim().to_lowercase() == value)),
        ConditionKind::ScreenChanges => {
            now.window != before.window || now.elements != before.elements || now.url != before.url
        }
        ConditionKind::None => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_points_map_back_exactly() {
        let map = ImageMap {
            id: "i1".into(),
            area: Rect::new(-1920, 100, 1920, 1080),
            width: 960,
            height: 540,
        };
        assert_eq!(map.to_screen(0, 0), Some(Point::new(-1919, 101)));
        assert_eq!(map.to_screen(959, 539), Some(Point::new(-1, 1179)));
        assert_eq!(map.to_screen(960, 0), None);
        assert_eq!(map.to_screen(-1, 0), None);
        let same =
            ImageMap { id: "i2".into(), area: Rect::new(5, 6, 100, 50), width: 100, height: 50 };
        assert_eq!(same.to_screen(10, 20), Some(Point::new(15, 26)));
    }
}
