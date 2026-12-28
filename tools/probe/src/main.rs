//! Milestone 0: signs in and finds out what this account can really do.

mod checks;

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use clap::{Parser, Subcommand, ValueEnum};
use updraft_auth::{AuthManager, Secret, SignOut, store::Protection};
use updraft_core::paths::data_dir;
use updraft_providers::{
    Capabilities, KEY_FEATURES, ModelProvider, OpenAi, PLAN_FEATURES, SpendMeter,
};

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

#[derive(Parser)]
#[command(about = "Tests what a ChatGPT plan or an API key can do with this app")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Sign in with ChatGPT in the browser
    Login {
        /// Register again, to add a different account
        #[arg(long)]
        new_account: bool,
        /// Print the address instead of opening the browser
        #[arg(long)]
        no_browser: bool,
    },
    /// Show who is signed in. Never shows a token
    Status,
    /// Force a token refresh
    Refresh,
    /// Revoke the session and delete the local tokens
    Logout,
    /// List the models this account may use
    Models {
        #[arg(long, value_enum, default_value = "plan")]
        route: Route,
    },
    /// Run the capability tests and save docs/capabilities.json
    Run {
        #[command(flatten)]
        options: Options,
    },
    /// Measure latency and add it to docs/capabilities.json
    Bench {
        #[command(flatten)]
        options: Options,
        #[arg(long, default_value_t = 20)]
        runs: usize,
        #[arg(long, value_delimiter = ',', default_value = "low,medium")]
        efforts: Vec<String>,
    },
}

#[derive(clap::Args)]
struct Options {
    #[arg(long, value_enum, default_value = "plan")]
    route: Route,
    /// Models to test. Default: Luna and Terra, from the live list
    #[arg(long, value_delimiter = ',')]
    models: Vec<String>,
    #[arg(long, default_value = "docs/capabilities.json")]
    out: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum Route {
    Plan,
    /// Reads the key from the OPENAI_API_KEY variable
    ApiKey,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    tokio::select! {
        result = run(Args::parse().command) => match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::FAILURE
            }
        },
        _ = tokio::signal::ctrl_c() => {
            eprintln!("Stopped.");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<()> {
    let dir = data_dir().ok_or("cannot find the data folder for this user")?;
    let auth = AuthManager::open(&dir).await?;
    match command {
        Command::Login { new_account, no_browser } => login(&auth, new_account, no_browser).await,
        Command::Status => status(&auth).await,
        Command::Refresh => {
            let old = auth.access_token().await?;
            let new = auth.replace_token(&old).await?;
            println!("Refreshed. The access token changed: {}", old != new);
            status(&auth).await
        }
        Command::Logout => {
            println!(
                "{}",
                match auth.sign_out().await? {
                    SignOut::Revoked => "Signed out. ChatGPT confirmed that access was revoked.",
                    SignOut::NotConfirmed =>
                        "Signed out on this computer, but ChatGPT did not confirm. \
                         Disconnect Updraft in ChatGPT settings to be sure.",
                    SignOut::WasNotSignedIn => "Nobody was signed in.",
                }
            );
            Ok(())
        }
        Command::Models { route } => {
            for m in provider(route, auth)?.list_models().await? {
                println!("{:<28} {}", m.slug, m.display_name);
            }
            Ok(())
        }
        Command::Run { options } => {
            let (p, name) = (provider(options.route, auth)?, options.route.name());
            let file = dir.join(match options.route {
                Route::Plan => PLAN_FEATURES,
                Route::ApiKey => KEY_FEATURES,
            });
            checks::run(&p, name, options.models, &options.out, &file).await
        }
        Command::Bench { options, runs, efforts } => {
            let (p, name) = (provider(options.route, auth)?, options.route.name());
            checks::bench(&p, name, options.models, &options.out, runs, &efforts).await
        }
    }
}

impl Route {
    fn name(self) -> &'static str {
        match self {
            Self::Plan => "chatgpt_plan",
            Self::ApiKey => "api_key",
        }
    }
}

fn provider(route: Route, auth: Arc<AuthManager>) -> Result<OpenAi> {
    Ok(match route {
        Route::Plan => OpenAi::chatgpt_plan(auth, Capabilities::default())?,
        Route::ApiKey => {
            let key = std::env::var("OPENAI_API_KEY").map_err(|_| "OPENAI_API_KEY is not set")?;
            let file = data_dir().ok_or("no data folder")?.join("spend.json");
            let spend = Arc::new(SpendMeter::open(&file, None, None));
            OpenAi::api_key(Secret::new(key), Capabilities::default(), spend)?
        }
    })
}

async fn login(auth: &AuthManager, new_account: bool, no_browser: bool) -> Result<()> {
    let pending = auth.begin_login(new_account).await?;
    if no_browser || webbrowser::open(pending.url()).is_err() {
        println!("Open this address in your browser:\n\n{}\n", pending.url());
    }
    println!("Waiting up to five minutes for you to approve in the browser...");
    let outcome = auth.finish_login(pending).await?;
    if outcome.first_time && outcome.plan_usage {
        println!(
            "\nEligible requests use your ChatGPT plan. Manage usage in ChatGPT settings. \
             This app adds no charge."
        );
    }
    status(auth).await
}

async fn status(auth: &AuthManager) -> Result<()> {
    let s = auth.status().await?;
    let who = s.account.and_then(|a| a.email.or(a.name)).unwrap_or_else(|| "unknown".into());
    if !s.signed_in {
        println!("Not signed in.");
        return Ok(());
    }
    println!("Signed in as {who}");
    println!("Plan usage:  {}", if s.plan_usage { "granted" } else { "not granted" });
    println!("Token lasts: {} more seconds", s.expires_in_secs.unwrap_or(0));
    println!(
        "Storage:     {}",
        match s.protection {
            Protection::System => "encrypted by the operating system",
            Protection::PlainFile => "WARNING: a private file, not encrypted",
        }
    );
    Ok(())
}
