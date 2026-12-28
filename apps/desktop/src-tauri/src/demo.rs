//! A scripted task on a desktop that exists only in memory. Shows how the app
//! looks at work, without an account and without touching the computer.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use updraft_core::Rect;
use updraft_platform::Role;
use updraft_platform_fake::{FakeDesktop, FakeWindow, Widget};
use updraft_providers::Replay;

pub fn desktop() -> FakeDesktop {
    let screen = Rect::new(300, 200, 900, 600);
    let at = |row: i32| Rect::new(340, 240 + row * 50, 260, 36);
    let compose = FakeWindow::new(2, "olk.exe", "New message", screen)
        .with(Widget::new("to", Role::Edit, "To", at(1)))
        .with(Widget::new("subject", Role::Edit, "Subject", at(2)))
        .with(Widget::new("body", Role::Edit, "Message", at(3)))
        .with(Widget::new("send", Role::Button, "Send", at(4)).on_click(|w| {
            w.windows.pop();
        }));
    FakeDesktop::new(vec![
        FakeWindow::new(1, "olk.exe", "Inbox - Mail", screen)
            .with(Widget::new("new", Role::Button, "New mail", at(1)).on_click(move |w| {
                w.windows.push(compose.clone());
            }))
            .with(Widget::new("search", Role::Edit, "Search", at(2)))
            .with(Widget::new("m1", Role::ListItem, "Asha - Lunch on Friday?", at(3)))
            .with(Widget::new("m2", Role::ListItem, "Build report - all green", at(4))),
    ])
}

pub fn model() -> Arc<Replay> {
    let click =
        |el: &str| json!({"op": "click", "target": {"el": el}, "button": "left", "count": 1});
    let write = |el: &str, text: &str| json!({"op": "type", "target": {"el": el}, "text": text, "replace": false});
    let act = |n, say: &str, actions: Value, expect: Value| {
        turn(n, "act", &json!({"say": say, "actions": actions, "expect": expect}))
    };
    let turns = vec![
        act(
            1,
            "Opening a new mail",
            json!([click("s1:1")]),
            json!({"kind": "element_appears", "value": "Send"}),
        ),
        act(
            2,
            "Writing to Asha",
            json!([
                write("s2:1", "asha@example.com"),
                write("s2:2", "Lunch on Friday"),
                write("s2:3", "Friday at one works for me. See you there!")
            ]),
            json!({"kind": "value_equals", "value": "Lunch on Friday"}),
        ),
        act(3, "Sending it", json!([click("s3:4")]), json!({"kind": "none", "value": null})),
        turn(
            4,
            "finish",
            &json!({"status": "done", "summary": "The mail to Asha is sent.",
            "evidence": "The message window closed and the inbox is back."}),
        ),
    ];
    Arc::new(Replay::new(turns).with_gap(Duration::from_millis(25)))
}

fn turn(n: u32, tool: &str, args: &Value) -> Vec<Value> {
    let (id, call, text) = (format!("fc_{n}"), format!("call_{n}"), args.to_string());
    let item = |a: &str| json!({"type": "function_call", "id": id, "call_id": call, "name": tool, "arguments": a});
    let mut events = vec![
        json!({"type": "response.created", "response": {"id": format!("demo_{n}")}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": item("")}),
    ];
    for part in text.chars().collect::<Vec<_>>().chunks(6) {
        let delta: String = part.iter().collect();
        events.push(json!({"type": "response.function_call_arguments.delta", "item_id": id, "delta": delta}));
    }
    events.push(
        json!({"type": "response.function_call_arguments.done", "item_id": id, "arguments": text}),
    );
    events.push(json!({"type": "response.completed", "response": {"id": format!("demo_{n}"),
        "output": [item(&text)], "usage": {"input_tokens": 900, "output_tokens": 60}}}));
    events
}
