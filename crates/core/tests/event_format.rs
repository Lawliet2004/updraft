//! The interface reads these events as JSON. The file with one example of each
//! is also read by the tests of the interface, so the two cannot drift apart.
//! After a wanted change, run this test with `UPDATE_FIXTURES=1`.

use updraft_core::*;

fn examples() -> Vec<EventKind> {
    let id = ActionId { response: "resp_1".into(), call: "call_1".into(), index: 0 };
    let approval = ApprovalId(uuid::Uuid::from_u128(7));
    let all = vec![
        EventKind::StateChanged { from: State::Idle, to: State::Thinking },
        EventKind::TranscriptPartial { text: "open the".into() },
        EventKind::TranscriptFinal { text: "open the mail".into() },
        EventKind::SnapshotTaken { id: SnapshotId(1), elements: 12, image: false, ms: 40 },
        EventKind::ModelRequest {
            model: "gpt-6-luna".into(),
            tier: 1,
            billing: BillingPath::ChatGptPlan,
            image: true,
        },
        EventKind::ModelFirstToken { ms: 420 },
        EventKind::ModelUsage { model: "gpt-6-luna".into(), input: 900, cached: 700, output: 60 },
        EventKind::Say { text: "Opening the mail".into() },
        EventKind::ActionPlanned {
            id: id.clone(),
            op: "click".into(),
            label: "Click \"New mail\"".into(),
            private_label: "Click \"New mail\"".into(),
            target: Some(Rect::new(10, 20, 100, 30)),
        },
        EventKind::ActionStarted { id: id.clone() },
        EventKind::ActionEnded { id: id.clone(), outcome: Outcome::Sent, ms: 35 },
        EventKind::Checked {
            actions: vec![id.clone()],
            passed: Some(true),
            expected: "\"Send\" appears".into(),
        },
        EventKind::WaitingForApp { app: "olk.exe".into() },
        EventKind::BarInTheWay { area: Rect::new(1, 2, 3, 4) },
        EventKind::Annotated {
            id: id.clone(),
            shape: "circle".into(),
            element: Some("k1".into()),
            area: Rect::new(1, 2, 3, 4),
            text: Some("Here".into()),
        },
        EventKind::AnnotationsCleared,
        EventKind::ApprovalAsked {
            request: ApprovalRequest {
                id: approval,
                title: "Click \"Send\"".into(),
                reason: "\"Send\" sends or shares something.".into(),
                app: "olk.exe".into(),
                details: vec![("To".into(), "asha@example.com".into())],
                editable_text: None,
            },
        },
        EventKind::ApprovalAnswered { id: approval, decision: Decision::Approve },
        EventKind::ApprovalAnswered { id: approval, decision: Decision::Edit { text: "x".into() } },
        EventKind::QuestionAsked { question: "Which Asha?".into(), options: vec!["Asha R".into()] },
        EventKind::Escalated { reason: "two checks failed".into() },
        EventKind::UserTookOver,
        EventKind::Stopped { by: StopSource::Button, ms_to_halt: 1 },
        EventKind::Notice { text: "Usage limit reached.".into(), help: Some(Help::ManageUsage) },
        EventKind::TaskEnded {
            status: Status::Done,
            summary: "Done".into(),
            evidence: "It shows.".into(),
        },
    ];
    for kind in &all {
        // Adding a kind breaks this match. Add an example above as well.
        match kind {
            EventKind::StateChanged { .. }
            | EventKind::TranscriptPartial { .. }
            | EventKind::TranscriptFinal { .. }
            | EventKind::SnapshotTaken { .. }
            | EventKind::ModelRequest { .. }
            | EventKind::ModelFirstToken { .. }
            | EventKind::ModelUsage { .. }
            | EventKind::Say { .. }
            | EventKind::ActionPlanned { .. }
            | EventKind::ActionStarted { .. }
            | EventKind::ActionEnded { .. }
            | EventKind::Checked { .. }
            | EventKind::WaitingForApp { .. }
            | EventKind::BarInTheWay { .. }
            | EventKind::Annotated { .. }
            | EventKind::AnnotationsCleared
            | EventKind::ApprovalAsked { .. }
            | EventKind::ApprovalAnswered { .. }
            | EventKind::QuestionAsked { .. }
            | EventKind::Escalated { .. }
            | EventKind::UserTookOver
            | EventKind::Stopped { .. }
            | EventKind::Notice { .. }
            | EventKind::TaskEnded { .. } => {}
        }
    }
    all
}

#[test]
fn the_interface_knows_every_event() {
    let task = Some(TaskId(uuid::Uuid::from_u128(1)));
    let events: Vec<Event> = (0..)
        .zip(examples())
        .map(|(seq, kind)| Event { seq, task, at_ms: seq * 10, kind })
        .collect();
    let now = serde_json::to_string_pretty(&events).unwrap() + "\n";
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/desktop/src/fixtures/events.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(file, &now).unwrap();
    }
    let saved = std::fs::read_to_string(file).unwrap_or_default();
    assert_eq!(saved, now, "run this test with UPDATE_FIXTURES=1 and check the interface");
    let back: Vec<Event> = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, events);
}
