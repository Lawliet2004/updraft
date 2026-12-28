//! Notices the user while the agent works. A Wayland program cannot see the
//! input of others, so three signs are put together: where the pointer is, that
//! *something* was pressed, and two shortcuts for stopping.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use tokio::sync::{broadcast::error::RecvError, mpsc};
use updraft_core::Point;
use updraft_platform::{Chord, Key, PlatformError, RawInput, RawKind, Signal, UserDetector};

use crate::{
    Linux,
    bus::os,
    idle,
    portal::{Guard, Sent},
    shortcuts::{Press, Shortcuts},
};

type OnSignal = Arc<dyn Fn(Signal) + Send + Sync>;

/// After Esc was pressed once, it still belongs to us for this long.
const DOUBLE_ESC: Duration = Duration::from_millis(1000);
/// Two reports about the same movement arrive this close to each other.
const SAME_MOVE: Duration = Duration::from_millis(12);

/// A person who presses a key or a button lets go of it in this time, and that
/// is reported too. The agent sends nothing while it waits for this.
const LET_GO: Duration = Duration::from_millis(150);

/// Watches until it is dropped.
pub struct InputWatcher {
    linux: Linux,
    esc: Arc<Esc>,
    task: tokio::task::JoinHandle<()>,
    _idle: idle::Idle,
}

impl InputWatcher {
    pub(crate) fn start(
        linux: &Linux,
        stop: Chord,
        on_signal: OnSignal,
    ) -> Result<Self, PlatformError> {
        let inner = &linux.0;
        let on_signal = own_thread(on_signal)?;
        let shortcuts = inner.shortcuts.clone();
        let f = on_signal.clone();
        shortcuts.set("stop", "Stop the agent", &stop, move |press| {
            if press == Press::Down {
                f(Signal::StopKey);
            }
        })?;
        let sent = inner.portal.sent();
        let esc = Esc::new(shortcuts.clone(), sent.clone(), on_signal.clone());
        esc.grab()?;
        inner.portal.set_guard(Some(esc.clone()));
        let f = on_signal.clone();
        inner.portal.on_end(Some(Box::new(move || f(Signal::StopKey))));
        let (report, inputs) = mpsc::unbounded_channel();
        let idle = idle::Idle::start(sent.clone(), report)?;
        let moves = inner.kwin.cursor_moves();
        let mut detector = UserDetector::new(stop);
        // The first movement is measured from here.
        let kind = RawKind::MouseMove(inner.kwin.cursor());
        detector.push(RawInput { kind, at_ms: 0, ours: true });
        let watch = watch(sent, detector, moves, inputs, on_signal);
        let task = inner.bus.spawn(watch);
        Ok(Self { linux: linux.clone(), esc, task, _idle: idle })
    }
}

impl Drop for InputWatcher {
    fn drop(&mut self) {
        self.task.abort();
        self.linux.0.portal.sent().set_unclear(false);
        self.linux.0.portal.set_guard(None);
        self.linux.0.portal.on_end(None);
        self.esc.release();
        self.linux.0.shortcuts.remove("stop");
    }
}

/// Stopping sends the last key releases and waits for them. On a thread of the
/// message bus it would wait for itself.
fn own_thread(on_signal: OnSignal) -> Result<OnSignal, PlatformError> {
    let (send, signals) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("updraft-signals".into())
        .spawn(move || signals.into_iter().for_each(|s| on_signal(s)))
        .map_err(os)?;
    // The thread ends when the last sender is gone.
    Ok(Arc::new(move |signal| {
        let _ = send.send(signal);
    }))
}

/// Decides for each sign whether it came from the agent or from the user.
async fn watch(
    sent: Arc<Sent>,
    mut detector: UserDetector,
    mut moves: tokio::sync::broadcast::Receiver<(Point, Instant)>,
    mut inputs: mpsc::UnboundedReceiver<idle::Sign>,
    on_signal: OnSignal,
) {
    let start = Instant::now();
    let mut last_move = start;
    // An input that may turn out to be a small bump of the mouse.
    let mut unclear: Option<Instant> = None;
    // An input that may be our own, seen late by a busy computer.
    let mut doubt: Option<Instant> = None;
    loop {
        let decide = unclear.map_or(start, |t| t + SAME_MOVE);
        let give_up = doubt.map_or(start, |t| t + LET_GO);
        let kind = tokio::select! {
            moved = moves.recv() => match moved {
                Ok((p, at)) => {
                    last_move = at;
                    RawKind::MouseMove(p)
                }
                // Too many to follow. The next one tells enough.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            },
            sign = inputs.recv() => {
                let at = match sign {
                    Some(idle::Sign::Input(at)) => at,
                    Some(idle::Sign::Modifier) => {
                        tracing::debug!("the user holds Ctrl, Alt or Meta");
                        on_signal(Signal::TookOver);
                        continue;
                    }
                    None => return,
                };
                let quiet = sent.quiet_for();
                tracing::trace!(?quiet, sure_after = ?sent.sure_after(), "input");
                if !sent.explains_input() {
                    if quiet > sent.sure_after() {
                        unclear = Some(at);
                    } else {
                        doubt.get_or_insert(at);
                    }
                    sent.set_unclear(true);
                }
                continue;
            }
            () = tokio::time::sleep_until(give_up.into()), if doubt.is_some() => {
                doubt = None;
                sent.set_unclear(unclear.is_some());
                continue;
            }
            () = tokio::time::sleep_until(decide.into()), if unclear.is_some() => {
                let at = unclear.take().unwrap_or(start);
                if last_move + SAME_MOVE >= at {
                    // Only a movement, which has its own rule.
                    sent.set_unclear(doubt.is_some());
                    continue;
                }
                RawKind::MouseAction
            }
        };
        let ours = matches!(kind, RawKind::MouseMove(p) if sent.was_at(p));
        let at_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Some(signal) = detector.push(RawInput { kind, at_ms, ours }) {
            let quiet = sent.quiet_for();
            tracing::debug!(?signal, ?kind, ?quiet, "the user did something");
            on_signal(signal);
        }
        if unclear.is_none() && doubt.is_none() {
            // The gate closes on another thread. Whatever is about to be sent
            // still waits a moment for that.
            tokio::time::sleep(Duration::from_millis(3)).await;
            sent.set_unclear(false);
        }
    }
}

/// Esc, while the agent works. The first press gives the control back, and the
/// second one within a second stops. In between tasks, and while the user has
/// the control, Esc works normally.
struct Esc {
    shortcuts: Shortcuts,
    sent: Arc<Sent>,
    held: AtomicBool,
    last: Mutex<Option<Instant>>,
    on_signal: OnSignal,
    me: std::sync::Weak<Self>,
}

impl Esc {
    fn new(shortcuts: Shortcuts, sent: Arc<Sent>, on_signal: OnSignal) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            shortcuts,
            sent,
            held: AtomicBool::new(false),
            last: Mutex::default(),
            on_signal,
            me: me.clone(),
        })
    }

    fn grab(&self) -> Result<(), PlatformError> {
        if self.held.swap(true, Relaxed) {
            return Ok(());
        }
        let me = self.me.clone();
        let chord = Chord { modifiers: Vec::new(), key: Key::Escape };
        let title = "Pause the agent, or stop it when pressed twice";
        let set = self.shortcuts.set("escape", title, &chord, move |press| {
            if let (Press::Down, Some(me)) = (press, me.upgrade()) {
                me.pressed();
            }
        });
        if set.is_err() {
            self.held.store(false, Relaxed);
        }
        set
    }

    fn release(&self) {
        if self.held.swap(false, Relaxed) {
            self.shortcuts.remove("escape");
        }
    }

    fn pressed(self: Arc<Self>) {
        let twice = {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            let twice = last.is_some_and(|t| t.elapsed() <= DOUBLE_ESC);
            *last = (!twice).then(Instant::now);
            twice
        };
        tracing::debug!(twice, "Esc was pressed");
        (self.on_signal)(if twice { Signal::StopEscTwice } else { Signal::TookOver });
        if !twice {
            std::thread::spawn(move || {
                std::thread::sleep(DOUBLE_ESC);
                // The agent may have continued already.
                if self.sent.quiet_for() >= DOUBLE_ESC {
                    self.release();
                }
            });
        }
    }
}

impl Guard for Esc {
    fn before(&self, escape: bool) -> Result<(), PlatformError> {
        if escape {
            // Our own Esc must reach the window.
            self.release();
            return Ok(());
        }
        self.grab()
    }
}
