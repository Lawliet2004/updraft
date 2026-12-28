//! The three routes that speak the Responses API: a ChatGPT plan, an OpenAI API
//! key, and any compatible server such as OpenRouter, Groq, LM Studio or Ollama.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use updraft_auth::{AuthManager, Secret};
use updraft_core::BillingPath;

use crate::{
    Capabilities, ErrorKind, EventStream, Feature, ModelInfo, ModelProvider, ProviderError,
    SpendMeter, StreamEvent, TurnRequest,
    http::{self, Credentials},
    ws::{self, Steer},
};

const OPENAI: &str = "https://api.openai.com/v1";

pub struct OpenAi {
    http: reqwest::Client,
    base: String,
    credentials: Credentials,
    billing: BillingPath,
    capabilities: Capabilities,
    spend: Option<Arc<SpendMeter>>,
    steer: Mutex<Option<mpsc::Sender<Steer>>>,
}

impl OpenAi {
    pub fn chatgpt_plan(auth: Arc<AuthManager>, caps: Capabilities) -> Result<Self, ProviderError> {
        Self::build(OPENAI, Credentials::Plan(auth), BillingPath::ChatGptPlan, caps, None)
    }

    pub fn api_key(
        key: Secret,
        caps: Capabilities,
        spend: Arc<SpendMeter>,
    ) -> Result<Self, ProviderError> {
        Self::build(OPENAI, Credentials::Key(key), BillingPath::ApiKey, caps, Some(spend))
    }

    /// A key is only ever sent over HTTPS, or to this computer.
    pub fn compatible(
        base_url: &str,
        key: Option<Secret>,
        caps: Capabilities,
        spend: Option<Arc<SpendMeter>>,
    ) -> Result<Self, ProviderError> {
        let setup = |m: &str| ProviderError::new(ErrorKind::Setup, m);
        let url =
            reqwest::Url::parse(base_url).map_err(|_| setup("That is not a valid address."))?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.scheme() != "https" && !(url.scheme() == "http" && local) {
            return Err(setup("Use an https address, or a server on this computer."));
        }
        let billing = if local { BillingPath::Local } else { BillingPath::ApiKey };
        let credentials = key.map_or(Credentials::None, Credentials::Key);
        Self::build(base_url, credentials, billing, caps, spend)
    }

    /// Lets tests point the plan route at a mock server.
    #[doc(hidden)]
    pub fn plan_at(base: &str, auth: Arc<AuthManager>) -> Result<Self, ProviderError> {
        let (billing, caps) = (BillingPath::ChatGptPlan, Capabilities::default());
        Self::build(base, Credentials::Plan(auth), billing, caps, None)
    }

    fn build(
        base: &str,
        credentials: Credentials,
        billing: BillingPath,
        capabilities: Capabilities,
        spend: Option<Arc<SpendMeter>>,
    ) -> Result<Self, ProviderError> {
        Ok(Self {
            http: http::client()?,
            base: base.trim_end_matches('/').to_owned(),
            credentials,
            billing,
            capabilities,
            spend,
            steer: Mutex::new(None),
        })
    }

    /// Sends any body as it is. The probe uses this to test one field at a time.
    pub async fn stream_raw(
        &self,
        body: &Value,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError> {
        let url = format!("{}/responses", self.base);
        let response = http::send(&self.http, &self.credentials, &url, Some(body), &cancel).await?;
        Ok(http::event_stream(response, cancel))
    }

    /// Always uses WebSocket mode, whether or not it has been tested.
    pub async fn stream_ws(
        &self,
        body: Value,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError> {
        let url = format!("{}/responses", self.base.replacen("http", "ws", 1));
        let token = self.credentials.token().await?;
        let (events, steer) = ws::stream(&url, token.as_ref(), body, cancel).await?;
        *self.steer.lock().await = Some(steer);
        Ok(events)
    }

    /// The raw model list, before the app hides anything.
    pub async fn models_raw(&self) -> Result<Value, ProviderError> {
        let url = format!("{}/models", self.base);
        let cancel = CancellationToken::new();
        let response = http::send(&self.http, &self.credentials, &url, None, &cancel).await?;
        Ok(response.json().await?)
    }

    fn learn(&self, error: &ProviderError) {
        if let ErrorKind::Unsupported { param: Some(param) } = &error.kind {
            let feature = if param.contains("service_tier") {
                Feature::FastTier
            } else if param.contains("detail") {
                Feature::OriginalDetail
            } else if param.contains("image") {
                Feature::Images
            } else {
                return;
            };
            self.capabilities.record(feature, false);
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAi {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(parse_models(&self.models_raw().await?))
    }

    async fn stream(
        &self,
        mut request: TurnRequest,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError> {
        if let Some(spend) = &self.spend {
            spend.check(&request.model)?;
        }
        if self.capabilities.get(Feature::FastTier) == Some(false) {
            request.service_tier = None;
        }
        *self.steer.lock().await = None;
        let body = request.body();
        let events = if self.capabilities.has(Feature::WebSocket) {
            match self.stream_ws(body.clone(), cancel.clone()).await {
                // A proxy may block WebSockets. HTTP does the same job, except
                // for steering.
                Err(e) if e.kind == ErrorKind::Network => self.stream_raw(&body, cancel).await,
                other => other,
            }
        } else {
            self.stream_raw(&body, cancel).await
        };
        let events = events.inspect_err(|e| self.learn(e))?;
        let Some(spend) = self.spend.clone() else { return Ok(events) };
        let model = request.model;
        Ok(Box::pin(events.inspect(move |event| {
            if let Ok(StreamEvent::Completed { usage, .. }) = event {
                spend.add(&model, usage);
            }
        })))
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn steer(&self, text: &str) -> Result<(), ProviderError> {
        let unsupported = || {
            ProviderError::new(
                ErrorKind::Unsupported { param: None },
                "This turn cannot be steered.",
            )
        };
        if !self.capabilities.has(Feature::Steering) {
            return Err(unsupported());
        }
        let sender = self.steer.lock().await.clone().ok_or_else(unsupported)?;
        let (reply, answer) = oneshot::channel();
        sender.send(Steer { text: text.to_owned(), reply }).await.map_err(|_| unsupported())?;
        tokio::time::timeout(Duration::from_secs(3), answer)
            .await
            .map_err(|_| unsupported())?
            .map_err(|_| unsupported())?
    }

    fn billing(&self) -> BillingPath {
        self.billing
    }
}

/// Reads the plan route's `models` list and the public API's `data` list.
fn parse_models(body: &Value) -> Vec<ModelInfo> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    if let Some(models) = body["models"].as_array() {
        return models
            .iter()
            .filter(|m| m["visibility"] == "list")
            .filter_map(|m| {
                let slug = text(&m["slug"])?;
                let display_name = text(&m["display_name"]).unwrap_or_else(|| slug.clone());
                Some(ModelInfo { slug, display_name })
            })
            .collect();
    }
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| text(&m["id"]))
        .map(|slug| ModelInfo { display_name: slug.clone(), slug })
        .collect()
}
