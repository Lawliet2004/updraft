use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use tokio::sync::broadcast;

use crate::{Event, EventKind, TaskId};

pub type EventReceiver = broadcast::Receiver<Event>;

/// Fan-out of everything that happens. Cloning shares the same bus.
#[derive(Debug, Clone)]
pub struct EventBus {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    started: Instant,
    next_seq: Mutex<u64>,
    tx: broadcast::Sender<Event>,
}

impl EventBus {
    /// `capacity` is how far a slow reader may fall behind before it is told
    /// that it missed events.
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { inner: Arc::new(Inner { started: Instant::now(), next_seq: Mutex::new(0), tx }) }
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.inner.tx.subscribe()
    }

    /// Never blocks on readers, so it is safe to call from the stop path.
    pub fn publish(&self, task: Option<TaskId>, kind: EventKind) -> u64 {
        // Held across the send so that delivery order always matches `seq`.
        let mut next = self.inner.next_seq.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = *next;
        *next += 1;
        let at_ms = u64::try_from(self.inner.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        // An error only means that nobody is listening right now.
        let _ = self.inner.tx.send(Event { seq, task, at_ms, kind });
        seq
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(4096)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn order_matches_sequence_across_threads() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..200 {
                        bus.publish(None, EventKind::UserTookOver);
                    }
                });
            }
        });
        for want in 0..800 {
            assert_eq!(rx.recv().await.unwrap().seq, want);
        }
    }

    #[test]
    fn publishing_without_readers_is_fine() {
        assert_eq!(EventBus::default().publish(None, EventKind::UserTookOver), 0);
    }
}
