//! Whole tasks on the fake desktop: seeing, acting, checking and recovering.

mod common;

use std::time::Duration;

use common::*;
use serde_json::json;
use updraft_core::{EventKind, Outcome, Rect, State, Status, config::AppRule};
use updraft_platform::{InputEvent, Role};
use updraft_platform_fake::{FakeDesktop, FakeWindow, Widget};
use updraft_policy::Policy;
use updraft_providers::Replay;

#[tokio::test(flavor = "multi_thread")]
async fn writes_a_mail_step_by_step() {
    let mut r = rig(
        mail_app(),
        Replay::new(vec![
            act(1, json!([click("s1:1")]), appears("Send")),
            act(
                2,
                json!([type_in("s2:1", "asha@example.test"), type_in("s2:2", "Hi 🙂")]),
                json!({"kind": "value_equals", "value": "Hi 🙂"}),
            ),
            finish(3),
        ]),
    );
    r.agent.submit("write a mail to Asha that says hi");
    assert_eq!(r.end().await, (Status::Done, "All done".into()));
    assert_eq!(r.agent.state(), State::Finished);
    assert_eq!(r.desktop.world().value("to"), "asha@example.test");
    assert_eq!(r.desktop.world().value("body"), "Hi 🙂");
    let checks: Vec<_> = r
        .seen
        .iter()
        .filter_map(|k| match k {
            EventKind::Checked { passed, .. } => Some(*passed),
            _ => None,
        })
        .collect();
    assert_eq!(checks, [Some(true), Some(true)]);
    let labels: Vec<_> = r
        .seen
        .iter()
        .filter_map(|k| match k {
            EventKind::ActionPlanned { label, private_label, .. } => {
                Some((label.as_str(), private_label.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(labels[0].0, "Click \"New mail\"");
    assert_eq!(labels[2], ("Type \"Hi 🙂\" in \"Message\"", "Type 4 characters in \"Message\""));
    assert!(r.request(1).contains("EXPECT held") && r.request(1).contains("SNAPSHOT s2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pastes_letters_that_cannot_be_typed_and_gives_the_clipboard_back() {
    let text = "Hello\nनमस्ते, López\nBye";
    let actions = json!([type_in("s1:2", "plain"), type_in("s1:2", text)]);
    let mut r = rig(mail_app(), Replay::new(vec![act(1, actions, none()), finish(2)]));
    {
        let mut world = r.desktop.world();
        (world.needs_paste, world.clipboard) = (true, "copied by the user".into());
    }
    r.agent.submit("write hello in the search box in three languages");
    assert_eq!(r.end().await.0, Status::Done);
    let mut world = r.desktop.world();
    assert_eq!(world.value("search"), "plainHelloनमस्ते, LópezBye", "Enter adds nothing here");
    assert_eq!(world.clipboard, "copied by the user");
    let typed = |e: &&InputEvent| matches!(e, InputEvent::Char(_));
    assert_eq!(world.events.iter().filter(typed).count(), "plainHelloBye".len());
    assert!(!world.anything_held());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_after_scrolling_waits_for_the_new_place() {
    let scroll = json!({"op": "scroll", "target": null, "direction": "down", "notches": 2});
    let actions = json!([scroll, click("s1:4")]);
    let mut r = rig(mail_app(), Replay::new(vec![act(1, actions, none()), finish(2)]));
    {
        let mut world = r.desktop.world();
        world.position_lag = Duration::from_millis(400);
        // Like Chrome: the list is somewhere else already, but nobody tells.
        world.after(Duration::from_millis(330), |w| {
            w.widget("settings").unwrap().element.bounds = at(9);
        });
    }
    r.agent.submit("go down and open the settings for me");
    assert_eq!(r.end().await.0, Status::Done);
    let world = r.desktop.world();
    let pressed = world.events.iter().position(|e| matches!(e, InputEvent::Press(_))).unwrap();
    let place = at(9).center();
    assert_eq!(world.events[pressed - 1], InputEvent::Move(place));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bar_makes_room_for_a_click() {
    for moves in [true, false] {
        let turns = vec![act(1, json!([click("s1:1")]), none()), finish(2)];
        let mut r = rig(mail_app(), Replay::new(turns));
        let everywhere = Rect::new(-5000, -5000, 10_000, 10_000);
        let mut bar = FakeWindow::new(99, "updraft.exe", "", everywhere).info;
        bar.ours = true;
        r.desktop.world().bar = Some(bar);
        r.agent.submit("write a new mail to somebody I know");
        let covered = |k: &EventKind| matches!(k, EventKind::BarInTheWay { .. });
        r.until("a request to make room", covered).await;
        assert_eq!(r.clicks(), 0);
        if moves {
            r.desktop.world().bar = None;
        }
        r.end().await;
        assert_eq!(r.clicks(), usize::from(moves));
        let told = r.request(1).contains("may not use its own windows");
        assert_eq!(told, !moves);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_action_runs_while_the_answer_still_streams() {
    let actions = json!([click("s1:2"), type_in("s1:2", &"long ".repeat(60))]);
    let model = Replay::new(vec![act(1, actions, none()), finish(2)]);
    let mut r = rig(mail_app(), model.with_gap(Duration::from_millis(12)));
    r.agent.submit("find something in the search box for me");
    r.until("first action", |k| matches!(k, EventKind::ActionEnded { .. })).await;
    let usage = |k: &EventKind| matches!(k, EventKind::ModelUsage { .. });
    assert!(!r.seen.iter().any(usage), "the answer was already complete");
    r.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_stops_when_a_target_disappears() {
    let actions = json!([click("s1:1"), click("s1:4"), click("s1:3")]);
    let mut r = rig(mail_app(), Replay::new(vec![act(1, actions, none()), finish(2)]));
    r.agent.submit("open a new mail please and then look around");
    r.end().await;
    assert_eq!(r.clicks(), 1, "only the first click still made sense");
    let told = r.request(1);
    assert!(told.contains("The batch stopped here") && told.contains("3. not run"), "{told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_target_is_clicked_where_it_is_now() {
    let desktop = mail_app();
    let mut r = rig(desktop.clone(), {
        Replay::new(vec![act(1, json!([click("s1:1")]), appears("Send")), finish(2)])
            .with_gap(Duration::from_millis(15))
    });
    r.agent.submit("start a mail for me");
    r.until("request", |k| matches!(k, EventKind::ModelRequest { .. })).await;
    {
        let mut w = desktop.world();
        w.widget("new").unwrap().element.bounds = Rect::new(500, 500, 40, 40);
        w.changed();
    }
    r.end().await;
    assert_eq!(desktop.world().windows.len(), 2, "the button was hit");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_stream_never_repeats_an_action() {
    let mut cut = act(1, json!([click("s1:4"), click("s1:3")]), none());
    // Ends after the first action, before the answer is complete.
    let upto = cut
        .iter()
        .position(|e| e["delta"].as_str().is_some_and(|d| d.contains("},{")))
        .unwrap_or(cut.len() - 3);
    cut.truncate(upto + 1);
    let mut r = rig(mail_app(), Replay::new(vec![cut, finish(2)]));
    r.agent.submit("press the settings thing and the mail");
    assert_eq!(r.end().await.0, Status::Done);
    assert_eq!(r.clicks(), 1);
    let told = r.request(1);
    assert!(told.contains("do not repeat") && told.contains("Settings"));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_ran_leaves_the_task_stuck() {
    // An app that does not exist, twice, then an honest end.
    let open = json!([{"op": "open_app", "name": "Nonexistent"}]);
    let mut r = rig(
        mail_app(),
        Replay::new(vec![act(1, open.clone(), none()), act(2, open, none()), finish(3)]),
    );
    r.agent.submit("open nonexistent");
    assert_eq!(r.end().await.0, Status::Done);
    assert!(r.request(1).contains("could not find"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_failed_checks_bring_in_the_stronger_model() {
    let miss = |n| act(n, json!([{"op": "key", "keys": "f5"}]), appears("Unicorn"));
    let mut r = rig(mail_app(), Replay::new(vec![miss(1), miss(2), finish(3)]));
    r.agent.submit("press Settings");
    r.end().await;
    let models: Vec<_> = r.model.requests().into_iter().map(|q| q.model).collect();
    assert_eq!(models, ["luna", "luna", "terra"]);
    assert!(r.seen.iter().any(|k| matches!(k, EventKind::Escalated { .. })));
    assert!(r.request(1).contains("EXPECT FAILED") && r.request(1).contains("input_image"));
}

#[tokio::test(flavor = "multi_thread")]
async fn local_commands_never_reach_a_model() {
    let mut r = rig(mail_app(), Replay::default());
    for command in ["scroll down", "press page down", "copy that", "zoom in"] {
        r.agent.submit(command);
        assert_eq!(r.end().await.0, Status::Done, "{command}");
    }
    assert!(r.model.requests().is_empty());
    assert!(!r.desktop.world().anything_held());
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_loading_is_waited_for_and_shown() {
    let desktop = FakeDesktop::new(vec![FakeWindow::new(1, "app.exe", "Shop", SCREEN).with(
        Widget::new("load", Role::Tab, "Load", at(1)).on_click(|w| {
            let f = w.front().unwrap();
            f.widgets.push(Widget::new("bar", Role::Progress, "Loading", at(5)));
            w.after(Duration::from_millis(600), |w| {
                let f = w.front().unwrap();
                f.widgets.retain(|x| x.element.key != "bar");
                f.widgets.push(Widget::new("r", Role::Link, "Results", at(6)));
            });
        }),
    )]);
    let mut r = rig(
        desktop,
        Replay::new(vec![act(1, json!([click("s1:1")]), appears("Results")), finish(2)]),
    );
    r.agent.submit("press Load");
    r.state(State::WaitingForApp).await;
    r.end().await;
    assert!(r.seen.iter().any(|k| matches!(k, EventKind::Checked { passed: Some(true), .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_gets_its_answer() {
    let ask =
        call(1, "ask_user", &json!({"question": "Which Asha?", "options": ["Asha R", "Asha K"]}));
    let mut r = rig(mail_app(), Replay::new(vec![ask, finish(2)]));
    r.agent.submit("mail asha about the thing");
    r.state(State::Paused).await;
    r.agent.submit("Asha K");
    assert_eq!(r.end().await.0, Status::Done);
    assert!(r.request(1).contains("USER answered: \\\"Asha K\\\""), "{}", r.request(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn private_apps_are_never_described_or_photographed() {
    let secret = FakeWindow::new(1, "keepassxc.exe", "Secrets - vault", SCREEN).with(Widget::new(
        "x",
        Role::Text,
        "bank pin is 4242",
        at(1),
    ));
    let poke = json!([{"op": "key", "keys": "ctrl+c"}]);
    let mut r =
        rig(FakeDesktop::new(vec![secret]), Replay::new(vec![act(1, poke, none()), finish(2)]));
    r.agent.submit("tell me what is on the screen");
    r.end().await;
    let all = r.request(0) + &r.request(1);
    for hidden in ["4242", "vault", "keepass", "input_image"] {
        assert!(!all.contains(hidden), "{hidden} was sent");
    }
    assert!(r.desktop.world().events.is_empty(), "no input either");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_call_limit_pauses_and_asks() {
    let step = |n| act(n, json!([{"op": "key", "keys": "f5"}]), none());
    let model = Replay::new(vec![step(1), step(2), finish(3)]);
    let mut r = rig_with(mail_app(), model, |c| c.limits.model_calls_per_task = 2);
    r.agent.submit("keep refreshing the whole thing for me");
    r.state(State::Paused).await;
    assert_eq!(r.model.requests().len(), 2);
    r.agent.resume();
    assert_eq!(r.end().await.0, Status::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_can_ask_every_time() {
    let model = Replay::new(vec![act(1, json!([click("s1:4")]), none()), finish(2)]);
    let mut r = rig_with(mail_app(), model, |c| {
        c.policy = Policy::new(&[("olk.exe".to_owned(), AppRule::AskEveryTime)].into());
    });
    r.agent.submit("press Settings");
    let card = r.approval().await;
    assert_eq!(r.clicks(), 0);
    r.agent.decide(card.id, updraft_core::Decision::Cancel);
    r.end().await;
    assert_eq!(r.clicks(), 0);
    let cancelled =
        |k: &EventKind| matches!(k, EventKind::ActionEnded { outcome: Outcome::Cancelled, .. });
    assert!(r.seen.iter().any(cancelled));
}
