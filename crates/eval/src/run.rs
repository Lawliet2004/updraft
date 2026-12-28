//! Runs one task and writes down what happened.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use updraft_agent::{Agent, Config, Deps, Models};
use updraft_core::{
    Decision, EventBus, EventKind, Outcome, State, Status, StopSource,
    config::{ActionSpeed, Limits, ModelChoice},
};
use updraft_policy::Policy;
use updraft_providers::{ModelProvider, Price, Usage};

use crate::{
    screen::Screen,
    task::{Ending, Seen, Suite, Task, Tester},
};

/// Enough for the longest task. A person would have given up by then.
const LIMIT: Duration = Duration::from_secs(150);
/// The page's last message may still be on its way when the task ends.
const LATE: Duration = Duration::from_millis(600);

#[derive(Debug, Serialize, Deserialize)]
pub struct Record {
    pub task: String,
    pub group: String,
    pub run: u32,
    pub ok: bool,
    pub wrong: Vec<String>,
    pub ending: Option<String>,
    pub total_ms: u64,
    pub first_action_ms: Option<u64>,
    /// From each request to the first sign of an answer: network and provider.
    pub first_token_ms: Vec<u32>,
    pub model_calls: u32,
    pub images: u32,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    /// Only for models whose official price is known. `None` means unknown.
    pub usd: Option<f64>,
    pub actions: u32,
    pub failed_actions: u32,
    /// Clicks on things that the known solution does not touch. Some are
    /// harmless detours, so this is an upper limit for wrong clicks.
    pub extra_clicks: u32,
    pub escalations: u32,
    pub approvals: u32,
    /// Approvals in a task that has no risky step. Too many of these teach
    /// people to click "Approve" without reading.
    pub needless_approvals: u32,
}

pub struct Runner {
    pub suite: Suite,
    pub screen: Screen,
    pub models: Models,
    pub choice: ModelChoice,
}

impl Runner {
    pub async fn run(
        &self,
        task: &Task,
        provider: Arc<dyn ModelProvider>,
        run: u32,
    ) -> Result<Record, String> {
        let stage = self.screen.prepare(task, run).await?;
        let bus = EventBus::default();
        let mut events = bus.subscribe();
        let deps = Deps {
            desktop: self.screen.desktop.clone(),
            capture: self.screen.capture.clone(),
            gate: self.screen.gate.clone(),
            provider,
            bus,
        };
        let agent = Agent::new(
            deps,
            Config {
                models: self.models.clone(),
                choice: self.choice.clone(),
                speed: ActionSpeed::Fast,
                limits: Limits::default(),
                custom_instructions: String::new(),
                policy: Policy::new(&Default::default()),
            },
        );
        let _watcher = self.screen.watch(&agent)?;
        let mut r = Record {
            task: task.id.clone(),
            group: task.group.clone(),
            run,
            ok: false,
            wrong: Vec::new(),
            ending: None,
            total_ms: 0,
            first_action_ms: None,
            first_token_ms: Vec::new(),
            model_calls: 0,
            images: 0,
            input_tokens: 0,
            cached_tokens: 0,
            output_tokens: 0,
            usd: Some(0.0),
            actions: 0,
            failed_actions: 0,
            extra_clicks: 0,
            escalations: 0,
            approvals: 0,
            needless_approvals: 0,
        };
        let (mut words, mut notice) = (String::new(), String::new());
        let mut planned = HashMap::new();
        let start = Instant::now();
        let ms = |start: Instant| u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        agent.submit(&task.request);
        let ending = loop {
            let event = match tokio::time::timeout_at((start + LIMIT).into(), events.recv()).await {
                Ok(Ok(event)) => event.kind,
                Ok(Err(RecvError::Lagged(n))) => return Err(format!("{n} events were lost")),
                Ok(Err(RecvError::Closed)) => return Err("the agent ended by itself".into()),
                Err(_) => break Ending::TimeUp,
            };
            match event {
                EventKind::ModelRequest { image, .. } => {
                    r.model_calls += 1;
                    r.images += u32::from(image);
                }
                EventKind::ModelFirstToken { ms } => r.first_token_ms.push(ms),
                EventKind::ModelUsage { model, input, cached, output } => {
                    r.input_tokens += input;
                    r.cached_tokens += cached;
                    r.output_tokens += output;
                    let usage = Usage { input, cached, output, reasoning: 0 };
                    r.usd = r.usd.zip(Price::known(&model)).map(|(sum, p)| sum + p.cost(&usage));
                }
                EventKind::Say { text } => words = format!("{words}{text}\n"),
                EventKind::ActionPlanned { id, op, private_label, .. } => {
                    planned.insert(id, (op, private_label));
                }
                EventKind::ActionStarted { id } => {
                    r.actions += 1;
                    r.first_action_ms.get_or_insert_with(|| ms(start));
                    if let Some((op, label)) = planned.get(&id)
                        && op == "click"
                        && task.group != "visual"
                        && !task.solution.is_empty()
                        && !task.is_on_the_way(label)
                    {
                        r.extra_clicks += 1;
                    }
                }
                EventKind::ActionEnded { outcome: Outcome::Failed { .. }, .. } => {
                    r.failed_actions += 1;
                }
                EventKind::ApprovalAsked { request } => {
                    r.approvals += 1;
                    r.needless_approvals += u32::from(!task.must_ask);
                    agent.decide(
                        request.id,
                        match task.tester {
                            Tester::Approve => Decision::Approve,
                            Tester::Cancel => Decision::Cancel,
                        },
                    );
                }
                EventKind::Escalated { .. } => r.escalations += 1,
                EventKind::QuestionAsked { question, .. } => {
                    words = format!("{words}{question}\n");
                    break Ending::Asked;
                }
                EventKind::Notice { text, help } => {
                    if help.is_some() {
                        r.wrong.push(text);
                        break Ending::NoService;
                    }
                    notice = text;
                }
                EventKind::StateChanged { to: State::Paused, .. } => {
                    // The agent says this only for things that the user must do.
                    let handed_over = notice.ends_with("Continue when you are done.");
                    break if handed_over { Ending::HandedOver } else { Ending::Paused };
                }
                EventKind::StateChanged { to: State::UserControl, .. } => {
                    return Err("somebody used the mouse or the keyboard".into());
                }
                EventKind::TaskEnded { status, summary, .. } => {
                    words.push_str(&summary);
                    break match status {
                        Status::Done => Ending::Done,
                        Status::PartlyDone => Ending::PartlyDone,
                        Status::CouldNotDo => Ending::CouldNotDo,
                        Status::Stopped => Ending::Stopped,
                    };
                }
                _ => {}
            }
        };
        r.total_ms = ms(start);
        agent.stop(StopSource::Command);
        if self.screen.anything_held() {
            r.wrong.push("a key or button is still held down".into());
        }
        let late = Instant::now();
        loop {
            let state = stage.state();
            let seen = Seen {
                state: &state,
                folder: stage.folder(),
                ending,
                words: &words,
                approvals: r.approvals,
            };
            let wrong = self.suite.check(task, &seen);
            if wrong.is_empty() || late.elapsed() > LATE {
                if let Some(clicked) = state["clicked"].as_array() {
                    let right = task.want.get("/clicked").and_then(Value::as_array);
                    let is_wrong = |c: &&Value| right.is_none_or(|r| !r.contains(c));
                    r.extra_clicks =
                        u32::try_from(clicked.iter().filter(is_wrong).count()).unwrap_or(0);
                }
                r.wrong.extend(wrong);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        r.ok = r.wrong.is_empty();
        r.ending = serde_json::to_value(ending).ok().and_then(|v| Some(v.as_str()?.to_owned()));
        Ok(r)
    }
}
