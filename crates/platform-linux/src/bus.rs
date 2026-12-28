//! The session bus, and a small runtime for it. The callers are ordinary
//! threads, sometimes inside another runtime, so nothing here may block one.

use std::{
    future::Future,
    mem::ManuallyDrop,
    sync::{Arc, mpsc},
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};
use tokio::runtime::{Handle, Runtime};
use updraft_platform::PlatformError;
use zbus::Connection;

/// Longer than any healthy call takes.
pub(crate) const CALL: Duration = Duration::from_secs(4);

const THREADS: &str = "updraft-desktop";

pub(crate) fn os(e: impl ToString) -> PlatformError {
    PlatformError::Os(e.to_string())
}

/// Clones share one connection.
#[derive(Clone)]
pub(crate) struct Bus {
    pub session: Connection,
    runtime: Arc<Background>,
}

/// Ends without waiting, because it may be dropped inside another runtime.
struct Background(ManuallyDrop<Runtime>);

impl Drop for Background {
    fn drop(&mut self) {
        // SAFETY: taken once, here, and never used again.
        unsafe { ManuallyDrop::take(&mut self.0) }.shutdown_background();
    }
}

impl Bus {
    pub fn connect() -> Result<Self, PlatformError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(THREADS)
            .enable_all()
            .build()
            .map_err(os)?;
        let runtime = Arc::new(Background(ManuallyDrop::new(runtime)));
        let session = run(runtime.0.handle(), CALL, Connection::session())?.map_err(os)?;
        Ok(Self { session, runtime })
    }

    /// Runs `work` on the background threads and waits for it. Never call it on
    /// one of those threads: they could all end up waiting for each other.
    pub fn wait<T: Send + 'static>(
        &self,
        limit: Duration,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, PlatformError> {
        run(self.runtime.0.handle(), limit, work)
    }

    pub fn spawn(
        &self,
        work: impl Future<Output = ()> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        self.runtime.0.handle().spawn(work)
    }
}

fn run<T: Send + 'static>(
    handle: &Handle,
    limit: Duration,
    work: impl Future<Output = T> + Send + 'static,
) -> Result<T, PlatformError> {
    debug_assert_ne!(std::thread::current().name(), Some(THREADS), "waiting for itself");
    let (done, result) = mpsc::sync_channel(1);
    handle.spawn(async move {
        if let Ok(value) = tokio::time::timeout(limit, work).await {
            let _ = done.send(value);
        }
    });
    // Ends early if the work was given up, because `done` is gone then.
    result.recv().map_err(|_| PlatformError::Os("the desktop did not answer in time".into()))
}

/// Calls a method and reads its answer.
pub(crate) async fn call<B, R>(
    on: &Connection,
    (service, path, interface): (&str, &str, &str),
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: Serialize + zbus::DynamicType + Sync,
    R: DeserializeOwned + zbus::Type,
{
    on.call_method(Some(service), path, Some(interface), method, body).await?.body().deserialize()
}
