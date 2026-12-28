//! Runs the tasks with a real model and writes a report.

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};

use clap::{Parser, ValueEnum};
use updraft_agent::Models;
use updraft_auth::{AuthManager, Secret};
use updraft_core::{config::ModelChoice, paths::data_dir};
use updraft_eval::{
    report,
    run::{Record, Runner},
    screen::Screen,
    script::Solver,
    task::{Suite, Task},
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
    /// "chrome" is invisible and works everywhere. "desktop" uses the real screen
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
    /// Repeat for this long and watch the memory. Only for scripted tasks
    #[arg(long, conflicts_with = "runs")]
    minutes: Option<u64>,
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
    Desktop,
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
        .filter(|t| t.fits_this_system())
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
    if args.screen == Where::Desktop {
        println!("The agent now uses your real screen. Press Esc twice to stop a task.");
        if tasks.iter().any(|t| t.group == "native") {
            println!(
                "The windows of the editor and the file manager are sent to the model. Close \
                 private files first."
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
        Where::Desktop => Screen::desktop().await?,
    };
    let title = match &provider {
        Some(_) => format!("{} (fast {}, best {})", name(&mode), models.fast, models.best),
        None => "Scripted solutions, no model".into(),
    };
    let page = screen.page_size()?;
    let runner = Runner { suite, screen, models, choice };
    if let Some(minutes) = args.minutes {
        if provider.is_some() {
            return Err("--minutes works only with --with script".into());
        }
        return soak(&runner, &tasks, Duration::from_secs(minutes * 60)).await;
    }
    let mut records: Vec<Record> = Vec::new();
    'all: for run in 1..=args.runs {
        for task in &tasks {
            let solver = provider.clone().unwrap_or_else(|| Arc::new(Solver::new(task, page)));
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

/// Runs the scripted tasks again and again. Fails if any run fails, a key stays
/// down, or the memory keeps growing.
async fn soak(runner: &Runner, tasks: &[Task], limit: Duration) -> Result<bool> {
    let (start, page) = (Instant::now(), runner.screen.page_size()?);
    let (mut runs, mut failed, mut memory) = (0u32, 0u32, Vec::new());
    while start.elapsed() < limit {
        for task in tasks {
            let record = runner.run(task, Arc::new(Solver::new(task, page)), runs).await?;
            runs += 1;
            if !record.ok {
                failed += 1;
                println!("FAILED {}: {}", task.id, record.wrong.join("; "));
            }
        }
        let now = memory_mb().ok_or("the memory use of this program is not known")?;
        memory.push(now);
        println!(
            "{:>5} s  {runs:>6} tasks  {failed} failed  {now:.1} MB",
            start.elapsed().as_secs()
        );
    }
    // The first quarter fills caches.
    let warm = memory.len() / 4;
    let growth = memory.last().copied().unwrap_or(0.0) - memory[warm.min(memory.len() - 1)];
    println!("After warming up, the memory changed by {growth:+.1} MB.");
    Ok(failed == 0 && growth < 15.0)
}

fn memory_mb() -> Option<f64> {
    #[cfg(windows)]
    return updraft_platform_windows::memory_in_use().map(|bytes| bytes as f64 / 1e6);
    #[cfg(not(windows))]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
        Some(line.trim().strip_suffix(" kB")?.parse::<f64>().ok()? / 1e3)
    }
}

fn name(value: &impl ValueEnum) -> String {
    value.to_possible_value().map(|v| v.get_name().to_owned()).unwrap_or_default()
}
