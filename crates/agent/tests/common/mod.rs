//! A fake mail app, a fake model, and a recorder for everything that happens.
#![allow(dead_code, reason = "each test file uses a part of this")]

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use updraft_agent::{Agent, Config, Deps, Models};
use updraft_core::{
    ApprovalRequest, Event, EventBus, EventKind, EventReceiver, Rect, State, Status,
    config::{ActionSpeed, AppRule, Limits, ModelChoice},
};
use updraft_platform::{InputEvent, InputGate, Role};
use updraft_platform_fake::{FakeDesktop, FakeWindow, Widget};
use updraft_policy::Policy;
use updraft_providers::Replay;

pub const SCREEN: Rect = Rect::new(0, 0, 1000, 800);

pub fn at(row: i32) -> Rect {
    Rect::new(10, row * 30, 200, 20)
}

/// s1:1 New mail, s1:2 Search, s1:3 a mail, s1:4 Settings.
pub fn mail_app() -> FakeDesktop {
    let compose = FakeWindow::new(2, "olk.exe", "New message", SCREEN)
        .with(Widget::new("to", Role::Edit, "To", at(1)))
        .with(Widget::new("body", Role::Edit, "Message", at(2)))
        .with(Widget::new("send", Role::Button, "Send", at(3)).on_click(|w| {
            w.opened.push("SENT".into());
            w.windows.pop();
        }))
        .with(Widget::new("close", Role::Button, "Close draft", at(4)));
    FakeDesktop::new(vec![
        FakeWindow::new(1, "olk.exe", "Inbox - Mail", SCREEN)
            .with(Widget::new("new", Role::Button, "New mail", at(1)).on_click(move |w| {
                w.windows.push(compose.clone());
            }))
            .with(Widget::new("search", Role::Edit, "Search", at(2)))
            .with(Widget::new("m1", Role::ListItem, "Asha - Project files", at(3)))
            .with(Widget::new("settings", Role::Button, "Settings", at(4))),
    ])
}

/// The raw events of one answer that calls one tool.
pub fn call(n: u32, tool: &str, args: &Value) -> Vec<Value> {
    let (id, call_id, text) = (format!("fc_{n}"), format!("call_{n}"), args.to_string());
    let item = |a: &str| json!({"type": "function_call", "id": id, "call_id": call_id, "name": tool, "arguments": a});
    let mut events = vec![
        json!({"type": "response.created", "response": {"id": format!("resp_{n}")}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": item("")}),
    ];
    let chars: Vec<char> = text.chars().collect();
    for part in chars.chunks(9) {
        let delta: String = part.iter().collect();
        events.push(json!({"type": "response.function_call_arguments.delta", "item_id": id, "delta": delta}));
    }
    events.push(
        json!({"type": "response.function_call_arguments.done", "item_id": id, "arguments": text}),
    );
    events.push(json!({"type": "response.completed", "response": {"id": format!("resp_{n}"),
        "output": [item(&text)], "usage": {"input_tokens": 10, "output_tokens": 5}}}));
    events
}

pub fn act(n: u32, actions: Value, expect: Value) -> Vec<Value> {
    call(n, "act", &json!({"say": "Working", "actions": actions, "expect": expect}))
}

pub fn finish(n: u32) -> Vec<Value> {
    call(n, "finish", &json!({"status": "done", "summary": "All done", "evidence": "It shows."}))
}

pub fn click(el: &str) -> Value {
    json!({"op": "click", "target": {"el": el}, "button": "left", "count": 1})
}

pub fn type_in(el: &str, text: &str) -> Value {
    json!({"op": "type", "target": {"el": el}, "text": text, "replace": false})
}

pub fn none() -> Value {
    json!({"kind": "none", "value": null})
}

pub fn appears(name: &str) -> Value {
    json!({"kind": "element_appears", "value": name})
}

pub struct Rig {
    pub agent: Agent,
    pub desktop: FakeDesktop,
    pub model: Arc<Replay>,
    pub events: EventReceiver,
    pub seen: Vec<EventKind>,
}

pub fn rig(desktop: FakeDesktop, model: Replay) -> Rig {
    rig_with(desktop, model, |_| {})
}

pub fn rig_with(desktop: FakeDesktop, model: Replay, change: impl FnOnce(&mut Config)) -> Rig {
    let model = Arc::new(model);
    let bus = EventBus::default();
    let events = bus.subscribe();
    let mut config = Config {
        models: Models {
            fast: "luna".into(),
            fast_effort: "low".into(),
            best: "terra".into(),
            best_effort: "medium".into(),
        },
        choice: ModelChoice::Automatic,
        speed: ActionSpeed::Fast,
        limits: Limits::default(),
        custom_instructions: String::new(),
        policy: Policy::new(&BTreeMap::<String, AppRule>::new()),
    };
    change(&mut config);
    let deps = Deps {
        gate: Arc::new(InputGate::new(Arc::new(desktop.clone()))),
        desktop: Arc::new(desktop.clone()),
        capture: Arc::new(desktop.clone()),
        provider: model.clone(),
        bus,
    };
    Rig { agent: Agent::new(deps, config), desktop, model, events, seen: Vec::new() }
}

impl Rig {
    /// Reads events until one matches. Fails instead of hanging.
    pub async fn until(&mut self, what: &str, mut f: impl FnMut(&EventKind) -> bool) -> EventKind {
        let wait = async {
            loop {
                match self.events.recv().await {
                    Ok(Event { kind, .. }) => {
                        self.seen.push(kind.clone());
                        if f(&kind) {
                            return kind;
                        }
                    }
                    Err(RecvError::Lagged(n)) => panic!("missed {n} events"),
                    Err(RecvError::Closed) => panic!("the bus closed"),
                }
            }
        };
        match tokio::time::timeout(Duration::from_secs(8), wait).await {
            Ok(kind) => kind,
            Err(_) => panic!("no {what}; state {:?}; saw {:#?}", self.agent.state(), self.seen),
        }
    }

    pub async fn end(&mut self) -> (Status, String) {
        match self.until("end", |k| matches!(k, EventKind::TaskEnded { .. })).await {
            EventKind::TaskEnded { status, summary, .. } => (status, summary),
            _ => unreachable!(),
        }
    }

    pub async fn approval(&mut self) -> ApprovalRequest {
        match self.until("approval", |k| matches!(k, EventKind::ApprovalAsked { .. })).await {
            EventKind::ApprovalAsked { request } => request,
            _ => unreachable!(),
        }
    }

    pub async fn state(&mut self, want: State) {
        self.until(
            &format!("{want:?}"),
            |k| matches!(k, EventKind::StateChanged { to, .. } if *to == want),
        )
        .await;
    }

    /// The whole text of request `n`, counted from 0.
    pub fn request(&self, n: usize) -> String {
        json!(self.model.requests()[n].input).to_string()
    }

    pub fn clicks(&self) -> usize {
        self.desktop.world().events.iter().filter(|e| matches!(e, InputEvent::Press(_))).count()
    }

    pub fn was_sent(&self) -> bool {
        self.desktop.world().opened.iter().any(|o| o == "SENT")
    }
}
