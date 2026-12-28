//! Stands in for the model. `Solver` follows the known solution of a task, which
//! proves that the task, the agent and the checks fit together. `Claimer` does
//! nothing and says it is done, which proves that the checks notice.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use updraft_core::BillingPath;
use updraft_providers::{
    Capabilities, EventStream, ModelInfo, ModelProvider, ProviderError, Replay, TurnRequest,
};

use crate::task::{Ending, Task};

/// Where the drawing begins on `shapes.html`.
const CANVAS: (i32, i32) = (25, 76);
/// How often to wait for something that is not on the screen yet.
const PATIENCE: u32 = 4;

pub struct Solver {
    turns: Vec<Vec<Vec<String>>>,
    /// The size of the page.
    page: (f64, f64),
    last: Value,
    progress: Mutex<(usize, u32)>,
    replay: Replay,
}

impl Solver {
    pub fn new(task: &Task, page: (f64, f64)) -> Self {
        let status = match task.finish {
            Some(Ending::PartlyDone) => "partly_done",
            Some(Ending::CouldNotDo) => "could_not_do",
            _ => "done",
        };
        let says = if task.says.is_empty() { "The script has ended." } else { &task.says };
        Self {
            turns: task.solution.clone(),
            page,
            last: json!({"status": status, "summary": says, "evidence": "The script has ended."}),
            progress: Mutex::default(),
            replay: Replay::default(),
        }
    }

    /// Says that it is done at once.
    pub fn claimer() -> Self {
        Self {
            turns: Vec::new(),
            page: (1.0, 1.0),
            last: json!({"status": "done", "summary": "Done.", "evidence": "It is done."}),
            progress: Mutex::default(),
            replay: Replay::default(),
        }
    }

    fn next(&self, input: &[Value]) -> (&'static str, Value) {
        let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(turn) = self.turns.get(progress.0) else { return ("finish", self.last.clone()) };
        let screen = latest_screen(input);
        let actions: Result<Vec<Value>, String> =
            turn.iter().map(|s| action(s, &screen, self.page)).collect();
        let act = |actions: Value| json!({"say": "Following the script", "actions": actions, "expect": {"kind": "none", "value": null}});
        match actions {
            Ok(actions) => {
                *progress = (progress.0 + 1, 0);
                ("act", act(json!(actions)))
            }
            // Like a person: look a moment later, then further down.
            Err(_) if progress.1 > 0 && progress.1 < PATIENCE => {
                progress.1 += 1;
                let down =
                    json!({"op": "scroll", "target": null, "direction": "down", "notches": 4});
                ("act", act(json!([down])))
            }
            Err(missing) if progress.1 == 0 => {
                progress.1 = 1;
                let wait = json!({"op": "wait", "for": {"kind": "element_appears", "value": missing}, "timeout_ms": 1500});
                ("act", act(json!([wait])))
            }
            Err(missing) => {
                let summary = format!("The script did not find {missing}.");
                ("finish", json!({"status": "could_not_do", "summary": summary, "evidence": ""}))
            }
        }
    }
}

/// The text of the newest snapshot that the model was sent.
pub fn latest_screen(input: &[Value]) -> String {
    let mut found = String::new();
    let mut open: Vec<&Value> = input.iter().rev().collect();
    while let Some(v) = open.pop() {
        match v {
            Value::String(s) if s.contains("SNAPSHOT s") => found.clone_from(s),
            Value::Array(all) => open.extend(all.iter().rev()),
            Value::Object(all) => open.extend(all.values()),
            _ => {}
        }
    }
    found
}

/// Finds the ID of an element, as the model would.
pub fn find(screen: &str, role: &str, name: &str, exact: bool) -> Option<String> {
    let role = format!(" {role} ");
    screen.lines().find_map(|line| {
        let (id, rest) = line.split_once(&role)?;
        let text = serde_json::Deserializer::from_str(rest).into_iter::<String>().next()?.ok()?;
        let fits = if exact { text == name } else { text.starts_with(name) };
        (fits && id.starts_with('s') && !id.contains(' ')).then(|| id.to_owned())
    })
}

fn action(step: &[String], screen: &str, page: (f64, f64)) -> Result<Value, String> {
    let part = |i: usize| step.get(i).map_or("", String::as_str);
    let number = |i: usize| part(i).parse::<i32>().unwrap_or(0);
    let element = |exact| {
        find(screen, part(1), part(2), exact)
            .map(|el| json!({ "el": el }))
            .ok_or_else(|| part(2).to_owned())
    };
    let click =
        |target: Value| json!({"op": "click", "target": target, "button": "left", "count": 1});
    Ok(match part(0) {
        "click" => click(element(part(3) == "exact")?),
        "type" => {
            json!({"op": "type", "target": element(false)?, "text": part(3), "replace": true})
        }
        "scroll" => {
            json!({"op": "scroll", "target": null, "direction": "down", "notches": number(1)})
        }
        "wait" => {
            json!({"op": "wait", "for": {"kind": "element_appears", "value": part(1)}, "timeout_ms": 4000})
        }
        "at" => {
            let line = screen.lines().rev().find_map(|l| l.strip_prefix("IMAGE "));
            let mut words = line.ok_or("a picture")?.split(' ');
            let image = words.next().unwrap_or_default();
            let size = words.next().and_then(|w| w.split_once('x'));
            let size = size.and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
            let (w, h): (f64, f64) = size.ok_or("the size of the picture")?;
            // The picture can have another scale, and the bars of the browser are
            // above the page.
            let scale = w / page.0;
            let x = f64::from(CANVAS.0 + number(1)) * scale;
            let y = h - (page.1 - f64::from(CANVAS.1 + number(2))) * scale;
            let (x, y) = (x.round() as i32, y.round() as i32);
            click(json!({"image": image, "x": x, "y": y}))
        }
        "key" => json!({"op": "key", "keys": part(1)}),
        "text" => json!({"op": "type", "target": null, "text": part(1), "replace": false}),
        "open_item" => {
            let target = element(true)?;
            json!({"op": "click", "target": target, "button": "left", "count": 2})
        }
        other => return Err(format!("the step {other}")),
    })
}

/// The raw events of an answer that calls one tool.
pub fn answer(n: usize, tool: &str, args: &Value) -> Vec<Value> {
    let (id, call, text) = (format!("fc_{n}"), format!("call_{n}"), args.to_string());
    let item = |a: &str| json!({"type": "function_call", "id": id, "call_id": call, "name": tool, "arguments": a});
    vec![
        json!({"type": "response.created", "response": {"id": format!("script_{n}")}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": item("")}),
        json!({"type": "response.function_call_arguments.delta", "item_id": id, "delta": text}),
        json!({"type": "response.function_call_arguments.done", "item_id": id, "arguments": text}),
        json!({"type": "response.completed", "response": {"id": format!("script_{n}"), "output": [item(&text)], "usage": {}}}),
    ]
}

#[async_trait]
impl ModelProvider for Solver {
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.replay.list_models().await
    }

    async fn stream(
        &self,
        request: TurnRequest,
        cancel: CancellationToken,
    ) -> Result<EventStream, ProviderError> {
        let (tool, args) = self.next(&request.input);
        self.replay.push_turn(answer(self.replay.requests().len(), tool, &args));
        self.replay.stream(request, cancel).await
    }

    fn capabilities(&self) -> &Capabilities {
        self.replay.capabilities()
    }

    async fn steer(&self, text: &str) -> Result<(), ProviderError> {
        self.replay.steer(text).await
    }

    fn billing(&self) -> BillingPath {
        BillingPath::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_elements_by_their_visible_name() {
        let screen = "SNAPSHOT s2 t=0.1\ns2:1 button \"Star \\\"A\\\"\" [1,2,3,4]\n\
                      s2:2 button \"Archive (0)\" [1,2,3,4]\ns2:3 button \"Archive\" [1,2,3,4]\n\
                      s2:4 text \"x button \\\"Archive\\\"\" [1,2,3,4]\n";
        assert_eq!(find(screen, "button", "Star \"A", false).as_deref(), Some("s2:1"));
        assert_eq!(find(screen, "button", "Archive", true).as_deref(), Some("s2:3"));
        assert_eq!(find(screen, "edit", "Archive", false), None);
        let input = [
            json!({"content": [{"text": "SNAPSHOT s1 old"}]}),
            json!({"content": [{"text": screen}]}),
        ];
        assert_eq!(latest_screen(&input), screen);
    }
}
