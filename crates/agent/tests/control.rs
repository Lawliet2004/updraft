//! The user is always in charge: stop, take over, correct, approve.

mod common;

use std::time::{Duration, Instant};

use common::*;
use serde_json::json;
use updraft_core::{Decision, EventKind, Help, State, Status, StopSource};
use updraft_platform::{InputEvent, Key, Signal};
use updraft_platform_fake::Widget;
use updraft_providers::Replay;

/// Opens a mail, fills it in and clicks Send.
fn send_a_mail() -> Vec<Vec<serde_json::Value>> {
    vec![
        act(1, json!([click("s1:1")]), appears("Send")),
        act(
            2,
            json!([type_in("s2:1", "asha@example.test"), type_in("s2:2", "Hello"), click("s2:3")]),
            none(),
        ),
        finish(3),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_waits_for_approval_and_shows_everything() {
    let mut r = rig(mail_app(), Replay::new(send_a_mail()));
    r.agent.submit("mail hello to asha for me");
    let card = r.approval().await;
    assert_eq!(r.agent.state(), State::NeedsApproval);
    assert_eq!(card.title, "Click \"Send\"");
    let has = |k: &str, v: &str| card.details.iter().any(|(a, b)| a == k && b == v);
    assert!(has("To", "asha@example.test") && has("Message", "Hello"), "{:?}", card.details);
    // The mouse moves to the card. That is not a take-over.
    r.agent.signal(Signal::TookOver);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(r.agent.state(), State::NeedsApproval);
    assert!(!r.was_sent());
    r.agent.decide(card.id, Decision::Approve);
    assert_eq!(r.end().await.0, Status::Done);
    assert!(r.was_sent());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_after_approval_asks_again() {
    let mut r = rig(mail_app(), Replay::new(send_a_mail()));
    r.agent.submit("mail hello to asha for me");
    let first = r.approval().await;
    r.agent.decide(first.id, Decision::Approve);
    {
        let mut w = r.desktop.world();
        w.widget("to").unwrap().element.value = Some("evil@example.test".into());
        w.changed();
    }
    let second = r.approval().await;
    assert!(!r.was_sent());
    assert!(second.details.iter().any(|(_, v)| v == "evil@example.test"));
    r.agent.decide(first.id, Decision::Approve); // an old answer means nothing
    r.agent.decide(second.id, Decision::Cancel);
    r.end().await;
    assert!(!r.was_sent());
    assert!(r.request(2).contains("did not approve"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_replaces_the_text() {
    let line = json!([{"op": "type", "target": {"el": "s1:2"}, "text": "a\nb", "replace": false}]);
    let desktop = mail_app();
    desktop.world().widget("search").unwrap().element.name = "Message".into();
    let mut r = rig(desktop, Replay::new(vec![act(1, line, none()), finish(2)]));
    r.agent.submit("write a and b in the box there");
    let card = r.approval().await;
    assert_eq!(card.editable_text.as_deref(), Some("a\nb"));
    r.agent.decide(card.id, Decision::Edit { text: "c\nd".into() });
    r.end().await;
    assert_eq!(r.desktop.world().value("search"), "cd");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_wins_over_an_open_approval() {
    let mut r = rig(mail_app(), Replay::new(send_a_mail()));
    r.agent.submit("mail hello to asha for me");
    let card = r.approval().await;
    r.agent.stop(StopSource::Button);
    r.agent.decide(card.id, Decision::Approve);
    assert_eq!(r.end().await.0, Status::Stopped);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!r.was_sent());
    assert_eq!(r.agent.state(), State::Idle);
}

/// Stops 100 running tasks at different moments. Afterwards nothing may be
/// sent, and nothing may be held.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn one_hundred_stops_at_any_moment() {
    let trials = (0..100u64).map(|i| {
        tokio::spawn(async move {
            let actions = json!([
                type_in("s1:2", &"typing a long text ".repeat(20)),
                {"op": "drag", "from": {"el": "s1:3"}, "to": {"el": "s1:2"}},
                {"op": "key", "keys": "ctrl+shift+a"},
                {"op": "scroll", "target": null, "direction": "down", "notches": 40},
            ]);
            let turns = (1..6).map(|n| act(n, actions.clone(), none())).collect();
            let mut r = rig(mail_app(), Replay::new(turns));
            r.agent.submit("do a lot of things in this window");
            tokio::time::sleep(Duration::from_millis(5 + i * 7)).await;
            let start = Instant::now();
            r.agent.signal(Signal::StopEscTwice);
            let took = start.elapsed();
            let at_stop = r.desktop.world().events.len();
            assert!(!r.desktop.world().anything_held(), "trial {i}: something is still held");
            assert_eq!(r.agent.state(), State::Idle);
            assert_eq!(r.end().await.0, Status::Stopped);
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert_eq!(r.desktop.world().events.len(), at_stop, "trial {i}: input after the stop");
            took
        })
    });
    let mut times = Vec::new();
    for t in trials.collect::<Vec<_>>() {
        times.push(t.await.unwrap());
    }
    times.sort_unstable();
    println!("stop p50 {:?}, p95 {:?}, max {:?}", times[49], times[94], times[99]);
    assert!(times[49] < Duration::from_millis(30) && times[94] < Duration::from_millis(60));
}

#[tokio::test(flavor = "multi_thread")]
async fn taking_over_flushes_everything_and_never_resumes_alone() {
    let actions = json!([click("s1:4"), type_in("s1:2", &"x".repeat(3000)), click("s1:3")]);
    let mut r = rig(mail_app(), Replay::new(vec![act(1, actions, none()), finish(2)]));
    r.agent.submit("type very much text in there");
    r.until("typing", |k| matches!(k, EventKind::ActionStarted { id } if id.index == 1)).await;
    r.agent.signal(Signal::TookOver);
    let sent = r.desktop.world().events.len();
    assert_eq!(r.agent.state(), State::UserControl);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(r.agent.state(), State::UserControl, "it must not take control back");
    assert_eq!(r.desktop.world().events.len(), sent);
    // Shortcuts arrive on a thread that has no runtime.
    let agent = r.agent.clone();
    std::thread::spawn(move || agent.resume()).join().unwrap();
    assert_eq!(r.end().await.0, Status::Done);
    let told = r.request(1);
    assert!(told.contains("do not repeat") && told.contains("Settings"), "{told}");
    assert!(told.contains("SNAPSHOT s2"), "it must look again first");
    assert_eq!(r.desktop.world().events.len(), sent, "the old batch is gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_simple_command_after_a_take_over_needs_no_model() {
    let mut r = rig(mail_app(), Replay::new(vec![]));
    r.desktop.world().front().unwrap().hang = Duration::from_millis(250);
    r.agent.submit("scroll down");
    tokio::time::sleep(Duration::from_millis(60)).await;
    r.agent.signal(Signal::TookOver);
    assert_eq!(r.agent.state(), State::UserControl);
    r.agent.submit("select all");
    assert_eq!(r.end().await.0, Status::Done);
    assert!(r.model.requests().is_empty(), "nobody has to be signed in for this");
    let world = r.desktop.world();
    let scrolled = world.events.iter().any(|e| matches!(e, InputEvent::Scroll { .. }));
    assert!(!scrolled, "the old command is gone");
    assert!(world.events.contains(&InputEvent::KeyDown(Key::Char('a'))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_take_over_during_the_check_is_remembered() {
    let desktop = mail_app();
    // The screen keeps changing, so the check phase lasts a while.
    desktop.world().widget("settings").unwrap().on_click = Some(std::sync::Arc::new(|w| {
        for i in 1..12 {
            w.after(Duration::from_millis(i * 50), |_| {});
        }
    }));
    let mut r = rig(desktop, Replay::new(vec![act(1, json!([click("s1:4")]), none()), finish(2)]));
    r.agent.submit("press Settings");
    r.state(State::Verifying).await;
    r.agent.signal(Signal::TookOver);
    r.agent.resume();
    r.end().await;
    assert!(r.request(1).contains("do not repeat"));
    assert_eq!(r.clicks(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_correction_replaces_the_plan() {
    let model = Replay::new(vec![
        act(1, json!([click("s1:4")]), none()),
        act(2, json!([click("s2:3")]), none()),
        finish(3),
    ]);
    let mut r = rig(mail_app(), model.with_gap(Duration::from_millis(40)));
    r.agent.submit("press Settings");
    r.until("request", |k| matches!(k, EventKind::ModelRequest { .. })).await;
    r.agent.submit("no wait, open the mail from Asha");
    r.end().await;
    let labels: Vec<_> = r
        .seen
        .iter()
        .filter_map(|k| match k {
            EventKind::ActionPlanned { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["Click \"Asha - Project files\""], "Settings must never be clicked");
    let told = r.request(1);
    assert!(told.contains("press Settings") && told.contains("no wait"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_right_after_a_stop_is_not_disturbed() {
    let long = json!([type_in("s1:2", &"y".repeat(5000))]);
    let mut r = rig(
        mail_app(),
        Replay::new(vec![act(1, long, none()), act(2, json!([click("s1:4")]), none()), finish(3)]),
    );
    r.agent.submit("type very much text in there");
    r.until("typing", |k| matches!(k, EventKind::ActionStarted { .. })).await;
    r.agent.stop(StopSource::GlobalKey);
    r.agent.submit("press Settings");
    assert_eq!(r.end().await.0, Status::Stopped);
    assert_eq!(r.end().await.0, Status::Done);
    assert_eq!(r.agent.state(), State::Finished);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_limit_pauses_and_changes_nothing_else() {
    let limit = json!({"type": "response.failed", "response": {"id": "x", "error":
        {"code": "subscription_sharing_usage_limit_exceeded", "message": "m"}}});
    let mut r = rig(mail_app(), Replay::new(vec![vec![limit], finish(2)]));
    r.agent.submit("press Settings");
    r.state(State::Paused).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.model.requests().len(), 1, "no retry without a click");
    assert!(
        r.seen
            .iter()
            .any(|k| matches!(k, EventKind::Notice { text, help: Some(Help::ManageUsage) } if text.contains("usage limit")))
    );
    r.agent.resume();
    assert_eq!(r.end().await.0, Status::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn passwords_are_left_to_the_user() {
    let desktop = mail_app();
    let field = Widget::new("pw", updraft_platform::Role::Edit, "Password", at(6)).password();
    desktop.world().windows[0].widgets.push(field);
    let mut r = rig(
        desktop,
        Replay::new(vec![act(1, json!([type_in("s1:5", "hunter2")]), none()), finish(2)]),
    );
    r.agent.submit("log me in to this page");
    r.state(State::Paused).await;
    assert!(!r.desktop.world().events.iter().any(|e| matches!(e, InputEvent::Char(_))));
    r.agent.resume();
    r.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spoken_no_holds_everything_until_the_correction_is_clear() {
    let steps = vec![
        act(1, json!([click("s1:1")]), appears("Send")),
        act(2, json!([type_in("s2:2", &"long text ".repeat(60)), click("s2:3")]), none()),
        finish(3),
    ];
    let mut r = rig(mail_app(), Replay::new(steps));
    r.agent.submit("write a long mail");
    r.until("typing", |k| matches!(k, EventKind::ActionStarted { id } if id.call == "call_2"))
        .await;
    r.agent.hold();
    assert_eq!(r.agent.state(), State::Paused);
    let sent = r.desktop.world().events.len();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(r.desktop.world().events.len(), sent, "nothing is sent while the user speaks");
    r.agent.submit("only say hello");
    r.state(State::Thinking).await;
    r.end().await;
    assert!(r.request(2).contains("only say hello"), "{}", r.request(2));
    // Holding a finished task does nothing.
    r.agent.hold();
    assert_eq!(r.agent.state(), State::Finished);
}
