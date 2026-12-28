//! Contract tests: how the client behaves when the server is good, slow,
//! broken, or says no.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use updraft_auth::Secret;
use updraft_providers::{
    Capabilities, ErrorKind, EventStream, Feature, ModelProvider, OpenAi, Price, ProviderError,
    SpendMeter, StreamEvent, TurnRequest,
};
use updraft_testkit::{MockServer, Reply};

fn sse(events: &[Value]) -> Vec<u8> {
    events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect::<String>()
        .into_bytes()
}

fn answer() -> Vec<Value> {
    let item = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "act",
                      "arguments": "{\"say\":\"Öffne\"}"});
    vec![
        json!({"type": "response.created", "response": {"id": "resp_1"}}),
        json!({"type": "response.some_future_event", "x": 1}),
        json!({"type": "response.output_item.added", "output_index": 0, "item":
               {"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "act", "arguments": ""}}),
        json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "{\"say\":"}),
        json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "\"Öffne\"}"}),
        json!({"type": "response.function_call_arguments.done", "item_id": "fc_1",
               "arguments": "{\"say\":\"Öffne\"}"}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
        json!({"type": "response.completed", "response": {"id": "resp_1", "output": [], "usage":
               {"input_tokens": 1000, "input_tokens_details": {"cached_tokens": 400},
                "output_tokens": 50, "output_tokens_details": {"reasoning_tokens": 20}}}}),
    ]
}

fn provider(server: &MockServer) -> OpenAi {
    let key = Some(Secret::new("sk-test"));
    OpenAi::compatible(&server.url, key, Capabilities::default(), None).unwrap()
}

fn request() -> TurnRequest {
    TurnRequest {
        model: "gpt-6-luna".into(),
        instructions: "i".into(),
        input: vec![json!({"role": "user", "content": "hi"})],
        tools: vec![json!({"type": "function", "name": "act"})],
        effort: Some("low".into()),
        service_tier: Some("priority".into()),
        ..TurnRequest::default()
    }
}

async fn collect(mut s: EventStream) -> (Vec<StreamEvent>, Option<ProviderError>) {
    let mut events = Vec::new();
    while let Some(item) = s.next().await {
        match item {
            Ok(e) => events.push(e),
            Err(e) => return (events, Some(e)),
        }
    }
    (events, None)
}

async fn run(reply: Reply) -> (Vec<StreamEvent>, Option<ProviderError>) {
    let server = MockServer::start(move |_| reply.clone()).await;
    match provider(&server).stream(request(), CancellationToken::new()).await {
        Ok(s) => collect(s).await,
        Err(e) => (Vec::new(), Some(e)),
    }
}

#[tokio::test]
async fn a_good_answer_survives_one_byte_chunks() {
    let bytes = sse(&answer());
    let (events, error) = run(Reply::stream(bytes.chunks(1).map(<[u8]>::to_vec).collect())).await;
    assert_eq!(error, None);
    let streamed: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolDelta { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, "{\"say\":\"Öffne\"}");
    let Some(StreamEvent::Completed { output, usage, .. }) = events.last() else {
        panic!("not completed: {events:?}")
    };
    assert_eq!(output[0]["call_id"], "call_1", "items come from the stream when output is empty");
    assert_eq!((usage.input, usage.cached, usage.output, usage.reasoning), (1000, 400, 50, 20));
}

#[tokio::test]
async fn the_request_has_only_allowed_fields() {
    let server = MockServer::start(|_| Reply::stream(vec![sse(&answer())])).await;
    let s = provider(&server).stream(request(), CancellationToken::new()).await.unwrap();
    collect(s).await;
    let sent = &server.requests("/responses")[0];
    assert_eq!(sent.headers["authorization"], "Bearer sk-test");
    let body = sent.json();
    let mut fields: Vec<_> = body.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "input",
            "instructions",
            "model",
            "parallel_tool_calls",
            "reasoning",
            "service_tier",
            "store",
            "stream",
            "tools"
        ]
    );
    assert_eq!((&body["store"], &body["stream"]), (&json!(false), &json!(true)));
}

#[tokio::test]
async fn every_bad_ending_is_an_error() {
    let mut events = answer();
    events.pop();
    let cut = Reply::stream(vec![sse(&events)]);
    let half = Reply::stream(vec![sse(&events[..3]), b"data: {\"type\":\"resp".to_vec()]);
    for reply in [cut.clone(), cut.cut_off(), half] {
        assert_eq!(run(reply).await.1.unwrap().kind, ErrorKind::CutOff);
    }
    let last = |e: Value| {
        let mut all = answer();
        all.pop();
        all.push(e);
        Reply::stream(vec![sse(&all)])
    };
    let limit = json!({"code": "subscription_sharing_usage_limit_exceeded", "message": "m"});
    let failed = last(json!({"type": "response.failed", "response": {"id": "r", "error": limit}}));
    assert_eq!(run(failed).await.1.unwrap().kind, ErrorKind::UsageLimit);
    let incomplete = last(json!({"type": "response.incomplete",
        "response": {"incomplete_details": {"reason": "content_filter"}}}));
    assert_eq!(
        run(incomplete).await.1.unwrap().kind,
        ErrorKind::Incomplete { reason: "content_filter".into() }
    );
    let error = last(json!({"type": "error", "code": "server_error", "message": "m"}));
    assert_eq!(run(error).await.1.unwrap().kind, ErrorKind::Unavailable);
    let orphan = Reply::stream(vec![sse(&[
        json!({"type": "response.function_call_arguments.delta", "item_id": "fc_9", "delta": "{"}),
    ])]);
    assert_eq!(run(orphan).await.1.unwrap().kind, ErrorKind::Failed);
}

#[tokio::test]
async fn retries_are_only_for_busy_servers() {
    for (status, code, calls) in [
        (503, "subscription_sharing_usage_unavailable", 2),
        (429, "subscription_sharing_usage_limit_exceeded", 1),
        (400, "subscription_sharing_unsupported_capability", 1),
        (403, "subscription_sharing_user_not_eligible", 1),
    ] {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let server = MockServer::start(move |_| {
            if c.fetch_add(1, SeqCst) == 0 {
                Reply::json(status, &json!({"error": {"code": code, "param": "service_tier"}}))
                    .header("x-request-id", "req_1")
            } else {
                Reply::stream(vec![sse(&answer())])
            }
        })
        .await;
        let p = provider(&server);
        let result = p.stream(request(), CancellationToken::new()).await;
        assert_eq!(count.load(SeqCst), calls, "{code}");
        if calls == 1 {
            assert_eq!(result.err().unwrap().request_id.as_deref(), Some("req_1"));
        }
        if status == 400 {
            // The refused field is remembered and left out next time.
            assert_eq!(p.capabilities().get(Feature::FastTier), Some(false));
            collect(p.stream(request(), CancellationToken::new()).await.unwrap()).await;
            assert!(server.requests("/responses")[1].json().get("service_tier").is_none());
        }
    }
}

#[tokio::test]
async fn cancel_is_immediate() {
    let events = answer();
    let reply = Reply::stream(vec![sse(&events[..3]), sse(&events[3..])])
        .pause_before_last(Duration::from_secs(20));
    let server = MockServer::start(move |_| reply.clone()).await;
    let cancel = CancellationToken::new();
    let mut s = provider(&server).stream(request(), cancel.clone()).await.unwrap();
    s.next().await.unwrap().unwrap();
    let start = Instant::now();
    cancel.cancel();
    let (_, error) = collect(s).await;
    assert_eq!(error.unwrap().kind, ErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_millis(200));
}

#[tokio::test]
async fn both_model_list_shapes_are_read() {
    let plan = json!({"models": [
        {"slug": "gpt-6-luna", "display_name": "Luna", "visibility": "list"},
        {"slug": "internal", "display_name": "Hidden", "visibility": "hide"}]});
    let api = json!({"data": [{"id": "gpt-6-luna"}]});
    for (body, name) in [(plan, "Luna"), (api, "gpt-6-luna")] {
        let server = MockServer::start(move |_| Reply::json(200, &body)).await;
        let models = provider(&server).list_models().await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(
            (models[0].slug.as_str(), models[0].display_name.as_str()),
            ("gpt-6-luna", name)
        );
    }
}

#[tokio::test]
async fn the_daily_cap_blocks_the_next_request() {
    let server = MockServer::start(|_| Reply::stream(vec![sse(&answer())])).await;
    let file = std::env::temp_dir().join(format!("updraft-spend-{}.json", std::process::id()));
    let price = Price { input: 1000.0, cached: 0.0, output: 0.0 };
    let meter = Arc::new(SpendMeter::open(&file, Some(0.5), Some(price)));
    let p = OpenAi::compatible(&server.url, None, Capabilities::default(), Some(meter.clone()))
        .unwrap();
    collect(p.stream(request(), CancellationToken::new()).await.unwrap()).await;
    assert!((meter.spent_today() - 0.6).abs() < 1e-9);
    let blocked = p.stream(request(), CancellationToken::new()).await.err().unwrap();
    assert_eq!(blocked.kind, ErrorKind::SpendCap);
    // The estimate survives a restart.
    assert!(SpendMeter::open(&file, Some(0.5), Some(price)).check("m").is_err());
    std::fs::remove_file(file).unwrap();
}

#[test]
fn keys_never_travel_over_plain_http() {
    let make = |url| OpenAi::compatible(url, None, Capabilities::default(), None);
    assert!(make("http://example.test/v1").is_err());
    assert!(make("http://localhost.evil.test/v1").is_err());
    assert!(make("https://example.test/v1").is_ok());
    assert!(make("http://127.0.0.1:11434/v1").is_ok());
}
