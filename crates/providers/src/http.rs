//! Credentials, retries and the streaming HTTP request.

use std::{sync::Arc, time::Duration};

use futures_util::StreamExt;
use serde_json::Value;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use updraft_auth::{AuthManager, Secret};

use crate::{Decoder, EventStream, ProviderError, SseParser, StreamEvent};

/// Longest silence inside a stream. Generous, because hard reasoning is quiet.
const IDLE_LIMIT: Duration = Duration::from_secs(120);
const ATTEMPTS: u32 = 3;

#[derive(Clone)]
pub(crate) enum Credentials {
    Plan(Arc<AuthManager>),
    Key(Secret),
    /// A local server that needs no key.
    None,
}

impl Credentials {
    pub async fn token(&self) -> Result<Option<Secret>, ProviderError> {
        Ok(match self {
            Self::Plan(auth) => Some(auth.access_token().await?),
            Self::Key(key) => Some(key.clone()),
            Self::None => None,
        })
    }

    /// A new token after a 401, or `None` if there is no way to get one.
    async fn replace(&self, rejected: &Secret) -> Result<Option<Secret>, ProviderError> {
        Ok(match self {
            Self::Plan(auth) => Some(auth.replace_token(rejected).await?),
            _ => None,
        })
    }
}

pub(crate) fn client() -> Result<reqwest::Client, ProviderError> {
    Ok(reqwest::Client::builder()
        .user_agent("updraft")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        // Keeps the connection warm between steps.
        .pool_idle_timeout(Duration::from_secs(300))
        .tcp_keepalive(Duration::from_secs(30))
        .build()?)
}

/// Sends until the server accepts. Only busy and unreachable servers are tried
/// again, and never after a stream has started.
pub(crate) async fn send(
    http: &reqwest::Client,
    credentials: &Credentials,
    url: &str,
    body: Option<&Value>,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, ProviderError> {
    let work = async {
        let mut token = credentials.token().await?;
        let mut replaced = false;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let error = match send_once(http, token.as_ref(), url, body).await {
                Ok(response) => return Ok(response),
                Err(e) => e,
            };
            if error.kind == crate::ErrorKind::InvalidUser
                && !replaced
                && let Some(old) = &token
                && let Some(new) = credentials.replace(old).await?
            {
                tracing::warn!(request_id = ?error.request_id, "token refused, refreshed once");
                token = Some(new);
                replaced = true;
                continue;
            }
            if !error.is_retryable() || attempt >= ATTEMPTS {
                return Err(error);
            }
            let base = 400u64 << attempt;
            let jitter = rand::random_range(0..=base / 2);
            tokio::time::sleep(Duration::from_millis(base + jitter)).await;
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(ProviderError::cancelled()),
        result = work => result,
    }
}

async fn send_once(
    http: &reqwest::Client,
    token: Option<&Secret>,
    url: &str,
    body: Option<&Value>,
) -> Result<reqwest::Response, ProviderError> {
    let mut request = match body {
        Some(json) => http.post(url).json(json),
        None => http.get(url).timeout(Duration::from_secs(20)),
    };
    if let Some(token) = token {
        request = request.bearer_auth(token.expose());
    }
    let response = request.send().await?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let request_id =
        response.headers().get("x-request-id").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body: Value = response.json().await.unwrap_or(Value::Null);
    Err(ProviderError { request_id, ..ProviderError::from_body(Some(status.as_u16()), &body) })
}

/// Reads server-sent events until the answer is complete or fails.
pub(crate) fn event_stream(response: reqwest::Response, cancel: CancellationToken) -> EventStream {
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    tokio::spawn(async move {
        let read = read_events(response, &tx);
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ProviderError::cancelled()),
            result = read => result,
        };
        if let Err(e) = result {
            // The reader may be gone, which is fine after a cancel.
            let _ = tx.send(Err(e)).await;
        }
    });
    receiver_stream(rx)
}

pub(crate) type Sender = tokio::sync::mpsc::Sender<Result<StreamEvent, ProviderError>>;

pub(crate) fn receiver_stream(
    rx: tokio::sync::mpsc::Receiver<Result<StreamEvent, ProviderError>>,
) -> EventStream {
    Box::pin(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }))
}

async fn read_events(response: reqwest::Response, tx: &Sender) -> Result<(), ProviderError> {
    let mut bytes = response.bytes_stream();
    let (mut sse, mut decoder) = (SseParser::default(), Decoder::default());
    loop {
        let chunk = match timeout(IDLE_LIMIT, bytes.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            // Broken, ended or silent: in every case the answer is not whole.
            Ok(Some(Err(_)) | None) | Err(_) => return Err(ProviderError::cut_off()),
        };
        for data in sse.push(&chunk) {
            if data == "[DONE]" {
                continue;
            }
            let value: Value = serde_json::from_str(&data).map_err(|_| ProviderError::cut_off())?;
            if let Some(event) = decoder.push(&value)? {
                let done = matches!(event, StreamEvent::Completed { .. });
                if tx.send(Ok(event)).await.is_err() || done {
                    return Ok(());
                }
            }
        }
    }
}
