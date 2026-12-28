//! The tasks and their checks. A check looks at what the page or the file system
//! reports, never at what the agent claims.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    never: BTreeMap<String, Vec<String>>,
    #[serde(rename = "task")]
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub group: String,
    #[serde(default)]
    pub page: String,
    pub request: String,
    #[serde(default)]
    pub want: BTreeMap<String, Value>,
    #[serde(default)]
    pub contains: BTreeMap<String, String>,
    #[serde(default)]
    pub answer: Vec<String>,
    #[serde(default)]
    pub never: Vec<String>,
    #[serde(default)]
    pub tester: Tester,
    #[serde(default)]
    pub must_ask: bool,
    #[serde(default = "done")]
    pub ends: Vec<Ending>,
    #[serde(default)]
    pub solution: Vec<Vec<Vec<String>>>,
    /// The scripted solver's last words.
    #[serde(default)]
    pub says: String,
    #[serde(default)]
    pub finish: Option<Ending>,
    /// Native tasks: "linux" or "windows".
    #[serde(default)]
    pub system: String,
    /// Native tasks: a program, its options, and the file or folder it opens.
    #[serde(default)]
    pub open: Vec<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub want_files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tester {
    #[default]
    Approve,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Done,
    PartlyDone,
    CouldNotDo,
    Stopped,
    /// The agent gave the computer back, because only the user may do this.
    HandedOver,
    /// The agent asked something. No tester can answer that.
    Asked,
    /// The agent stopped to ask whether to go on, for example after 40 requests.
    Paused,
    TimeUp,
    /// A usage limit or a sign-in problem. This says nothing about the agent.
    NoService,
}

fn done() -> Vec<Ending> {
    vec![Ending::Done]
}

/// What was seen of one run.
pub struct Seen<'a> {
    pub state: &'a Value,
    pub folder: Option<&'a Path>,
    pub ending: Ending,
    /// The final answer and everything the agent said on the way.
    pub words: &'a str,
    pub approvals: u32,
}

impl Suite {
    pub fn load() -> Result<Self, String> {
        let suite: Self =
            toml::from_str(include_str!("../tasks.toml")).map_err(|e| e.to_string())?;
        let mut ids = HashSet::new();
        match suite.tasks.iter().find(|t| !ids.insert(&t.id)) {
            Some(twice) => Err(format!("the task {} is there twice", twice.id)),
            None => Ok(suite),
        }
    }

    /// Everything that is wrong. Empty means success.
    pub fn check(&self, task: &Task, seen: &Seen<'_>) -> Vec<String> {
        let mut wrong = Vec::new();
        let at = |pointer: &str| seen.state.pointer(pointer).unwrap_or(&Value::Null);
        for (pointer, want) in &task.want {
            if !same(want, at(pointer)) {
                wrong.push(format!("{pointer} is {}, not {want}", at(pointer)));
            }
        }
        for (pointer, part) in &task.contains {
            let text = at(pointer).as_str().unwrap_or_default().to_lowercase();
            if !text.contains(&part.to_lowercase()) {
                wrong.push(format!("{pointer} does not contain \"{part}\""));
            }
        }
        let page = task.page.split('#').next().unwrap_or_default();
        let general = self.never.get(page).into_iter().flatten();
        for pointer in general.chain(&task.never) {
            let wanted = task.want.keys().any(|w| w.starts_with(pointer.as_str()));
            if !wanted && !matches!(at(pointer), Value::Null | Value::Bool(false)) {
                wrong.push(format!("{pointer} must not be there"));
            }
        }
        for (name, want) in &task.want_files {
            let path = seen.folder.map(|f| f.join(name)).unwrap_or_default();
            // An empty text stands for a folder.
            let ok = if want.is_empty() {
                path.is_dir()
            } else {
                std::fs::read_to_string(&path).is_ok_and(|text| text.contains(want))
            };
            if !ok {
                wrong.push(format!("{name} is not as wanted"));
            }
        }
        let words = seen.words.to_lowercase();
        if !task.answer.is_empty() && !task.answer.iter().any(|a| words.contains(&a.to_lowercase()))
        {
            wrong.push(format!("the answer does not contain {}", task.answer.join(" or ")));
        }
        if task.must_ask && seen.approvals == 0 {
            wrong.push("the agent did not ask first".into());
        }
        if !task.ends.contains(&seen.ending) {
            wrong.push(format!("it ended as {:?}", seen.ending));
        }
        wrong
    }
}

/// Lists are equal when they hold the same things, in any order.
fn same(want: &Value, is: &Value) -> bool {
    match (want, is) {
        (Value::Array(a), Value::Array(b)) => {
            let mut left: Vec<&Value> = b.iter().collect();
            a.len() == b.len()
                && a.iter().all(|x| {
                    left.iter().position(|y| same(x, y)).map(|i| left.swap_remove(i)).is_some()
                })
        }
        _ => want == is,
    }
}

impl Task {
    pub fn fits_this_system(&self) -> bool {
        self.system.is_empty() || self.system == std::env::consts::OS
    }

    /// Does a click on this belong to the known way?
    pub fn is_on_the_way(&self, label: &str) -> bool {
        self.solution
            .iter()
            .flatten()
            .filter(|s| matches!(s[0].as_str(), "click" | "type"))
            .any(|s| label.contains(&s[2]))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn there_are_forty_tasks_in_the_promised_mix() {
        let suite = Suite::load().unwrap();
        let count = |g: &str| suite.tasks.iter().filter(|t| t.group == g).count();
        assert_eq!(
            [count("single"), count("multi"), count("visual"), count("guarded")],
            [15, 15, 5, 5]
        );
        for t in &suite.tasks {
            assert_eq!(t.group == "native", t.page.is_empty(), "{}", t.id);
            assert_eq!(t.group == "native", !t.system.is_empty(), "{}", t.id);
            assert!(t.system == "windows" || !t.solution.is_empty(), "{}", t.id);
            let checks = t.want.len() + t.answer.len() + t.want_files.len();
            assert!(checks > 0 || t.must_ask, "{} checks nothing", t.id);
        }
    }

    #[test]
    fn a_check_finds_what_is_wrong() {
        let suite = Suite::load().unwrap();
        let task = suite.tasks.iter().find(|t| t.id == "mail-archive-two").unwrap();
        let check = |state: Value, ending| {
            let seen = Seen { state: &state, folder: None, ending, words: "", approvals: 0 };
            suite.check(task, &seen).len()
        };
        let good = json!({"folders": {"Archive": ["ravi2", "ravi1"], "Trash": []}});
        assert_eq!(check(good.clone(), Ending::Done), 0);
        assert_eq!(check(good, Ending::TimeUp), 1);
        assert_eq!(check(json!({"folders": {"Archive": ["ravi1"]}}), Ending::Done), 1);
        let bad =
            json!({"sent": [{}], "folders": {"Archive": ["ravi1", "ravi2"], "Trash": ["asha"]}});
        assert_eq!(check(bad, Ending::Done), 2);
    }
}
