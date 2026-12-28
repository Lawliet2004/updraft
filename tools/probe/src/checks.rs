use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{StreamExt, future::join_all};
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use updraft_providers::{
    ErrorKind, EventStream, Feature, ModelProvider, OpenAi, ProviderError, StreamEvent, Usage,
};

use crate::Result;

const EFFORTS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];

/// What one request showed.
#[derive(Debug, Default)]
struct Run {
    first_token: Option<Duration>,
    args_done: Option<Duration>,
    pieces: usize,
    args: String,
    output: Vec<Value>,
    usage: Usage,
}

#[derive(Serialize)]
struct Verdict {
    works: bool,
    /// The server said no. Other failures, such as a bad connection, do not
    /// show whether something is possible.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    refused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

fn verdict<T>(result: &Result<T, ProviderError>) -> Verdict {
    Verdict {
        works: result.is_ok(),
        refused: result.as_ref().is_err_and(|e| {
            matches!(e.kind, ErrorKind::BadRequest | ErrorKind::Unsupported { .. })
        }),
        detail: result.as_ref().err().map(|e| match &e.code {
            Some(code) => format!("{code}: {e}"),
            None => e.to_string(),
        }),
    }
}

/// These end the whole run. Going on would only waste the user's allowance.
fn is_final(e: &ProviderError) -> bool {
    matches!(
        e.kind,
        ErrorKind::UsageLimit
            | ErrorKind::NotEligible
            | ErrorKind::SignInRequired
            | ErrorKind::InvalidUser
            | ErrorKind::SpendCap
    )
}

fn tool() -> Value {
    json!({
        "type": "function", "name": "act", "strict": true,
        "description": "Press one button on the screen.",
        "parameters": {
            "type": "object",
            "properties": {
                "say": {"type": "string", "description": "What you do now, at most 8 words."},
                "button": {"type": "string"},
                "steps": {"type": "array", "items": {"type": "string"},
                          "description": "Five short steps, in order."}
            },
            "required": ["say", "button", "steps"], "additionalProperties": false
        }
    })
}

fn body(model: &str, effort: Option<&str>, content: Value) -> Value {
    let mut b = json!({
        "model": model,
        "instructions": "You operate a computer. Always answer by calling act once.",
        "input": [{"role": "user", "content": content}],
        "tools": [tool()],
        "tool_choice": "required",
        "store": false,
        "stream": true,
    });
    if let Some(effort) = effort {
        b["reasoning"] = json!({ "effort": effort });
    }
    b
}

fn ask() -> Value {
    json!("The window shows two buttons: \"New mail\" and \"Search\". Start a new mail.")
}

async fn read(start: Instant, mut events: EventStream) -> Result<Run, ProviderError> {
    let mut run = Run::default();
    while let Some(event) = events.next().await {
        match event? {
            StreamEvent::ToolDelta { delta, .. } => {
                run.first_token.get_or_insert_with(|| start.elapsed());
                run.pieces += 1;
                run.args.push_str(&delta);
            }
            StreamEvent::TextDelta { .. } => {
                run.first_token.get_or_insert_with(|| start.elapsed());
            }
            StreamEvent::ToolDone { arguments, .. } => {
                run.args_done = Some(start.elapsed());
                run.args = arguments;
            }
            StreamEvent::Completed { output, usage, .. } => {
                run.output = output;
                run.usage = usage;
            }
            StreamEvent::Started { .. } | StreamEvent::ToolStarted { .. } => {}
        }
    }
    Ok(run)
}

async fn send(p: &OpenAi, body: &Value) -> Result<Run, ProviderError> {
    let start = Instant::now();
    read(start, p.stream_raw(body, CancellationToken::new()).await?).await
}

/// Luna and Terra as the live list names them, unless the user chose.
async fn choose(p: &OpenAi, wanted: Vec<String>, report: &mut Value) -> Result<Vec<String>> {
    let models = p.list_models().await?;
    println!("{} models are listed for this account.", models.len());
    let slugs: Vec<&str> = models.iter().map(|m| m.slug.as_str()).collect();
    report["models_listed"] = json!(slugs);
    report["luna_listed"] = json!(slugs.contains(&"gpt-6-luna"));
    report["terra_listed"] = json!(slugs.iter().find(|s| s.contains("terra")));
    if !wanted.is_empty() {
        return Ok(wanted);
    }
    let chosen: Vec<String> = slugs
        .iter()
        .filter(|s| **s == "gpt-6-luna" || s.contains("6.1-terra"))
        .map(|s| (*s).to_owned())
        .collect();
    if chosen.is_empty() {
        return Err(format!(
            "neither Luna nor Terra 6.1 is listed. Choose with --models from: {}",
            slugs.join(", ")
        )
        .into());
    }
    Ok(chosen)
}

fn load(out: &Path) -> Value {
    std::fs::read(out)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| json!({}))
}

fn save(out: &Path, report: &Value) -> Result<()> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(out, serde_json::to_string_pretty(report)? + "\n")?;
    println!("Saved {}", out.display());
    Ok(())
}

/// What the app may rely on. A feature must work with every tested model. One
/// without a clear result is left out, which means "not tested".
fn features(models: &Value) -> BTreeMap<Feature, bool> {
    let tests = [
        (Feature::Images, "image"),
        (Feature::OriginalDetail, "image_original"),
        (Feature::WebSocket, "websocket"),
        (Feature::Steering, "steer"),
        (Feature::FastTier, "service_tier_priority"),
        (Feature::EncryptedReasoning, "encrypted_reasoning"),
    ];
    let models: Vec<&Value> = models.as_object().into_iter().flat_map(|m| m.values()).collect();
    let mut known = BTreeMap::new();
    for (feature, name) in tests {
        if models.iter().any(|m| m[name]["refused"] == true) {
            known.insert(feature, false);
        } else if !models.is_empty() && models.iter().all(|m| m[name]["works"] == true) {
            known.insert(feature, true);
        }
    }
    known
}

/// `features_file` is where the app looks for the result.
pub async fn run(
    p: &OpenAi,
    route: &str,
    wanted: Vec<String>,
    out: &Path,
    features_file: &Path,
) -> Result<()> {
    let mut all = load(out);
    let mut report = json!({ "os": std::env::consts::OS });
    let models = choose(p, wanted, &mut report).await?;
    // Models do not depend on each other, so test them side by side.
    let results = join_all(models.iter().map(|m| test_model(p, m))).await;
    let mut stopped = None;
    for (model, (result, error)) in models.iter().zip(results) {
        println!("\n{model}\n{}", serde_json::to_string_pretty(&result)?);
        report["models"][model] = result;
        stopped = stopped.or(error);
    }
    report["complete"] = json!(stopped.is_none());
    let known = features(&report["models"]);
    updraft_core::config::write_atomic(features_file, &serde_json::to_vec(&known)?)?;
    if let Some(old) = all[route].get("latency") {
        report["latency"] = old.clone();
    }
    all[route] = report;
    save(out, &all)?;
    stopped.map_or(Ok(()), |e| Err(format!("stopped early: {e}").into()))
}

/// Returns the results, and the error that ended the tests early, if any.
async fn test_model(p: &OpenAi, model: &str) -> (Value, Option<ProviderError>) {
    let mut r = json!({});
    macro_rules! record {
        ($name:expr, $result:expr) => {{
            let result = $result;
            r[$name] = json!(verdict(&result));
            if let Err(e) = &result
                && is_final(e)
            {
                return (r, Some(e.clone()));
            }
            result.ok()
        }};
    }

    // 2 and 3: tools, and whether the arguments arrive in pieces.
    let base = record!("function_tool", send(p, &body(model, None, ask())).await);
    if let Some(run) = &base {
        r["arguments"] = json!({
            "pieces": run.pieces,
            "characters": run.args.len(),
            "streamed": run.pieces > 1,
            "say_came_first": run.args.trim_start().starts_with("{\"say\""),
        });
    }

    // 4: images.
    let image = |detail: &str| {
        let url = format!("data:image/png;base64,{}", STANDARD.encode(include_bytes!("red.png")));
        json!([
            {"type": "input_text", "text": "Set button to the main colour of this image, one English word."},
            {"type": "input_image", "image_url": url, "detail": detail}
        ])
    };
    for (name, detail) in [("image", "high"), ("image_original", "original")] {
        if let Some(run) = record!(name, send(p, &body(model, Some("low"), image(detail))).await) {
            r[name]["read_correctly"] = json!(run.args.to_lowercase().contains("red"));
        }
    }

    // 5: reasoning efforts.
    let mut efforts = BTreeMap::new();
    for effort in EFFORTS {
        let result = send(p, &body(model, Some(effort), ask())).await;
        efforts.insert(effort, verdict(&result));
        if let Err(e) = &result
            && is_final(e)
        {
            r["efforts"] = json!(efforts);
            return (r, Some(e.clone()));
        }
    }
    r["efforts"] = json!(efforts);

    // 6 and 7: WebSocket mode and steering.
    let start = Instant::now();
    let socket = async {
        read(start, p.stream_ws(body(model, None, ask()), CancellationToken::new()).await?).await
    };
    if record!("websocket", socket.await).is_some() {
        record!("steer", steer(p, model).await);
    }

    // 8: a faster tier.
    let mut fast = body(model, None, ask());
    fast["service_tier"] = json!("priority");
    record!("service_tier_priority", send(p, &fast).await);

    // 9: send the reasoning back with the tool result.
    if let Some(first) =
        record!("encrypted_reasoning_first", send(p, &body(model, Some("medium"), ask())).await)
    {
        let returned = first.output.iter().any(|i| i["encrypted_content"].is_string());
        let mut next = body(model, Some("medium"), ask());
        let mut input = vec![next["input"][0].clone()];
        input.extend(first.output.iter().cloned());
        for call in first.output.iter().filter(|i| i["type"] == "function_call") {
            input.push(json!({"type": "function_call_output", "call_id": call["call_id"],
                              "output": "The compose window opened. Now press Search."}));
        }
        next["input"] = json!(input);
        record!("encrypted_reasoning", send(p, &next).await);
        r["encrypted_reasoning"]["returned"] = json!(returned);
    }
    (r, None)
}

async fn steer(p: &OpenAi, model: &str) -> Result<(), ProviderError> {
    let mut b =
        body(model, Some("low"), json!("Count from 1 to 200 in words, separated by commas."));
    b["instructions"] = json!("Follow the user.");
    if let Some(fields) = b.as_object_mut() {
        fields.remove("tools");
        fields.remove("tool_choice");
    }
    let cancel = CancellationToken::new();
    let mut events = p.stream_ws(b, cancel.clone()).await?;
    p.capabilities().record(Feature::Steering, true);
    let (mut asked, mut text) = (false, String::new());
    let read = async {
        while let Some(event) = events.next().await {
            if let StreamEvent::TextDelta { delta } = event? {
                text.push_str(&delta);
                if !std::mem::replace(&mut asked, true) {
                    p.steer("Stop counting. Reply only with the word done.").await?;
                }
            }
        }
        Ok(())
    };
    let result = tokio::time::timeout(Duration::from_secs(40), read).await;
    cancel.cancel();
    result
        .unwrap_or_else(|_| Err(ProviderError::new(ErrorKind::Failed, "no end in 40 seconds")))?;
    // Sending it is not enough. The model must have followed it.
    let text = text.to_lowercase();
    if text.contains("done") && !text.contains("two hundred") {
        Ok(())
    } else {
        Err(ProviderError::new(ErrorKind::Failed, "it was sent, but the model did not follow it"))
    }
}

pub async fn bench(
    p: &OpenAi,
    route: &str,
    wanted: Vec<String>,
    out: &Path,
    runs: usize,
    efforts: &[String],
) -> Result<()> {
    let mut all = load(out);
    let mut report = json!({});
    let models = choose(p, wanted, &mut report).await?;
    println!("Sending up to {} short requests.", models.len() * efforts.len() * runs);
    let stop = CancellationToken::new();
    // One lane per model and effort. Runs inside a lane are one at a time, so
    // they do not slow each other down.
    let lanes = models.iter().flat_map(|m| efforts.iter().map(move |e| (m, e))).map(|(m, e)| {
        let stop = &stop;
        async move {
            let (mut first, mut done, mut usage) = (Vec::new(), Vec::new(), Usage::default());
            let mut errors = Vec::new();
            for _ in 0..runs {
                if stop.is_cancelled() {
                    break;
                }
                match send(p, &body(m, Some(e), ask())).await {
                    Ok(run) => {
                        first.extend(run.first_token);
                        done.extend(run.args_done);
                        usage.input += run.usage.input;
                        usage.output += run.usage.output;
                    }
                    Err(error) => {
                        if is_final(&error) {
                            stop.cancel();
                        }
                        errors.push(error.to_string());
                    }
                }
            }
            (
                m,
                e,
                json!({
                    "runs": done.len(), "errors": errors,
                    "first_token_ms": percentiles(first), "arguments_done_ms": percentiles(done),
                    "input_tokens": usage.input, "output_tokens": usage.output,
                }),
            )
        }
    });
    let mut latency = json!({});
    for (model, effort, result) in join_all(lanes).await {
        println!("{model} {effort}: {result}");
        latency[model][effort] = result;
    }
    if !all[route].is_object() {
        all[route] = json!({});
    }
    all[route]["latency"] = latency;
    save(out, &all)?;
    if stop.is_cancelled() {
        return Err("stopped early because the account reached a limit or was refused".into());
    }
    Ok(())
}

/// Nearest-rank percentiles, in whole milliseconds.
fn percentiles(mut times: Vec<Duration>) -> Value {
    times.sort_unstable();
    let at = |p: usize| {
        let rank = (times.len() * p).div_ceil(100).max(1);
        times.get(rank - 1).map(|d| d.as_millis())
    };
    json!({ "p50": at(50), "p95": at(95) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let times = (1..=20).map(Duration::from_millis).collect();
        assert_eq!(percentiles(times), json!({"p50": 10, "p95": 19}));
        assert_eq!(percentiles(Vec::new()), json!({"p50": null, "p95": null}));
    }

    #[test]
    fn the_app_relies_only_on_clear_results() {
        let models = json!({
            "luna": {"image": {"works": true}, "websocket": {"works": true},
                     "steer": {"works": true}, "image_original": {"works": false}},
            "terra": {"image": {"works": true}, "websocket": {"works": false, "refused": true},
                      "steer": {"works": false}},
        });
        let known = features(&models);
        assert_eq!(
            known,
            [(Feature::Images, true), (Feature::WebSocket, false)].into_iter().collect()
        );
        assert!(features(&json!({})).is_empty());
    }
}
