//! The conversation that is sent with each request. Every request carries all
//! of it, so old steps are shortened. That happens in batches, because each
//! rewrite makes the provider's cached prefix useless.

use serde_json::{Value, json};

const KEEP: usize = 3;
const COMPACT_AT: usize = 9;

#[derive(Debug, Default)]
pub struct History {
    /// One line per step that was shortened.
    lines: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Debug)]
struct Step {
    items: Vec<Value>,
    line: String,
}

impl History {
    /// Something the user said. Goes in as its own message, apart from all
    /// screen data.
    pub fn user(&mut self, text: &str, at_ms: u64) {
        let line = format!(
            "USER said at t={}.{:03}: {}",
            at_ms / 1000,
            at_ms % 1000,
            Value::String(text.to_owned())
        );
        let items = vec![json!({"role": "user", "content": line})];
        self.steps.push(Step { items, line });
    }

    /// What the model answered, and what came of it.
    pub fn step(&mut self, mut output: Vec<Value>, results: Vec<Value>, line: String) {
        output.extend(results);
        self.steps.push(Step { items: output, line });
        if self.steps.len() >= COMPACT_AT {
            let old = self.steps.len() - KEEP;
            let lines = self.steps.drain(..old).map(|s| s.line).filter(|l| !l.is_empty());
            self.lines.extend(lines);
        }
    }

    /// App information that is not the answer to a tool call.
    pub fn note(&mut self, text: String, line: String) {
        let items = vec![json!({"role": "user", "content": format!("APP {text}")})];
        self.steps.push(Step { items, line });
    }

    pub fn input(&self) -> Vec<Value> {
        let mut input = Vec::new();
        if !self.lines.is_empty() {
            let text = format!("EARLIER IN THIS TASK\n{}", self.lines.join("\n"));
            input.push(json!({"role": "user", "content": text}));
        }
        input.extend(self.steps.iter().flat_map(|s| s.items.iter().cloned()));
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_keeps_calls_and_results_together() {
        let mut h = History::default();
        h.user("do \"it\"\nnow", 1500);
        for i in 0..30 {
            let id = format!("c{i}");
            h.step(
                vec![json!({"type": "function_call", "call_id": id})],
                vec![json!({"type": "function_call_output", "call_id": id})],
                format!("step {i}: clicked"),
            );
            let input = h.input();
            let ids = |kind: &str| -> Vec<String> {
                input
                    .iter()
                    .filter(|v| v["type"] == kind)
                    .map(|v| v["call_id"].as_str().unwrap().to_owned())
                    .collect()
            };
            assert_eq!(ids("function_call"), ids("function_call_output"));
            assert!(ids("function_call").len() < COMPACT_AT);
            let said = input.iter().filter(|v| v.to_string().contains("USER said")).count();
            assert_eq!(said, 1, "the user's words are never dropped");
        }
        let text = h.input()[0]["content"].as_str().unwrap().to_owned();
        assert!(
            text.contains(r#"USER said at t=1.500: "do \"it\"\nnow""#) && text.contains("step 0:")
        );
    }
}
