//! Plays back recorded raw events, so the agent can be tested without a network
//! and without spending anyone's allowance.

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use updraft_core::BillingPath;

use crate::{
    Capabilities, Decoder, EventStream, ModelInfo, ModelProvider, ProviderError, StreamEvent,
    TurnRequest, http::receiver_stream,
};

/// Each turn is the list of raw events for one request, used in order.
#[derive(Default)]
pub struct Replay {
    turns: Mutex<VecDeque<Vec<Value>>>,
    requests: Mutex<Vec<TurnRequest>>,
    steers: Mutex<Vec<String>>,
    capabilities: Capabilities,
    gap: Duration,
}

impl Replay {
    pub fn new(turns: Vec<Vec<Value>>) -> Self {
        Self { turns: Mutex::new(turns.into()), ..Self::default() }
    }

    /// Waits this long before every event, like a real network would.
    pub fn with_gap(mut self, gap: Duration) -> Self {
        self.gap = gap;
        self
    }

    pub fn push_turn(&self, events: Vec<Value>) {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner).push_back(events);
    }

    /// What the agent asked for, for checks in tests.
    pub fn requests(&self) -> Vec<TurnRequest> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn steers(&self) -> Vec<String> {
        self.steers.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[async_trait]
impl ModelProvider for Replay {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![ModelInfo { slug: "replay".into(), display_name: "Recorded run".into() }])
    }

    async fn stream(
        &self,
        request: TurnRequest,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).push(request);
        let events = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .ok_or_else(ProviderError::cut_off)?;
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let gap = self.gap;
        tokio::spawn(async move {
            let play = async {
                let mut decoder = Decoder::default();
                for raw in &events {
                    if !gap.is_zero() {
                        tokio::time::sleep(gap).await;
                    }
                    if let Some(event) = decoder.push(raw)? {
                        let done = matches!(event, StreamEvent::Completed { .. });
                        if tx.send(Ok(event)).await.is_err() || done {
                            return Ok(());
                        }
                    }
                }
                Err(ProviderError::cut_off())
            };
            let result = tokio::select! {
                biased;
                () = cancel.cancelled() => Err(ProviderError::cancelled()),
                r = play => r,
            };
            if let Err(e) = result {
                let _ = tx.send(Err(e)).await;
            }
        });
        Ok(receiver_stream(rx))
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn steer(&self, text: &str) -> Result<(), ProviderError> {
        if !self.capabilities.has(crate::Feature::Steering) {
            return Err(ProviderError::new(
                crate::ErrorKind::Unsupported { param: None },
                "This turn cannot be steered.",
            ));
        }
        self.steers.lock().unwrap_or_else(PoisonError::into_inner).push(text.to_owned());
        Ok(())
    }

    fn billing(&self) -> BillingPath {
        BillingPath::Local
    }
}
