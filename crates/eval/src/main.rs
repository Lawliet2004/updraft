//! Runs the tasks with a real model and writes a report.

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use clap::{Parser, ValueEnum};
use updraft_agent::Models;
use updraft_auth::{AuthManager, Secret};
use updraft_core::{config::ModelChoice, paths::data_dir};
use updraft_eval::{
    report,
    run::{Record, Runner},
    screen::Screen,
    script::Solver,
    task::Suite,
};
use updraft_providers::{Capabilities, ModelProvider, OpenAi, SpendMeter};

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

#[derive(Parser)]
#[command(about = "Runs real tasks with the agent and reports what worked")]
struct Args {
    /// Who solves the tasks. "script" uses no account and only tests the tasks
    #[arg(long, value_enum, default_value = "script")]
    with: With,
    #[arg(long, value_enum, default_value = "routed")]
    mode: Mode,
    /// "chrome" is invisible and works everywhere. "windows" uses the real screen
    #[arg(long, value_enum, default_value = "chrome")]
    screen: Where,
    /// single, multi, visual, guarded, native
    #[arg(long, value_delimiter = ',')]
    group: Vec<String>,
    /// Only these tasks, by ID
    #[arg(long, value_delimiter = ',')]
    task: Vec<String>,
    #[arg(long, default_value_t = 1)]
    runs: u32,
    #[arg(long, default_value = "target/eval")]
    out: PathBuf,
    /// Start, although this uses up plan allowance or money
    #[arg(long)]
    yes: bool,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum With {
    Script,
    Plan,
    /// Reads the key from the OPENAI_API_KEY variable
    ApiKey,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    /// Starts with Luna and changes to Terra when needed
    Routed,
    Luna,
    Terra,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Where {
    Chrome,
    Windows,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run(Args::parse()).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn provider(with: With) -> Result<Option<Arc<dyn ModelProvider>>> {
    let dir = data_dir().ok_or("cannot find the data folder for this user")?;
    Ok(match with {
        With::Script => None,
        With::Plan => {
            let auth = AuthManager::open(&dir).await?;
            Some(Arc::new(OpenAi::chatgpt_plan(auth, Capabilities::default())?))
        }
        With::ApiKey => {
            let key = std::env::var("OPENAI_API_KEY").map_err(|_| "OPENAI_API_KEY is not set")?;
            let spend = Arc::new(SpendMeter::open(&dir.join("spend.json"), None, None));
            Some(Arc::new(OpenAi::api_key(Secret::new(key), Capabilities::default(), spend)?))
        }
    })
}

async fn run(args: Args) -> Result<bool> {
    let suite = Suite::load()?;
    let tasks: Vec<_> = suite
        .tasks
        .iter()
        .filter(|t| args.task.is_empty() || args.task.contains(&t.id))
        .filter(|t| match args.group.is_empty() {
            true => t.group != "native" || args.task.contains(&t.id),
            false => args.group.contains(&t.group),
        })
        .cloned()
        .collect();
    if tasks.is_empty() {
        return Err("no task fits these options".into());
    }
    let (with, mode) = (args.with, args.mode);
    if with != With::Script && !args.yes {
        return Err(format!(
            "This runs {} tasks {} times with a real model. Each task needs about 2 to 15 \
             requests, which count against {}. Add --yes to start.",
            tasks.len(),
            args.runs,
            if with == With::Plan { "your ChatGPT plan" } else { "your API account" }
        )
        .into());
    }
    if args.screen == Where::Windows {
        println!("The agent now uses your real screen. Press Esc twice to stop a task.");
        if tasks.iter().any(|t| t.group == "native") {
            println!(
                "The Notepad and Explorer windows are sent to the model. Close private notes \
                 first. These windows stay open afterwards."
            );
        }
    }
    let provider = provider(with).await?;
    let choice = match mode {
        Mode::Routed => ModelChoice::Automatic,
        Mode::Luna => ModelChoice::Fast,
        Mode::Terra => ModelChoice::Best,
    };
    let models = match &provider {
        Some(p) => Models::pick(&p.list_models().await?, &choice)
            .ok_or("this account has neither Luna nor Terra")?,
        None => Models::same("script"),
    };
    let screen = match args.screen {
        Where::Chrome => Screen::chrome().await?,
        Where::Windows => Screen::windows().await?,
    };
    let title = match &provider {
        Some(_) => format!("{} (fast {}, best {})", name(&mode), models.fast, models.best),
        None => "Scripted solutions, no model".into(),
    };
    let runner = Runner { suite, screen, models, choice };
    let mut records: Vec<Record> = Vec::new();
    'all: for run in 1..=args.runs {
        for task in &tasks {
            let solver = provider.clone().unwrap_or_else(|| Arc::new(Solver::new(task)));
            let record = runner.run(task, solver, run).await?;
            let mark = if record.ok { "ok    " } else { "FAILED" };
            println!(
                "{mark} {:<20} {:>6} ms  {}",
                task.id,
                record.total_ms,
                record.wrong.join("; ")
            );
            let limit = record.ending.as_deref() == Some("no_service");
            records.push(record);
            if limit {
                println!("The provider does not answer any more, so the rest was not run.");
                break 'all;
            }
        }
    }
    let text = report::markdown(&title, &records);
    std::fs::create_dir_all(&args.out)?;
    let base = args.out.join(format!("{}-{}", name(&with), name(&mode)));
    std::fs::write(base.with_extension("json"), serde_json::to_vec_pretty(&records)?)?;
    std::fs::write(base.with_extension("md"), &text)?;
    println!("\n{text}\nSaved as {}.md and .json", base.display());
    Ok(records.iter().all(|r| r.ok))
}

fn name(value: &impl ValueEnum) -> String {
    value.to_possible_value().map(|v| v.get_name().to_owned()).unwrap_or_default()
}
