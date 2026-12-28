//! The app without its windows: settings, account, provider and the running
//! agent. The windows only ever talk to this.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
};

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use updraft_agent::{Agent, Config, Deps, Models};
use updraft_auth::{AuthError, AuthManager, Secret, SessionStatus, SignOut};
use updraft_core::{
    ApprovalId, Decision, EventBus, State, StopSource,
    config::{ModelChoice, ProviderChoice, Settings},
};
use updraft_platform::{Chord, Signal};
use updraft_policy::Policy;
use updraft_providers::{Capabilities, Feature, ModelInfo, ModelProvider, OpenAi, SpendMeter};

use crate::{
    history::{Entry, History, Recorder},
    host::{Host, Watcher},
};

/// Something the user has to know or do. `code` tells the window which button
/// to offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: &'static str,
    pub text: String,
}

fn problem(code: &'static str, text: impl ToString) -> Problem {
    Problem { code, text: text.to_string() }
}

impl From<AuthError> for Problem {
    fn from(e: AuthError) -> Self {
        problem(if matches!(e, AuthError::NotSignedIn) { "sign_in" } else { "account" }, e)
    }
}

impl From<std::io::Error> for Problem {
    fn from(e: std::io::Error) -> Self {
        problem("storage", format!("Could not save: {e}"))
    }
}

/// Everything a window needs to draw itself. Never contains a token or a key.
#[derive(Debug, Serialize)]
pub struct Overview {
    pub version: &'static str,
    pub demo: bool,
    pub state: State,
    pub settings: Settings,
    /// Set when the settings file could not be read.
    pub settings_problem: Option<String>,
    /// Set when this system cannot be controlled.
    pub host_problem: Option<String>,
    pub account: Option<SessionStatus>,
    pub signing_in: bool,
    pub has_key: bool,
    pub models: Vec<ModelInfo>,
    pub models_problem: Option<String>,
    pub spent_today_usd: Option<f64>,
}

pub struct Service {
    dir: PathBuf,
    pub bus: EventBus,
    pub auth: Arc<AuthManager>,
    pub host: Result<Host, String>,
    settings: RwLock<Settings>,
    settings_problem: Mutex<Option<String>>,
    provider: tokio::sync::Mutex<Option<Arc<dyn ModelProvider>>>,
    spend: Mutex<Option<Arc<SpendMeter>>>,
    models: RwLock<Result<Vec<ModelInfo>, String>>,
    agent: RwLock<Option<Agent>>,
    watcher: Mutex<Option<Watcher>>,
    /// Held while a task starts, so that two requests cannot both start one.
    starting: tokio::sync::Mutex<()>,
    login: Mutex<Option<CancellationToken>>,
    pub history: History,
    scripted: Option<Arc<dyn ModelProvider>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub fn new(dir: &Path, auth: Arc<AuthManager>, host: Result<Host, String>) -> Self {
        let (settings, settings_problem) = match Settings::load(&dir.join("settings.json")) {
            Ok(settings) => (settings, None),
            Err(e) => (Settings::default(), Some(e.to_string())),
        };
        Self {
            dir: dir.to_owned(),
            bus: EventBus::default(),
            auth,
            host,
            settings: RwLock::new(settings),
            settings_problem: Mutex::new(settings_problem),
            provider: tokio::sync::Mutex::new(None),
            spend: Mutex::new(None),
            models: RwLock::new(Ok(Vec::new())),
            agent: RwLock::new(None),
            watcher: Mutex::new(None),
            starting: tokio::sync::Mutex::new(()),
            login: Mutex::new(None),
            history: History::open(&dir.join("history.json")),
            scripted: None,
        }
    }

    /// Uses this provider instead of the one from the settings.
    #[cfg(any(test, feature = "demo"))]
    pub fn scripted(mut self, provider: Arc<dyn ModelProvider>) -> Self {
        self.scripted = Some(provider);
        self
    }

    pub async fn overview(&self) -> Overview {
        let settings = self.settings();
        let account = self.auth.status().await.map_err(|e| tracing::warn!("account: {e}")).ok();
        let has_key = match key_name(&settings.provider) {
            Some(name) => matches!(self.auth.key(&name).await, Ok(Some(_))),
            None => false,
        };
        // No lock may be held while waiting, so these come after.
        let models = self.models.read().unwrap_or_else(PoisonError::into_inner).clone();
        Overview {
            version: env!("CARGO_PKG_VERSION"),
            demo: cfg!(feature = "demo"),
            state: self.agent().map_or(State::Idle, |a| a.state()),
            settings_problem: locked(&self.settings_problem).clone(),
            host_problem: self.host.as_ref().err().cloned(),
            account,
            signing_in: locked(&self.login).is_some(),
            has_key,
            models_problem: models.as_ref().err().cloned(),
            models: models.unwrap_or_default(),
            spent_today_usd: locked(&self.spend).as_ref().map(|s| s.spent_today()),
            settings,
        }
    }

    // ---- Settings ---------------------------------------------------------

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub async fn save_settings(&self, new: Settings) -> Result<(), Problem> {
        check_settings(&new).map_err(|text| problem("settings", text))?;
        let file = self.dir.join("settings.json");
        if locked(&self.settings_problem).is_some() {
            // Keep the damaged file. It may hold rules that the user wants back.
            std::fs::rename(&file, self.dir.join("settings.damaged.json"))?;
        }
        new.save(&file)?;
        *locked(&self.settings_problem) = None;
        let old = std::mem::replace(
            &mut *self.settings.write().unwrap_or_else(PoisonError::into_inner),
            new.clone(),
        );
        if old.provider != new.provider || old.limits.daily_usd != new.limits.daily_usd {
            self.forget_provider().await;
        }
        Ok(())
    }

    // ---- Account ----------------------------------------------------------

    /// Opens the browser through `open` and waits for the user to come back.
    pub async fn sign_in(
        &self,
        new_account: bool,
        open: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<bool, Problem> {
        let cancel = CancellationToken::new();
        if let Some(old) = locked(&self.login).replace(cancel.clone()) {
            old.cancel();
        }
        let result = async {
            let pending = self.auth.begin_login(new_account).await?;
            open(pending.url())
                .map_err(|e| problem("browser", format!("The browser could not be opened: {e}")))?;
            tokio::select! {
                () = cancel.cancelled() => Err(problem("cancelled", "Sign-in was cancelled.")),
                done = self.auth.finish_login(pending) => Ok(done?),
            }
        }
        .await;
        if !cancel.is_cancelled() {
            *locked(&self.login) = None;
        }
        let outcome = result?;
        self.forget_provider().await;
        if !outcome.plan_usage {
            return Err(problem(
                "no_plan_usage",
                "You are signed in, but this app may not use your ChatGPT plan. Sign in again and \
                 allow it, or use an API key.",
            ));
        }
        Ok(outcome.first_time)
    }

    pub fn cancel_sign_in(&self) {
        if let Some(login) = locked(&self.login).take() {
            login.cancel();
        }
    }

    pub async fn sign_out(&self) -> Result<SignOut, Problem> {
        self.stop(StopSource::Command);
        self.forget_provider().await;
        Ok(self.auth.sign_out().await?)
    }

    /// For the provider that is selected now.
    pub async fn save_key(&self, key: String) -> Result<(), Problem> {
        let key = Secret::new(key.trim());
        let name = key_name(&self.settings().provider)
            .ok_or_else(|| problem("settings", "This provider does not use an API key."))?;
        if key.expose().is_empty() || key.expose().contains(char::is_whitespace) {
            return Err(problem("settings", "That does not look like an API key."));
        }
        self.auth.save_key(&name, key).await?;
        self.forget_provider().await;
        Ok(())
    }

    pub async fn delete_key(&self) -> Result<(), Problem> {
        if let Some(name) = key_name(&self.settings().provider) {
            self.stop(StopSource::Command);
            self.auth.delete_key(&name).await?;
            self.forget_provider().await;
        }
        Ok(())
    }

    // ---- Provider ---------------------------------------------------------

    async fn forget_provider(&self) {
        *self.provider.lock().await = None;
        *locked(&self.spend) = None;
        *self.models.write().unwrap_or_else(PoisonError::into_inner) = Ok(Vec::new());
    }

    async fn provider(&self) -> Result<Arc<dyn ModelProvider>, Problem> {
        if let Some(p) = &self.scripted {
            return Ok(p.clone());
        }
        let mut current = self.provider.lock().await;
        if let Some(p) = &*current {
            return Ok(p.clone());
        }
        let settings = self.settings();
        let caps = Capabilities::new(self.known_features(&settings.provider));
        let spend = Arc::new(SpendMeter::open(
            &self.dir.join("spend.json"),
            settings.limits.daily_usd,
            None,
        ));
        let made = match &settings.provider {
            ProviderChoice::ChatGptPlan => OpenAi::chatgpt_plan(self.auth.clone(), caps),
            ProviderChoice::OpenAiKey => {
                let key = self.auth.key("openai").await?.ok_or_else(|| {
                    problem("api_key", "Enter your OpenAI API key in the settings.")
                })?;
                *locked(&self.spend) = Some(spend.clone());
                OpenAi::api_key(key, caps, spend)
            }
            ProviderChoice::OpenAiCompatible { base_url } => {
                let name = key_name(&settings.provider).unwrap_or_default();
                let key = self.auth.key(&name).await?;
                OpenAi::compatible(base_url, key, caps, None)
            }
        };
        let made: Arc<dyn ModelProvider> = Arc::new(made.map_err(|e| problem("provider", e))?);
        *current = Some(made.clone());
        Ok(made)
    }

    fn features_file(&self, provider: &ProviderChoice) -> PathBuf {
        self.dir.join(match provider {
            ProviderChoice::ChatGptPlan => "features-plan.json",
            ProviderChoice::OpenAiKey => "features-key.json",
            ProviderChoice::OpenAiCompatible { .. } => "features-other.json",
        })
    }

    /// What the probe and earlier tasks found out. Missing means "not tested".
    fn known_features(&self, provider: &ProviderChoice) -> BTreeMap<Feature, bool> {
        if matches!(provider, ProviderChoice::OpenAiCompatible { .. }) {
            return BTreeMap::new();
        }
        std::fs::read(self.features_file(provider))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Reads the live model list. The names in it are the only ones we use.
    pub async fn refresh_models(&self) -> Result<(), Problem> {
        let provider = self.provider().await?;
        let list = provider.list_models().await;
        let result = list.as_ref().map(|_| ()).map_err(|e| problem("models", e));
        *self.models.write().unwrap_or_else(PoisonError::into_inner) =
            list.map_err(|e| e.to_string());
        result
    }

    async fn choose_models(&self, choice: &ModelChoice) -> Result<Models, Problem> {
        let known = || self.models.read().unwrap_or_else(PoisonError::into_inner).clone();
        if !known().is_ok_and(|m| !m.is_empty()) && !matches!(choice, ModelChoice::Specific { .. })
        {
            self.refresh_models().await?;
        }
        pick_models(&known().unwrap_or_default(), choice).ok_or_else(|| {
            problem(
                "models",
                "Neither Luna nor Terra is available here. Choose a model in settings.",
            )
        })
    }

    // ---- Tasks ------------------------------------------------------------

    pub fn agent(&self) -> Option<Agent> {
        self.agent.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn busy_agent(&self) -> Option<Agent> {
        self.agent().filter(|a| {
            !matches!(a.state(), State::Idle | State::Listening | State::Finished | State::Failed)
        })
    }

    pub fn is_busy(&self) -> bool {
        self.busy_agent().is_some()
    }

    /// The user began to correct something.
    pub fn hold(&self) {
        if let Some(agent) = self.agent() {
            agent.hold();
        }
    }

    /// Starts a task, or passes the text to the one that is running.
    pub async fn submit(self: &Arc<Self>, text: &str) -> Result<(), Problem> {
        if let Some(agent) = self.busy_agent() {
            agent.submit(text);
            return Ok(());
        }
        let _one = self.starting.lock().await;
        let agent = self.prepare(text).await?;
        *self.agent.write().unwrap_or_else(PoisonError::into_inner) = Some(agent.clone());
        agent.submit(text);
        Ok(())
    }

    async fn prepare(self: &Arc<Self>, text: &str) -> Result<Agent, Problem> {
        if let Some(e) = &*locked(&self.settings_problem) {
            return Err(problem("settings", format!("The settings file is damaged: {e}")));
        }
        let host = self.host.as_ref().map_err(|e| problem("unsupported", e))?;
        let settings = self.settings();
        if !settings.privacy_accepted {
            return Err(problem("consent", "Please read what is sent to the provider first."));
        }
        let stop: Chord =
            settings.shortcuts.stop.parse().map_err(|e| problem("settings", format!("{e}")))?;
        // Simple commands run on this computer and must not wait for a server.
        let offline = matches!(
            updraft_agent::local::parse(text),
            Some(updraft_agent::local::LocalCommand::Run(_))
        );
        let provider = self.provider().await?;
        let models = match self.choose_models(&settings.model).await {
            Ok(models) => models,
            Err(_) if offline => Models::same("gpt-6-luna"),
            Err(e) => return Err(e),
        };
        {
            let mut watcher = locked(&self.watcher);
            if watcher.is_none() {
                // Weak, because the watcher is stored in the service itself.
                let service = Arc::downgrade(self);
                let on_signal = move |signal: Signal| {
                    if let Some(agent) = service.upgrade().and_then(|s| s.agent()) {
                        agent.signal(signal);
                    }
                };
                *watcher = Some(host.watch(stop, Box::new(on_signal)).map_err(|e| {
                    problem(
                        "stop_key",
                        format!("The stop key does not work, so no task can run: {e}"),
                    )
                })?);
            }
        }
        let deps = Deps {
            desktop: host.desktop.clone(),
            capture: host.capture.clone(),
            gate: host.gate.clone(),
            provider,
            bus: self.bus.clone(),
        };
        Ok(Agent::new(
            deps,
            Config {
                models,
                choice: settings.model,
                speed: settings.speed,
                limits: settings.limits,
                custom_instructions: settings.custom_instructions,
                policy: Policy::new(&settings.app_rules),
            },
        ))
    }

    /// Harmless preparation while the user is still typing or speaking.
    pub async fn warm_up(self: &Arc<Self>) {
        if self.busy_agent().is_some() || !self.settings().privacy_accepted {
            return;
        }
        if let Ok(host) = &self.host {
            let desktop = host.desktop.clone();
            // The first read of an app is slow. The result is not kept.
            tokio::task::spawn_blocking(move || {
                let _ = desktop.read_tree(std::time::Duration::from_millis(900));
            });
        }
        let known = self.models.read().unwrap_or_else(PoisonError::into_inner).clone();
        if !known.is_ok_and(|m| !m.is_empty())
            && let Err(e) = self.refresh_models().await
        {
            tracing::info!("preparing the connection failed: {}", e.text);
        }
    }

    pub fn stop(&self, by: StopSource) {
        if let Some(agent) = self.agent() {
            agent.stop(by);
        }
    }

    /// The very last thing before the app ends, in good and in bad cases.
    pub fn let_go(&self) {
        if let Ok(host) = &self.host {
            host.gate.close();
        }
    }

    pub fn resume(&self) {
        if let Some(agent) = self.agent() {
            agent.resume();
        }
    }

    pub fn decide(&self, id: ApprovalId, decision: Decision) {
        if let Some(agent) = self.agent() {
            agent.decide(id, decision);
        }
    }

    /// Clears a finished task from the bar.
    pub fn dismiss(&self) {
        if let Some(agent) = self.agent() {
            agent.dismiss();
        }
    }

    /// Runs for as long as the app does: writes the history, and stops watching
    /// the user's input when no task needs it.
    pub async fn keep_records(self: Arc<Self>) {
        let mut events = self.bus.subscribe();
        let mut recorder = Recorder::default();
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let updraft_core::EventKind::StateChanged { to, .. } = event.kind {
                        tracing::debug!("state: {to:?}");
                    }
                    if let Some(entry) = recorder.push(&event) {
                        self.task_ended(entry);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    fn task_ended(&self, entry: Entry) {
        if self.busy_agent().is_none() {
            // Taken out first, so that the lock is free while its thread ends.
            let watcher = locked(&self.watcher).take();
            drop(watcher);
        }
        let settings = self.settings();
        if settings.history
            && let Err(e) = self.history.add(entry)
        {
            tracing::warn!("the history could not be saved: {e}");
        }
        if let Ok(provider) = self.provider.try_lock()
            && let Some(p) = &*provider
        {
            let file = self.features_file(&settings.provider);
            let saved = serde_json::to_vec(&p.capabilities().snapshot())
                .map_err(std::io::Error::from)
                .and_then(|json| updraft_core::config::write_atomic(&file, &json));
            if let Err(e) = saved {
                tracing::warn!("what the provider supports could not be saved: {e}");
            }
        }
    }
}

/// A key belongs to one server. It is never sent to a different one.
fn key_name(provider: &ProviderChoice) -> Option<String> {
    match provider {
        ProviderChoice::ChatGptPlan => None,
        ProviderChoice::OpenAiKey => Some("openai".into()),
        ProviderChoice::OpenAiCompatible { base_url } => Some(format!("server {base_url}")),
    }
}

fn pick_models(list: &[ModelInfo], choice: &ModelChoice) -> Option<Models> {
    if let ModelChoice::Specific { slug } = choice {
        return Some(Models::same(slug));
    }
    let find = |exact: &str, family: &str| {
        list.iter()
            .find(|m| m.slug == exact)
            .or_else(|| list.iter().find(|m| m.slug.contains(family)))
            .map(|m| m.slug.clone())
    };
    let fast = find("gpt-6-luna", "luna");
    let best = find("gpt-6.1-terra", "terra");
    Some(Models {
        fast: fast.clone().or_else(|| best.clone())?,
        best: best.or(fast)?,
        ..Models::same("")
    })
}

fn check_settings(s: &Settings) -> Result<(), String> {
    let keys = &s.shortcuts;
    let mut seen = Vec::new();
    for (name, text) in [
        ("Open", &keys.open),
        ("Stop", &keys.stop),
        ("Continue", &keys.resume),
        ("Talk", &keys.push_to_talk),
    ] {
        let chord: Chord =
            text.parse().map_err(|_| format!("{name}: \"{text}\" is not a shortcut."))?;
        if chord.modifiers.is_empty() && !matches!(chord.key, updraft_platform::Key::F(_)) {
            return Err(format!("{name}: add Ctrl, Alt or Shift, or use a function key."));
        }
        if seen.contains(&chord) {
            return Err(format!("{name}: \"{text}\" is used twice."));
        }
        seen.push(chord);
    }
    if s.custom_instructions.chars().count() > 4000 {
        return Err("The custom instructions are too long.".into());
    }
    if !(0.75..=2.0).contains(&s.overlay.scale) {
        return Err("The size must be between 75% and 200%.".into());
    }
    if !(1..=500).contains(&s.limits.model_calls_per_task)
        || !(1..=240).contains(&s.limits.minutes_per_task)
    {
        return Err("The task limits are out of range.".into());
    }
    if s.limits.daily_usd.is_some_and(|usd| !(usd.is_finite() && usd > 0.0)) {
        return Err("The daily cap must be more than zero.".into());
    }
    if let ProviderChoice::OpenAiCompatible { base_url } = &s.provider {
        OpenAi::compatible(base_url, None, Capabilities::default(), None)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
