//! WebSocket mode for `/v1/responses`, which is what makes steering possible.
//! Used only after the probe showed that the account accepts it.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{self, Message, client::IntoClientRequest, http::HeaderValue},
};
use tokio_util::sync::CancellationToken;
use updraft_auth::Secret;

use crate::{
    Decoder, ErrorKind, EventStream, ProviderError, StreamEvent,
    http::{Sender, receiver_stream},
};

/// Steering input on its way to the turn that is running.
pub(crate) struct Steer {
    pub text: String,
    /// Answered when the server accepts or refuses it.
    pub reply: tokio::sync::oneshot::Sender<Result<(), ProviderError>>,
}

pub(crate) async fn stream(
    url: &str,
    token: Option<&Secret>,
    mut body: Value,
    cancel: CancellationToken,
) -> Result<(EventStream, mpsc::Sender<Steer>), ProviderError> {
    let network = |e: tungstenite::Error| match e {
        tungstenite::Error::Http(r) => {
            let body = r.body().as_deref().unwrap_or_default();
            let json = serde_json::from_slice(body).unwrap_or(Value::Null);
            ProviderError::from_body(Some(r.status().as_u16()), &json)
        }
        e => ProviderError::new(ErrorKind::Network, format!("WebSocket: {e}")),
    };
    let mut request = url.into_client_request().map_err(network)?;
    if let Some(token) = token {
        let mut value =
            HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
                ProviderError::new(ErrorKind::Setup, "The token is not a valid header.")
            })?;
        value.set_sensitive(true);
        request.headers_mut().insert("authorization", value);
    }
    let (mut socket, _) = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(ProviderError::cancelled()),
        r = timeout(Duration::from_secs(10), connect_async(request)) => r
            .map_err(|_| ProviderError::new(ErrorKind::Network, "WebSocket: timed out"))?
            .map_err(network)?,
    };
    // The transport streams by itself, and refuses the HTTP-only field.
    if let Some(fields) = body.as_object_mut() {
        fields.remove("stream");
    }
    body["type"] = json!("response.create");
    socket.send(Message::text(body.to_string())).await.map_err(network)?;

    let (tx, rx) = mpsc::channel(256);
    let (steer_tx, steer_rx) = mpsc::channel(8);
    tokio::spawn(async move {
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ProviderError::cancelled()),
            r = run(&mut socket, &tx, steer_rx) => r,
        };
        if let Err(e) = result {
            let _ = tx.send(Err(e)).await;
        }
        let _ = socket.close(None).await;
    });
    Ok((receiver_stream(rx), steer_tx))
}

async fn run<S>(
    socket: &mut S,
    tx: &Sender,
    mut steers: mpsc::Receiver<Steer>,
) -> Result<(), ProviderError>
where
    S: futures_util::Stream<Item = Result<Message, tungstenite::Error>>
        + futures_util::Sink<Message, Error = tungstenite::Error>
        + Unpin,
{
    let mut decoder = Decoder::default();
    let mut current = String::new();
    let mut waiting: Vec<tokio::sync::oneshot::Sender<Result<(), ProviderError>>> = Vec::new();
    let mut steered = false;
    loop {
        let message = tokio::select! {
            Some(steer) = steers.recv(), if !current.is_empty() => {
                let event = json!({
                    "type": "response.steer",
                    "previous_response_id": current,
                    "input": steer.text,
                });
                if socket.send(Message::text(event.to_string())).await.is_err() {
                    return Err(ProviderError::cut_off());
                }
                waiting.push(steer.reply);
                continue;
            }
            m = timeout(Duration::from_secs(120), socket.next()) => m,
        };
        let text = match message {
            Ok(Some(Ok(Message::Text(text)))) => text,
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return Err(ProviderError::cut_off()),
        };
        let event: Value = serde_json::from_str(&text).map_err(|_| ProviderError::cut_off())?;
        match event["type"].as_str().unwrap_or_default() {
            "response.steer.accepted" => {
                steered = true;
                answer(&mut waiting, Ok(()));
                continue;
            }
            "response.steer.failed" => {
                let e = ProviderError::from_body(Some(400), &event);
                answer(&mut waiting, Err(e));
                continue;
            }
            // The server continues in a new response after it was steered.
            "response.incomplete"
                if steered && event["response"]["incomplete_details"]["reason"] == "steered" =>
            {
                steered = false;
                decoder = Decoder::default();
                continue;
            }
            _ => {}
        }
        if let Some(event) = decoder.push(&event)? {
            if let StreamEvent::Started { response_id } = &event {
                current.clone_from(response_id);
            }
            let done = matches!(event, StreamEvent::Completed { .. });
            if tx.send(Ok(event)).await.is_err() || done {
                return Ok(());
            }
        }
    }
}

fn answer(
    waiting: &mut Vec<tokio::sync::oneshot::Sender<Result<(), ProviderError>>>,
    result: Result<(), ProviderError>,
) {
    if !waiting.is_empty() {
        // The caller may have stopped waiting. The turn goes on either way.
        let _ = waiting.remove(0).send(result);
    }
}
