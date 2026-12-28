//! The only way to send input. Once [`InputGate::close`] returns, nothing more
//! is sent and nothing is held down, whatever other threads are doing.

use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
};

use crate::{Button, Clip, InputEvent, InputSink, Key, PlatformError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GateClosed {
    #[error("stopped")]
    Closed,
    #[error(transparent)]
    Platform(#[from] PlatformError),
}

/// Odd while open. Every open and close adds one, so a permit from before a
/// stop can never be used after it.
type Epoch = u64;

/// Allows sending until the gate closes. It cannot be renewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permit(Epoch);

#[derive(Default)]
struct Held {
    keys: BTreeSet<Key>,
    buttons: Vec<Button>,
}

pub struct InputGate {
    sink: Arc<dyn InputSink>,
    epoch: AtomicU64,
    /// Locked for one event at a time, so `close` never waits for a long text.
    held: Mutex<Held>,
}

impl InputGate {
    /// Starts closed.
    pub fn new(sink: Arc<dyn InputSink>) -> Self {
        Self { sink, epoch: AtomicU64::new(0), held: Mutex::default() }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a closed gate, or returns the permit of an open one.
    pub fn open(&self) -> Permit {
        let _held = self.lock();
        let epoch = self.epoch.load(SeqCst);
        let epoch = if epoch.is_multiple_of(2) { epoch + 1 } else { epoch };
        self.epoch.store(epoch, SeqCst);
        Permit(epoch)
    }

    pub fn is_open(&self) -> bool {
        self.epoch.load(SeqCst) % 2 == 1
    }

    pub fn allows(&self, permit: Permit) -> bool {
        self.epoch.load(SeqCst) == permit.0
    }

    pub fn send(&self, permit: Permit, event: &InputEvent) -> Result<(), GateClosed> {
        self.send_all(permit, std::slice::from_ref(event))
    }

    /// Either all of the events are sent, or none if the gate is closed.
    pub fn send_all(&self, permit: Permit, events: &[InputEvent]) -> Result<(), GateClosed> {
        // Without the lock, so that `close` never waits for it.
        self.sink.wait_turn(events, &|| self.allows(permit));
        let mut held = self.lock();
        // Checked under the lock: `close` may have run while we waited for it.
        if !self.allows(permit) {
            return Err(GateClosed::Closed);
        }
        // Remembered before sending. Releasing a key that is not down is
        // harmless, but missing one that is down is not.
        for event in events {
            match event {
                InputEvent::KeyDown(k) => {
                    held.keys.insert(*k);
                }
                InputEvent::Press(b) if !held.buttons.contains(b) => held.buttons.push(*b),
                _ => {}
            }
        }
        self.sink.send_all(events)?;
        for event in events {
            match event {
                InputEvent::KeyUp(k) => {
                    held.keys.remove(k);
                }
                InputEvent::Release(b) => held.buttons.retain(|h| h != b),
                _ => {}
            }
        }
        Ok(())
    }

    /// See [`InputSink::lend_clipboard`]. Sends nothing by itself.
    pub fn lend_clipboard(&self, text: &str) -> Result<Option<Box<dyn Clip>>, PlatformError> {
        self.sink.lend_clipboard(text)
    }

    /// Called from the hook thread, so it does as little as possible: it waits
    /// for at most one event, then lets go of everything.
    pub fn close(&self) {
        // Set first, so a sender that is about to take the lock fails.
        let _ = self.epoch.try_update(SeqCst, SeqCst, |e| (e % 2 == 1).then_some(e + 1));
        let mut held = self.lock();
        let held = std::mem::take(&mut *held);
        for button in held.buttons {
            // Nothing better can be done here if the system refuses.
            let _ = self.sink.send(&InputEvent::Release(button));
        }
        // Modifiers last, so that no plain key is seen without them.
        for key in held.keys.into_iter().rev() {
            let _ = self.sink.send(&InputEvent::KeyUp(key));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Takes a long time to be ready.
    #[derive(Default)]
    struct Slow(Mutex<usize>);

    impl InputSink for Slow {
        fn send(&self, _: &InputEvent) -> Result<(), PlatformError> {
            *self.0.lock().unwrap() += 1;
            Ok(())
        }

        fn wait_turn(&self, _: &[InputEvent], _: &dyn Fn() -> bool) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    #[test]
    fn closing_does_not_wait_for_a_slow_turn() {
        let sink = Arc::new(Slow::default());
        let gate = Arc::new(InputGate::new(sink.clone()));
        let (permit, sender) = (gate.open(), gate.clone());
        let sending = std::thread::spawn(move || sender.send(permit, &InputEvent::Char('a')));
        std::thread::sleep(Duration::from_millis(50));
        let start = Instant::now();
        gate.close();
        assert!(start.elapsed() < Duration::from_millis(50));
        assert_eq!(sending.join().unwrap(), Err(GateClosed::Closed));
        assert_eq!(*sink.0.lock().unwrap(), 0);
    }

    #[derive(Default)]
    struct Log(Mutex<Vec<InputEvent>>);

    impl InputSink for Log {
        fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
            // About what a real system call costs.
            std::thread::sleep(Duration::from_micros(50));
            self.0.lock().unwrap().push(event.clone());
            Ok(())
        }
    }

    #[test]
    fn old_permits_stay_dead() {
        let gate = InputGate::new(Arc::new(Log::default()));
        assert!(!gate.is_open());
        let old = gate.open();
        assert_eq!(gate.open(), old);
        gate.close();
        gate.close();
        let new = gate.open();
        assert_ne!(old, new);
        assert_eq!(gate.send(old, &InputEvent::Char('a')), Err(GateClosed::Closed));
        assert_eq!(gate.send(new, &InputEvent::Char('a')), Ok(()));
    }

    /// Fails after the first event, like a system call that is cut short.
    #[derive(Default)]
    struct Weak(Mutex<Vec<InputEvent>>);

    impl InputSink for Weak {
        fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
            let mut all = self.0.lock().unwrap();
            all.push(event.clone());
            if all.len() == 1 { Ok(()) } else { Err(PlatformError::Os("full".into())) }
        }
    }

    #[test]
    fn a_shortcut_that_fails_halfway_is_still_released() {
        let (whole, half) = (Arc::new(Log::default()), Arc::new(Weak::default()));
        let copy = [
            InputEvent::KeyDown(Key::Ctrl),
            InputEvent::KeyDown(Key::Char('c')),
            InputEvent::KeyUp(Key::Char('c')),
            InputEvent::KeyUp(Key::Ctrl),
        ];
        let gate = InputGate::new(whole.clone());
        gate.send_all(gate.open(), &copy).unwrap();
        gate.close();
        assert_eq!(*whole.0.lock().unwrap(), copy, "nothing is released twice");

        let gate = InputGate::new(half.clone());
        assert!(gate.send_all(gate.open(), &copy).is_err());
        gate.close();
        assert!(half.0.lock().unwrap().contains(&InputEvent::KeyUp(Key::Ctrl)));
    }

    /// The Milestone 1 gate: 100 stops while keys are held and text is typed.
    #[test]
    fn one_hundred_stops_are_fast_clean_and_final() {
        let log = Arc::new(Log::default());
        let gate = Arc::new(InputGate::new(log.clone()));
        let mut times = Vec::new();
        for trial in 0..100u64 {
            log.0.lock().unwrap().clear();
            let permit = gate.open();
            let typing = {
                let gate = gate.clone();
                std::thread::spawn(move || {
                    gate.send(permit, &InputEvent::KeyDown(Key::Ctrl))?;
                    gate.send(permit, &InputEvent::KeyDown(Key::Char('a')))?;
                    gate.send(permit, &InputEvent::Press(Button::Left))?;
                    loop {
                        gate.send(permit, &InputEvent::Char('x'))?;
                    }
                    #[allow(unreachable_code)]
                    Ok::<(), GateClosed>(())
                })
            };
            std::thread::sleep(Duration::from_micros(500 + trial * 17));
            let start = Instant::now();
            gate.close();
            times.push(start.elapsed());
            let at_close = log.0.lock().unwrap().clone();
            assert_eq!(typing.join().unwrap(), Err(GateClosed::Closed));
            assert_eq!(*log.0.lock().unwrap(), at_close, "input was sent after the stop");

            let mut down = BTreeSet::new();
            let mut pressed = 0;
            for e in &at_close {
                match e {
                    InputEvent::KeyDown(k) => drop(down.insert(*k)),
                    InputEvent::KeyUp(k) => drop(down.remove(k)),
                    InputEvent::Press(_) => pressed += 1,
                    InputEvent::Release(_) => pressed -= 1,
                    _ => {}
                }
            }
            assert!(down.is_empty() && pressed == 0, "still held: {down:?} {pressed}");
        }
        times.sort_unstable();
        println!("stop p50 {:?}, p95 {:?}, max {:?}", times[49], times[94], times[99]);
        assert!(times[49] < Duration::from_millis(30) && times[94] < Duration::from_millis(60));
    }
}
