//! Runs every task in a real, invisible Chrome with a scripted model. Needs
//! Chrome or Chromium, or its path in `UPDRAFT_CHROME`. No account is used.

use std::sync::Arc;

use updraft_agent::Models;
use updraft_core::config::ModelChoice;
use updraft_eval::{run::Runner, screen::Screen, script::Solver, task::Suite};

async fn runner() -> Runner {
    Runner {
        suite: Suite::load().unwrap(),
        screen: Screen::chrome().await.unwrap(),
        models: Models::same("script"),
        choice: ModelChoice::Automatic,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_task_can_be_solved() {
    let runner = runner().await;
    let mut failed = Vec::new();
    for task in runner.suite.tasks.iter().filter(|t| t.group != "native") {
        let r = runner.run(task, Arc::new(Solver::new(task)), 1).await.unwrap();
        if !r.ok || r.extra_clicks > 0 {
            failed.push(format!("{}: {:?}, {} extra clicks", r.task, r.wrong, r.extra_clicks));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_task_passes_when_nothing_was_done() {
    let runner = runner().await;
    for task in runner.suite.tasks.iter().filter(|t| t.group != "native") {
        let r = runner.run(task, Arc::new(Solver::claimer()), 1).await.unwrap();
        // The local commands may solve a few of these without a model.
        assert!(!r.ok || r.model_calls == 0, "{} passed without any work", task.id);
    }
}
