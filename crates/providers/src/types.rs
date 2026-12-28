use std::pin::Pin;

use async_trait::async_trait;
use futures_util::Stream;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use updraft_core::BillingPath;

use crate::{Capabilities, ProviderError, StreamEvent};

/// Ends after `Completed`, or after the first error. A stream that ends any
/// other way always yields an error first.
pub type EventStream = Pin<Box<dyn Stream<Item = Result<StreamEvent, ProviderError>> + Send>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelInfo {
    pub slug: String,
    pub display_name: String,
}

/// One request to the model. Only fields that every route accepts are here.
#[derive(Debug, Clone, Default)]
pub struct TurnRequest {
    pub model: String,
    pub instructions: String,
    pub input: Vec<Value>,
    pub tools: Vec<Value>,
    pub effort: Option<String>,
    pub tool_choice: Option<Value>,
    pub service_tier: Option<String>,
}

impl TurnRequest {
    /// Stable parts come first, so that the provider can cache the prefix.
    pub fn body(&self) -> Value {
        let mut body = json!({
            "model": self.model,
            "instructions": self.instructions,
            "input": self.input,
            "store": false,
            "stream": true,
        });
        if !self.tools.is_empty() {
            body["tools"] = json!(self.tools);
            body["parallel_tool_calls"] = json!(false);
        }
        if let Some(effort) = &self.effort {
            body["reasoning"] = json!({ "effort": effort });
        }
        if let Some(choice) = &self.tool_choice {
            body["tool_choice"] = choice.clone();
        }
        if let Some(tier) = &self.service_tier {
            body["service_tier"] = json!(tier);
        }
        body
    }
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    /// Yields partial tool-call arguments as they arrive. Cancelling closes the
    /// connection at once.
    async fn stream(
        &self,
        request: TurnRequest,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError>;

    /// Filled in by probes and by what the server refuses, never by guesses.
    fn capabilities(&self) -> &Capabilities;

    /// Adds user input to the turn that is running now. Fails with
    /// [`crate::ErrorKind::Unsupported`] when the route cannot do that.
    async fn steer(&self, text: &str) -> Result<(), ProviderError>;

    fn billing(&self) -> BillingPath;
}
