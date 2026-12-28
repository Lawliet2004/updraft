//! Carries events to the windows, at most once per frame. Urgent ones do not
//! wait.

use std::time::Duration;

use tokio::{sync::broadcast::error::RecvError, time::Instant};
use updraft_core::{Event, EventReceiver};

const FRAME: Duration = Duration::from_millis(16);

pub async fn run(mut events: EventReceiver, send: impl Fn(&[Event])) {
    let mut batch: Vec<Event> = Vec::new();
    let mut due: Option<Instant> = None;
    loop {
        let received = match due {
            Some(at) => tokio::select! {
                biased;
                () = tokio::time::sleep_until(at) => None,
                e = events.recv() => Some(e),
            },
            None => Some(events.recv().await),
        };
        let flush = match received {
            None => true,
            Some(Ok(event)) => {
                let urgent = event.kind.is_urgent();
                batch.push(event);
                due.get_or_insert_with(|| Instant::now() + FRAME);
                urgent
            }
            // The windows see the gap in the numbers and say so.
            Some(Err(RecvError::Lagged(missed))) => {
                tracing::warn!("the interface missed {missed} events");
                false
            }
            Some(Err(RecvError::Closed)) => {
                send(&batch);
                return;
            }
        };
        if flush {
            send(&batch);
            batch.clear();
            due = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use updraft_core::{EventBus, EventKind, StopSource};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn batches_per_frame_and_hurries_for_stop() {
        let bus = EventBus::default();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let start = Instant::now();
        tokio::spawn(run(bus.subscribe(), move |batch| {
            log.lock().unwrap().push((start.elapsed().as_millis(), batch.len()));
        }));
        let say = || EventKind::Say { text: "x".into() };
        for _ in 0..40 {
            bus.publish(None, say());
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(sent.lock().unwrap().len() <= 3, "{:?}", sent.lock().unwrap());
        assert_eq!(sent.lock().unwrap().iter().map(|s| s.1).sum::<usize>(), 40);

        let before = start.elapsed().as_millis();
        bus.publish(None, say());
        bus.publish(None, EventKind::Stopped { by: StopSource::Button, ms_to_halt: 0 });
        tokio::time::sleep(Duration::from_millis(1)).await;
        let last = *sent.lock().unwrap().last().unwrap();
        assert_eq!(last.1, 2);
        assert!(last.0 - before <= 1, "a stop must not wait for the next frame");
    }
}
