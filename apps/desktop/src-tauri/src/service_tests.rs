use std::time::Duration;

use serde_json::{Value, json};
use updraft_auth::{Endpoints, store::FileStore};
use updraft_core::{EventKind, Outcome, Rect, Status, config::ActionSpeed};
use updraft_platform::Role;
use updraft_platform_fake::{FakeDesktop, FakeWindow, Widget};
use updraft_providers::Replay;

use super::*;

struct Setup {
    dir: tempfile::TempDir,
    desktop: FakeDesktop,
}

impl Setup {
    fn new() -> Self {
        let window =
            FakeWindow::new(1, "notepad.exe", "Secret plans.txt", Rect::new(0, 0, 800, 600))
                .with(Widget::new(
                    "text",
                    Role::Document,
                    "Text editor",
                    Rect::new(0, 40, 800, 500),
                ))
                .with(Widget::new("view", Role::Button, "Zoom", Rect::new(0, 0, 50, 30)))
                .with(Widget::new("a", Role::Button, "Font", Rect::new(60, 0, 50, 30)))
                .with(Widget::new("b", Role::Button, "Tools", Rect::new(120, 0, 50, 30)));
        Self { dir: tempfile::tempdir().unwrap(), desktop: FakeDesktop::new(vec![window]) }
    }

    fn service(&self, turns: Vec<Vec<Value>>) -> Arc<Service> {
        let store = Box::new(FileStore::new(self.dir.path()));
        let auth = AuthManager::with(self.dir.path(), Endpoints::default(), store).unwrap();
        let service = Service::new(self.dir.path(), auth, Ok(Host::fake(&self.desktop)));
        Arc::new(service.scripted(Arc::new(Replay::new(turns))))
    }
}

async fn accept(service: &Service) {
    let settings = Settings {
        privacy_accepted: true,
        speed: ActionSpeed::Fast,
        model: ModelChoice::Specific { slug: "luna".into() },
        ..Settings::default()
    };
    service.save_settings(settings).await.unwrap();
}

fn turn(tool: &str, args: &Value) -> Vec<Value> {
    let item = json!({"type": "function_call", "id": "f", "call_id": "c", "name": tool, "arguments": args.to_string()});
    vec![
        json!({"type": "response.created", "response": {"id": tool}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": {"type": "function_call", "id": "f", "call_id": "c", "name": tool, "arguments": ""}}),
        json!({"type": "response.function_call_arguments.done", "item_id": "f", "arguments": args.to_string()}),
        json!({"type": "response.completed", "response": {"id": tool, "output": [item], "usage": {}}}),
    ]
}

async fn wait_for_end(service: &Service, events: &mut updraft_core::EventReceiver) -> Status {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        if let EventKind::TaskEnded { status, .. } = event.expect("no end").unwrap().kind {
            // The records are written by another task.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = service;
            return status;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_runs_before_the_user_agrees() {
    let setup = Setup::new();
    let service = setup.service(vec![]);
    let refused = service.submit("scroll down").await.unwrap_err();
    assert_eq!(refused.code, "consent");
    assert!(setup.desktop.world().events.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn simple_commands_work_without_a_model_list() {
    let setup = Setup::new();
    let service = setup.service(vec![]);
    accept(&service).await;
    let automatic = Settings { model: ModelChoice::Automatic, ..service.settings() };
    service.save_settings(automatic).await.unwrap();
    let mut events = service.bus.subscribe();
    service.submit("scroll down").await.unwrap();
    assert_eq!(wait_for_end(&service, &mut events).await, Status::Done);
    assert!(!setup.desktop.world().events.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_never_holds_what_was_typed_or_seen() {
    let setup = Setup::new();
    let typing = json!({"say": "s", "actions": [{"op": "type", "target": {"el": "s1:1"}, "text": "my private words", "replace": false}],
        "expect": {"kind": "none", "value": null}});
    let end = json!({"status": "done", "summary": "wrote Secret plans", "evidence": "Secret"});
    let service = setup.service(vec![turn("act", &typing), turn("finish", &end)]);
    accept(&service).await;
    tokio::spawn(service.clone().keep_records());
    tokio::time::sleep(Duration::from_millis(20)).await;
    let mut events = service.bus.subscribe();
    service.submit("write my diary entry for today").await.unwrap();
    assert_eq!(wait_for_end(&service, &mut events).await, Status::Done);
    assert_eq!(setup.desktop.world().value("text"), "my private words");

    let file = std::fs::read_to_string(setup.dir.path().join("history.json")).unwrap();
    for hidden in ["private words", "Secret", "diary"] {
        assert!(!file.contains(hidden), "{hidden} is in {file}");
    }
    let list = service.history.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].steps[0].label, "Type 16 characters in \"Text editor\"");
    assert_eq!(list[0].steps[0].outcome, Some(Outcome::Sent));
    assert!(locked(&service.watcher).is_none(), "input is only watched during a task");

    service.history.clear().unwrap();
    assert!(!setup.dir.path().join("history.json").exists() && service.history.list().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_settings_file_is_kept_and_blocks_tasks() {
    let setup = Setup::new();
    let file = setup.dir.path().join("settings.json");
    std::fs::write(&file, r#"{"app_rules": {"bank.exe": "nev"#).unwrap();
    let service = setup.service(vec![]);
    assert!(service.overview().await.settings_problem.is_some());
    assert_eq!(service.submit("scroll down").await.unwrap_err().code, "settings");
    accept(&service).await;
    let kept = std::fs::read_to_string(setup.dir.path().join("settings.damaged.json")).unwrap();
    assert!(kept.contains("bank.exe"));
    assert!(service.overview().await.settings_problem.is_none());
}

#[tokio::test]
async fn bad_settings_are_refused() {
    let setup = Setup::new();
    let service = setup.service(vec![]);
    let good = Settings::default();
    check_settings(&good).unwrap();
    let mut cases = vec![good.clone(); 7];
    cases[0].shortcuts.stop = "s".into();
    cases[1].shortcuts.stop = good.shortcuts.open.clone();
    cases[2].overlay.scale = f32::NAN;
    cases[3].limits.model_calls_per_task = 0;
    cases[4].limits.daily_usd = Some(-1.0);
    cases[5].provider =
        ProviderChoice::OpenAiCompatible { base_url: "http://evil.example/v1".into() };
    cases[6].custom_instructions = "x".repeat(4001);
    for bad in cases {
        assert_eq!(service.save_settings(bad).await.unwrap_err().code, "settings");
    }
    assert_eq!(service.settings(), good);
}

#[tokio::test]
async fn a_key_stays_with_its_own_server() {
    let setup = Setup::new();
    let service = setup.service(vec![]);
    let with = |url: &str| Settings {
        provider: ProviderChoice::OpenAiCompatible { base_url: url.into() },
        ..Settings::default()
    };
    service.save_settings(with("https://one.example/v1")).await.unwrap();
    service.save_key(" sk-secret-1 ".into()).await.unwrap();
    assert!(service.overview().await.has_key);
    let shown = serde_json::to_string(&service.overview().await).unwrap();
    assert!(!shown.contains("sk-secret"), "a key must never reach a window");

    service.save_settings(with("https://two.example/v1")).await.unwrap();
    assert!(!service.overview().await.has_key);
    service.save_settings(with("https://one.example/v1")).await.unwrap();
    service.delete_key().await.unwrap();
    assert!(!service.overview().await.has_key);
}

#[test]
fn models_come_from_the_live_list() {
    let list = |slugs: &[&str]| -> Vec<ModelInfo> {
        let info = |s: &&str| ModelInfo { slug: (*s).into(), display_name: (*s).into() };
        slugs.iter().map(info).collect()
    };
    let pick = |slugs: &[&str]| {
        Models::pick(&list(slugs), &ModelChoice::Automatic).map(|m| (m.fast, m.best))
    };
    let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
    assert_eq!(pick(&["x", "gpt-6.1-terra", "gpt-6-luna"]), pair("gpt-6-luna", "gpt-6.1-terra"));
    assert_eq!(pick(&["gpt-6-luna"]), pair("gpt-6-luna", "gpt-6-luna"));
    assert_eq!(pick(&["x"]), None);
}
