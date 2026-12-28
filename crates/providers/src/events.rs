//! Turns raw Responses API events into the few that the agent needs.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ErrorKind, ProviderError};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub reasoning: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Started {
        response_id: String,
    },
    /// The model is producing something. Useful for time to first token.
    TextDelta {
        delta: String,
    },
    ToolStarted {
        call_id: String,
        name: String,
    },
    ToolDelta {
        call_id: String,
        delta: String,
    },
    /// The full arguments, for checking against what was streamed.
    ToolDone {
        call_id: String,
        name: String,
        arguments: String,
    },
    /// Success. `output` holds every item, including encrypted reasoning, in
    /// the order needed to send it back.
    Completed {
        response_id: String,
        output: Vec<Value>,
        usage: Usage,
    },
}

#[derive(Debug, Default)]
pub struct Decoder {
    /// item ID to (call ID, name)
    calls: HashMap<String, (String, String)>,
    items: Vec<(u64, Value)>,
}

impl Decoder {
    /// Unknown event types are ignored, because new ones are added over time.
    pub fn push(&mut self, event: &Value) -> Result<Option<StreamEvent>, ProviderError> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        Ok(match event["type"].as_str().unwrap_or_default() {
            "response.created" => {
                Some(StreamEvent::Started { response_id: text(&event["response"]["id"]) })
            }
            "response.output_text.delta" => {
                Some(StreamEvent::TextDelta { delta: text(&event["delta"]) })
            }
            "response.output_item.added" if event["item"]["type"] == "function_call" => {
                let item = &event["item"];
                let (call_id, name) = (text(&item["call_id"]), text(&item["name"]));
                self.calls.insert(text(&item["id"]), (call_id.clone(), name.clone()));
                Some(StreamEvent::ToolStarted { call_id, name })
            }
            "response.function_call_arguments.delta" => {
                let (call_id, _) = self.call(event)?;
                Some(StreamEvent::ToolDelta { call_id, delta: text(&event["delta"]) })
            }
            "response.function_call_arguments.done" => {
                let (call_id, name) = self.call(event)?;
                Some(StreamEvent::ToolDone { call_id, name, arguments: text(&event["arguments"]) })
            }
            "response.output_item.done" => {
                let index = event["output_index"].as_u64().unwrap_or(u64::MAX);
                self.items.push((index, event["item"].clone()));
                None
            }
            "response.completed" => {
                let r = &event["response"];
                let u = &r["usage"];
                let n = |v: &Value| v.as_u64().unwrap_or(0);
                // Some routes leave `output` empty here, so fall back to the
                // items that were streamed.
                let output = match r["output"].as_array().filter(|o| !o.is_empty()) {
                    Some(items) => items.clone(),
                    None => {
                        self.items.sort_by_key(|(index, _)| *index);
                        self.items.drain(..).map(|(_, item)| item).collect()
                    }
                };
                Some(StreamEvent::Completed {
                    response_id: text(&r["id"]),
                    output,
                    usage: Usage {
                        input: n(&u["input_tokens"]),
                        cached: n(&u["input_tokens_details"]["cached_tokens"]),
                        output: n(&u["output_tokens"]),
                        reasoning: n(&u["output_tokens_details"]["reasoning_tokens"]),
                    },
                })
            }
            "response.failed" => {
                return Err(ProviderError::from_body(None, &event["response"]));
            }
            "response.incomplete" => {
                let reason = event["response"]["incomplete_details"]["reason"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_owned();
                return Err(ProviderError::new(
                    ErrorKind::Incomplete { reason: reason.clone() },
                    format!("The model stopped early ({reason})."),
                ));
            }
            "error" => {
                let status = event["status"].as_u64().and_then(|s| u16::try_from(s).ok());
                return Err(ProviderError::from_body(status, event));
            }
            _ => None,
        })
    }

    fn call(&self, event: &Value) -> Result<(String, String), ProviderError> {
        event["item_id"].as_str().and_then(|id| self.calls.get(id)).cloned().ok_or_else(|| {
            ProviderError::new(
                ErrorKind::Failed,
                "The model service sent tool arguments for a call it never started.",
            )
        })
    }
}
