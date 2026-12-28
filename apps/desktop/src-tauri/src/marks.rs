//! Marks that the agent draws for the user: circles, arrows and notes. Each one
//! stays with its element when the page scrolls, and goes away with it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio::sync::{broadcast::error::RecvError, mpsc};
use updraft_core::{ActionId, EventKind, EventReceiver, Rect};
use updraft_platform::Desktop;

/// How often a mark is moved while its app changes.
const FOLLOW: Duration = Duration::from_millis(50);
/// Some apps do not report every change, so look now and then anyway.
const RECHECK: u32 = 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mark {
    pub id: String,
    pub shape: String,
    pub text: Option<String>,
    pub area: Rect,
    #[serde(skip)]
    element: Option<String>,
    #[serde(skip)]
    window: u64,
}

pub enum Remove {
    One(String),
    All,
}

/// Some apps tell only twice a second where things are. In between, a mark
/// would point at the wrong thing, so it is hidden while the page moves.
#[derive(Default)]
struct Motion {
    last: Option<Instant>,
    /// Reports that followed each other closely.
    count: u32,
    until: Option<Instant>,
}

impl Motion {
    fn moved(&mut self, lag: Duration, now: Instant) {
        let goes_on = self.last.is_some_and(|t| now - t <= lag + FOLLOW);
        self.count = if goes_on { self.count + 1 } else { 1 };
        self.last = Some(now);
        // The second one is normally where a short movement ended. If there is a
        // third one, the page is moving for longer.
        self.until = (self.count != 2 && !lag.is_zero()).then(|| now + lag);
    }

    /// Whether this is the moment to look again.
    fn is_over(&self, now: Instant) -> bool {
        self.until.is_some_and(|t| now >= t)
    }
}

/// Calls `show` with the full list whenever it changes.
pub async fn follow(
    desktop: Arc<dyn Desktop>,
    mut events: EventReceiver,
    mut remove: mpsc::UnboundedReceiver<Remove>,
    show: impl Fn(&[Mark]),
) {
    let mut marks: Vec<Mark> = Vec::new();
    let mut shown: Vec<Mark> = Vec::new();
    let mut last_change = None;
    let mut ticks = 0u32;
    let mut motion = Motion::default();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => match event.kind {
                    EventKind::Annotated { id, shape, element, area, text } => {
                        let d = desktop.clone();
                        let window = tokio::task::spawn_blocking(move || d.active_window());
                        let Ok(Ok(window)) = window.await else { continue };
                        marks.push(Mark {
                            id: ActionId::to_string(&id), shape, text, area, element,
                            window: window.handle,
                        });
                    }
                    EventKind::AnnotationsCleared => marks.clear(),
                    _ => continue,
                },
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
            what = remove.recv() => match what {
                Some(Remove::One(id)) => marks.retain(|m| m.id != id),
                Some(Remove::All) => marks.clear(),
                None => return,
            },
            () = tokio::time::sleep(FOLLOW), if !marks.is_empty() => {
                ticks = ticks.wrapping_add(1);
                let change = desktop.change_count();
                let over = motion.is_over(Instant::now());
                if last_change == Some(change) && !ticks.is_multiple_of(RECHECK) && !over {
                    continue;
                }
                last_change = Some(change);
                let d = desktop.clone();
                let read = tokio::task::spawn_blocking(move || {
                    (d.position_lag(), d.read_tree(Duration::from_millis(400)))
                });
                // Keep the marks if the app is only busy for a moment.
                let Ok((lag, Ok(tree))) = read.await else { continue };
                // The user clicked on our bar. Nothing below it has changed.
                if tree.window.ours {
                    continue;
                }
                let mut moved = false;
                marks.retain_mut(|m| {
                    if m.window != tree.window.handle {
                        return false;
                    }
                    let Some(key) = &m.element else { return true };
                    match tree.elements.iter().find(|e| e.key == *key) {
                        Some(e) => {
                            moved |= m.area != e.bounds;
                            m.area = e.bounds;
                            e.bounds.intersection(tree.window.bounds).is_some()
                        }
                        None => false,
                    }
                });
                if moved {
                    motion.moved(lag, Instant::now());
                } else if over {
                    motion.until = None;
                }
            }
        }
        let visible = if motion.until.is_some() { &[] } else { &marks[..] };
        if visible != shown {
            show(visible);
            shown = visible.to_vec();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use updraft_core::EventBus;
    use updraft_platform::Role;
    use updraft_platform_fake::{FakeDesktop, FakeWindow, Widget};

    use super::*;

    #[test]
    fn a_mark_hides_while_its_place_is_not_known() {
        let (mut m, start) = (Motion::default(), Instant::now());
        let (lag, at) = (Duration::from_millis(560), |ms| start + Duration::from_millis(ms));
        m.moved(lag, at(0));
        assert!(m.until.is_some() && !m.is_over(at(400)) && m.is_over(at(560)));
        m.moved(lag, at(500));
        assert!(m.until.is_none(), "a short movement has ended");
        m.moved(lag, at(1000));
        assert!(m.until.is_some(), "it goes on");
        m.moved(lag, at(1500));
        assert_eq!(m.until, Some(at(2060)));
        m.moved(lag, at(5000));
        assert!(m.until.is_some(), "a new movement");
        m.moved(Duration::ZERO, at(9000));
        assert!(m.until.is_none(), "this app always tells the truth");
    }

    #[tokio::test]
    async fn a_mark_follows_scrolling_and_leaves_with_its_element() {
        let at = |y| Rect::new(10, y, 100, 20);
        let window = FakeWindow::new(1, "app.exe", "Page", Rect::new(0, 0, 500, 500))
            .with(Widget::new("save", Role::Button, "Save", at(300)));
        let desktop = FakeDesktop::new(vec![window]);
        let bus = EventBus::default();
        let shown = Arc::new(Mutex::new(Vec::<Vec<i32>>::new()));
        let log = shown.clone();
        let (_keep, remove) = mpsc::unbounded_channel();
        tokio::spawn(follow(Arc::new(desktop.clone()), bus.subscribe(), remove, move |marks| {
            log.lock().unwrap().push(marks.iter().map(|m| m.area.y).collect())
        }));
        bus.publish(
            None,
            EventKind::Annotated {
                id: ActionId { response: "r".into(), call: "c".into(), index: 0 },
                shape: "circle".into(),
                element: Some("save".into()),
                area: at(300),
                text: None,
            },
        );
        let wait = || tokio::time::sleep(Duration::from_millis(180));
        wait().await;
        for y in [200, 100] {
            {
                let mut world = desktop.world();
                world.widget("save").unwrap().element.bounds = at(y);
                world.changed();
            }
            wait().await;
        }
        {
            let mut world = desktop.world();
            world.front().unwrap().widgets.clear();
            world.changed();
        }
        wait().await;
        assert_eq!(*shown.lock().unwrap(), [vec![300], vec![200], vec![100], vec![]]);
    }
}
