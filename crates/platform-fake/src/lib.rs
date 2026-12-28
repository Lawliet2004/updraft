//! A scripted desktop for tests. It has windows, elements that react to clicks
//! and typing, slow loading, moving targets, hangs and an administrator window.
//! It records every input event that reaches it.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use updraft_core::{Point, Rect};
use updraft_platform::{
    Capture, CaptureArea, Clip, Desktop, Element, Frame, InputEvent, InputSink, Key, PlatformError,
    Role, UiTree, WindowInfo,
};

/// What a click on an element, or Enter inside it, does to the desktop.
pub type Effect = Arc<dyn Fn(&mut World) + Send + Sync>;

#[derive(Clone)]
pub struct Widget {
    pub element: Element,
    pub on_click: Option<Effect>,
    pub on_enter: Option<Effect>,
}

impl Widget {
    pub fn new(key: &str, role: Role, name: &str, bounds: Rect) -> Self {
        Self {
            element: Element {
                key: key.into(),
                role,
                name: name.into(),
                value: role.is_editable().then(String::new),
                bounds,
                enabled: true,
                focused: false,
                selected: false,
                password: false,
            },
            on_click: None,
            on_enter: None,
        }
    }

    pub fn password(mut self) -> Self {
        self.element.password = true;
        self.element.value = None;
        self
    }

    pub fn focused(mut self) -> Self {
        self.element.focused = true;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut World) + Send + Sync + 'static) -> Self {
        self.on_click = Some(Arc::new(f));
        self
    }

    pub fn on_enter(mut self, f: impl Fn(&mut World) + Send + Sync + 'static) -> Self {
        self.on_enter = Some(Arc::new(f));
        self
    }
}

#[derive(Clone)]
pub struct FakeWindow {
    pub info: WindowInfo,
    pub widgets: Vec<Widget>,
    pub url: Option<String>,
    pub elevated: bool,
    /// Reading the tree takes this long.
    pub hang: Duration,
}

impl FakeWindow {
    pub fn new(handle: u64, app: &str, title: &str, bounds: Rect) -> Self {
        Self {
            info: WindowInfo { handle, title: title.into(), app: app.into(), bounds, ours: false },
            widgets: Vec::new(),
            url: None,
            elevated: false,
            hang: Duration::ZERO,
        }
    }

    pub fn with(mut self, widget: Widget) -> Self {
        self.widgets.push(widget);
        self
    }
}

/// Everything on the fake screen. The last window is in front.
#[derive(Default)]
pub struct World {
    pub windows: Vec<FakeWindow>,
    pub events: Vec<InputEvent>,
    pub opened: Vec<String>,
    /// Apps that `open_app` can find.
    pub installed: Vec<FakeWindow>,
    pub secure_desktop: bool,
    /// Our own bar: above everything, without the keyboard.
    pub bar: Option<WindowInfo>,
    /// Letters outside of ASCII only arrive with Ctrl+V.
    pub needs_paste: bool,
    /// Moved elements are reported this late.
    pub position_lag: Duration,
    /// What the user copied, or for a moment what the agent types.
    pub clipboard: String,
    pointer: Option<Point>,
    held: Vec<Key>,
    pressed_at: Option<Point>,
    changes: u64,
    later: Vec<(Instant, Effect)>,
}

impl World {
    /// Runs `f` after a delay, like a page that is still loading.
    pub fn after(&mut self, delay: Duration, f: impl Fn(&mut World) + Send + Sync + 'static) {
        self.later.push((Instant::now() + delay, Arc::new(f)));
    }

    pub fn front(&mut self) -> Option<&mut FakeWindow> {
        self.windows.last_mut()
    }

    pub fn widget(&mut self, key: &str) -> Option<&mut Widget> {
        self.windows.iter_mut().flat_map(|w| &mut w.widgets).find(|w| w.element.key == key)
    }

    pub fn value(&mut self, key: &str) -> String {
        self.widget(key).and_then(|w| w.element.value.clone()).unwrap_or_default()
    }

    pub fn focus(&mut self, key: &str) {
        for w in self.windows.iter_mut().flat_map(|w| &mut w.widgets) {
            w.element.focused = w.element.key == key;
        }
    }

    /// Keys and buttons that are down right now.
    pub fn anything_held(&self) -> bool {
        !self.held.is_empty() || self.pressed_at.is_some()
    }

    pub fn changed(&mut self) {
        self.changes += 1;
    }

    fn tick(&mut self) {
        let now = Instant::now();
        while let Some(i) = self.later.iter().position(|(at, _)| *at <= now) {
            let (_, effect) = self.later.remove(i);
            effect(self);
            self.changed();
        }
    }

    fn apply(&mut self, event: &InputEvent) {
        self.events.push(event.clone());
        match event {
            InputEvent::Move(p) => self.pointer = Some(*p),
            InputEvent::Press(_) => self.pressed_at = self.pointer,
            InputEvent::Release(_) => {
                if let (Some(down), Some(up)) = (self.pressed_at.take(), self.pointer) {
                    self.click(down, up);
                }
            }
            InputEvent::Scroll { .. } => self.changed(),
            InputEvent::KeyDown(key) => {
                self.held.push(*key);
                self.key(*key);
            }
            InputEvent::KeyUp(key) => self.held.retain(|k| k != key),
            InputEvent::Char(c) if self.needs_paste && !c.is_ascii() => {}
            InputEvent::Char(c) => self.edit(|v| v.push(*c)),
        }
    }

    fn click(&mut self, down: Point, up: Point) {
        let hit = self.windows.last().and_then(|w| {
            w.widgets.iter().rev().find(|w| {
                w.element.enabled
                    && w.element.bounds.contains(down)
                    && w.element.bounds.contains(up)
            })
        });
        let Some(hit) = hit.cloned() else { return };
        self.focus(&hit.element.key);
        if let Some(effect) = hit.on_click {
            effect(self);
        }
        self.changed();
    }

    fn key(&mut self, key: Key) {
        let ctrl = self.held.contains(&Key::Ctrl);
        match key {
            Key::Enter => {
                let effect = self
                    .front()
                    .and_then(|w| w.widgets.iter().find(|w| w.element.focused))
                    .and_then(|w| w.on_enter.clone());
                if let Some(effect) = effect {
                    effect(self);
                    self.changed();
                }
            }
            Key::Backspace => {
                self.edit(|v| v.truncate(v.floor_char_boundary(v.len().saturating_sub(1))))
            }
            // Selecting all then typing replaces the text. Good enough here.
            Key::Char('a') if ctrl => self.edit(String::clear),
            Key::Char('v') if ctrl => {
                let text = self.clipboard.clone();
                self.edit(|v| v.push_str(&text));
            }
            _ => {}
        }
    }

    fn edit(&mut self, change: impl FnOnce(&mut String)) {
        if let Some(value) = self
            .front()
            .and_then(|w| {
                w.widgets.iter_mut().find(|w| w.element.focused && w.element.role.is_editable())
            })
            .and_then(|w| w.element.value.as_mut())
        {
            change(value);
            self.changed();
        }
    }
}

/// Clones share the same screen.
#[derive(Clone, Default)]
pub struct FakeDesktop(Arc<Mutex<World>>);

impl FakeDesktop {
    pub fn new(windows: Vec<FakeWindow>) -> Self {
        Self(Arc::new(Mutex::new(World { windows, ..World::default() })))
    }

    /// Direct access, for setting things up and for checking results.
    pub fn world(&self) -> MutexGuard<'_, World> {
        let mut world = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        world.tick();
        world
    }
}

impl InputSink for FakeDesktop {
    fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
        self.world().apply(event);
        Ok(())
    }

    fn lend_clipboard(&self, text: &str) -> Result<Option<Box<dyn Clip>>, PlatformError> {
        let mut world = self.world();
        if !world.needs_paste {
            return Ok(None);
        }
        let old = std::mem::replace(&mut world.clipboard, text.into());
        Ok(Some(Box::new(Lent { desktop: self.clone(), old })))
    }
}

struct Lent {
    desktop: FakeDesktop,
    old: String,
}

impl Clip for Lent {
    /// False if nothing that can be edited has the focus.
    fn taken(&self) -> bool {
        let mut world = self.desktop.world();
        let front = world.front().and_then(|w| w.widgets.iter().find(|w| w.element.focused));
        front.is_some_and(|w| w.element.role.is_editable())
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.desktop.world().clipboard = std::mem::take(&mut self.old);
    }
}

impl Desktop for FakeDesktop {
    fn read_tree(&self, limit: Duration) -> Result<UiTree, PlatformError> {
        let (window, secure) = {
            let world = self.world();
            (world.windows.last().cloned(), world.secure_desktop)
        };
        if secure {
            return Err(PlatformError::SecureDesktop);
        }
        let window = window.ok_or(PlatformError::NoWindow)?;
        let app = window.info.app.clone();
        if window.elevated {
            return Err(PlatformError::Elevated { app });
        }
        std::thread::sleep(window.hang.min(limit));
        if window.hang > limit {
            return Err(PlatformError::AppHung { app });
        }
        Ok(UiTree {
            window: window.info,
            elements: window.widgets.into_iter().map(|w| w.element).collect(),
            url: window.url,
            partial: false,
        })
    }

    fn position_lag(&self) -> Duration {
        self.world().position_lag
    }

    fn active_window(&self) -> Result<WindowInfo, PlatformError> {
        self.world().windows.last().map(|w| w.info.clone()).ok_or(PlatformError::NoWindow)
    }

    fn visible_windows(&self) -> Result<Vec<WindowInfo>, PlatformError> {
        Ok(self.world().windows.iter().rev().map(|w| w.info.clone()).collect())
    }

    fn window_at(&self, point: Point) -> Result<WindowInfo, PlatformError> {
        let world = self.world();
        let windows = world.windows.iter().rev().map(|w| &w.info);
        let mut all = world.bar.iter().chain(windows);
        all.find(|w| w.bounds.contains(point)).cloned().ok_or(PlatformError::NoWindow)
    }

    fn change_count(&self) -> u64 {
        self.world().changes
    }

    fn open_app(&self, name: &str) -> Result<(), PlatformError> {
        let mut world = self.world();
        let wanted = name.to_lowercase();
        let found = world
            .installed
            .iter()
            .find(|w| w.info.app.trim_end_matches(".exe") == wanted)
            .cloned()
            .ok_or_else(|| PlatformError::NotFound(name.into()))?;
        world.opened.push(wanted);
        world.windows.push(found);
        world.changed();
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        let mut world = self.world();
        world.opened.push(url.into());
        world.changed();
        Ok(())
    }
}

impl Capture for FakeDesktop {
    /// A flat picture whose shade depends on how often the screen changed.
    fn capture(&self, area: CaptureArea) -> Result<Frame, PlatformError> {
        let world = self.world();
        let front = world.windows.last().map(|w| w.info.bounds);
        let area = match area {
            CaptureArea::Region(r) => r,
            CaptureArea::ActiveWindow => front.ok_or(PlatformError::NoWindow)?,
            CaptureArea::FullDesktop => Rect::new(0, 0, 1920, 1080),
        };
        let (width, height) = (area.w.max(1).unsigned_abs(), area.h.max(1).unsigned_abs());
        let shade = (world.changes % 251) as u8;
        Ok(Frame { area, width, height, rgb: vec![shade; width as usize * height as usize * 3] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop() -> FakeDesktop {
        let r = |y| Rect::new(10, y, 100, 20);
        FakeDesktop::new(vec![
            FakeWindow::new(1, "mail.exe", "Inbox", Rect::new(0, 0, 800, 600))
                .with(Widget::new("search", Role::Edit, "Search", r(10)))
                .with(Widget::new("go", Role::Button, "Go", r(40)).on_click(|w| {
                    w.after(Duration::from_millis(30), |w| {
                        if let Some(f) = w.front() {
                            f.info.title = "Results".into();
                        }
                    });
                })),
        ])
    }

    #[test]
    fn clicks_type_and_load_slowly() {
        let d = desktop();
        for e in [
            InputEvent::Move(Point::new(20, 15)),
            InputEvent::Press(updraft_platform::Button::Left),
            InputEvent::Release(updraft_platform::Button::Left),
            InputEvent::Char('é'),
            InputEvent::Move(Point::new(20, 45)),
            InputEvent::Press(updraft_platform::Button::Left),
            InputEvent::Release(updraft_platform::Button::Left),
        ] {
            d.send(&e).unwrap();
        }
        assert_eq!(d.world().value("search"), "é");
        assert_eq!(d.active_window().unwrap().title, "Inbox");
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(d.active_window().unwrap().title, "Results");
    }

    #[test]
    fn a_stuck_app_hits_the_time_limit() {
        let d = desktop();
        d.world().windows[0].hang = Duration::from_secs(60);
        let result = d.read_tree(Duration::from_millis(20));
        assert_eq!(result, Err(PlatformError::AppHung { app: "mail.exe".into() }));
    }
}
