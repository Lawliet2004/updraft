//! Where the tasks happen: an invisible Chrome on any system, or the real screen
//! of this computer.

use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::Value;
use updraft_agent::Agent;
use updraft_platform::{Capture, Desktop, InputGate};

use crate::{browser::Browser, pages::Pages, task::Task};

pub struct Screen {
    pub desktop: Arc<dyn Desktop>,
    pub capture: Arc<dyn Capture>,
    pub gate: Arc<InputGate>,
    pages: Pages,
    browser: Arc<Browser>,
    /// `None` for the invisible browser.
    real: Option<real::Real>,
}

/// One prepared task. What it opened is closed again when this is dropped.
pub struct Stage<'a> {
    pages: &'a Pages,
    run: String,
    folder: Option<tempfile::TempDir>,
    program: Option<Child>,
}

impl Stage<'_> {
    pub fn state(&self) -> Value {
        self.pages.state(&self.run)
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_ref().map(tempfile::TempDir::path)
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if let Some(program) = &mut self.program {
            // It may have ended, or have given the file to a copy that was open.
            let _ = program.kill();
            let _ = program.wait();
        }
    }
}

impl Screen {
    pub async fn chrome() -> Result<Self, String> {
        let browser = Arc::new(Browser::start(false).await.map_err(|e| e.to_string())?);
        Ok(Self {
            desktop: browser.clone(),
            capture: browser.clone(),
            gate: Arc::new(InputGate::new(browser.clone())),
            pages: Pages::start().await.map_err(|e| e.to_string())?,
            browser,
            real: None,
        })
    }

    /// The real screen, mouse and keyboard, with an ordinary Chrome window.
    pub async fn desktop() -> Result<Self, String> {
        let ((desktop, capture, gate), real) =
            tokio::task::spawn_blocking(real::Real::open).await.map_err(|e| e.to_string())??;
        let browser = Arc::new(Browser::start(true).await.map_err(|e| e.to_string())?);
        // A new window changes its size a few times.
        let (mut size, mut since) = (None, Instant::now());
        while since.elapsed() < Duration::from_secs(1) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now = browser.page_size().ok();
            if now != size {
                (size, since) = (now, Instant::now());
            }
        }
        Ok(Self {
            desktop,
            capture,
            gate: Arc::new(gate),
            pages: Pages::start().await.map_err(|e| e.to_string())?,
            browser,
            real: Some(real),
        })
    }

    /// The width and height of a page. The scripted solver cannot see it.
    pub fn page_size(&self) -> Result<(f64, f64), String> {
        self.browser.page_size().map_err(|e| e.to_string())
    }

    /// Opens the page or the program of a task in a clean state.
    pub async fn prepare(&self, task: &Task, run: u32) -> Result<Stage<'_>, String> {
        let run = format!("{}-{run}-{}", task.id, self.pages.next());
        let mut stage = Stage { pages: &self.pages, run, folder: None, program: None };
        let before = self.desktop.active_window().ok().map(|w| w.handle);
        if task.page.is_empty() {
            if self.real.is_none() {
                return Err(format!("{} needs --screen desktop", task.id));
            }
            let dir = tempfile::Builder::new()
                .prefix("updraft-task-")
                .tempdir()
                .map_err(|e| e.to_string())?;
            for (name, text) in &task.files {
                std::fs::write(dir.path().join(name), text).map_err(|e| e.to_string())?;
            }
            let [program, options @ .., target] = task.open.as_slice() else {
                return Err(format!("{} opens nothing", task.id));
            };
            let path = if target == "." { dir.path().to_owned() } else { dir.path().join(target) };
            let child = Command::new(program)
                .args(options)
                .arg(path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("{program}: {e}"))?;
            stage.folder = Some(dir);
            stage.program = Some(child);
        } else {
            let (browser, url) = (self.browser.clone(), self.pages.url(&stage.run, &task.page));
            tokio::task::spawn_blocking(move || browser.show(&url))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
        }
        if self.real.is_some() {
            self.wait_for_window(task, before.filter(|_| task.page.is_empty())).await?;
        }
        Ok(stage)
    }

    /// The window must be in front and quiet before the clock starts.
    async fn wait_for_window(&self, task: &Task, before: Option<u64>) -> Result<(), String> {
        let start = Instant::now();
        let mut quiet = (self.desktop.change_count(), Instant::now());
        while start.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let now = self.desktop.change_count();
            if now != quiet.0 {
                quiet = (now, Instant::now());
            }
            let front = self.desktop.active_window().ok();
            let ready = front.is_some_and(|w| match task.page.is_empty() {
                true => Some(w.handle) != before,
                false => w.app.contains("chrom"),
            });
            // A page may keep moving, but a new program first has to settle.
            let calm = quiet.1.elapsed() > Duration::from_millis(400);
            if ready && (calm || !task.page.is_empty() && start.elapsed().as_secs() >= 1) {
                return Ok(());
            }
        }
        Err(format!("the window for {} did not come to the front", task.id))
    }

    /// On a real screen the user can always stop the run or take over.
    pub fn watch(&self, agent: &Agent) -> Result<Option<Box<dyn Send>>, String> {
        self.real.as_ref().map(|real| real.watch(agent.clone())).transpose()
    }

    pub fn anything_held(&self) -> bool {
        // The gate releases what it pressed on a real screen, and has its own
        // tests for that.
        self.real.is_none() && self.browser.anything_held()
    }
}

type Parts = (Arc<dyn Desktop>, Arc<dyn Capture>, InputGate);

#[cfg(windows)]
mod real {
    use updraft_platform_windows::{InputWatcher, WindowsCapture, WindowsDesktop, WindowsInput};

    use super::*;

    pub struct Real;

    impl Real {
        pub fn open() -> Result<(Parts, Self), String> {
            let desktop = Arc::new(WindowsDesktop::new().map_err(|e| e.to_string())?);
            let gate = InputGate::new(Arc::new(WindowsInput));
            Ok(((desktop, Arc::new(WindowsCapture), gate), Self))
        }

        #[expect(clippy::unused_self, reason = "other systems need it")]
        pub fn watch(&self, agent: Agent) -> Result<Box<dyn Send>, String> {
            let stop = "ctrl+alt+backspace".parse().map_err(|_| "the stop key is not valid")?;
            let watcher = InputWatcher::start(stop, Box::new(move |signal| agent.signal(signal)));
            Ok(Box::new(watcher.map_err(|e| e.to_string())?))
        }
    }
}

#[cfg(target_os = "linux")]
mod real {
    use updraft_platform_linux::Linux;

    use super::*;

    pub struct Real {
        linux: Linux,
        _dir: tempfile::TempDir,
    }

    impl Real {
        /// The desktop asks for permission first.
        pub fn open() -> Result<(Parts, Self), String> {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let linux = Linux::new(dir.path()).map_err(|e| e.to_string())?;
            linux.allow().map_err(|e| e.to_string())?;
            let gate = InputGate::new(Arc::new(linux.clone()));
            let all = Arc::new(linux.clone());
            Ok(((all.clone(), all, gate), Self { linux, _dir: dir }))
        }

        pub fn watch(&self, agent: Agent) -> Result<Box<dyn Send>, String> {
            let stop = "ctrl+alt+backspace".parse().map_err(|_| "the stop key is not valid")?;
            let watcher = self.linux.watch(stop, Box::new(move |signal| agent.signal(signal)));
            Ok(Box::new(watcher.map_err(|e| e.to_string())?))
        }
    }

    impl Drop for Real {
        fn drop(&mut self) {
            self.linux.release();
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod real {
    use super::*;

    pub struct Real;

    impl Real {
        pub fn open() -> Result<(Parts, Self), String> {
            Err("Updraft cannot control this system yet. Use --screen chrome here.".into())
        }

        #[expect(clippy::unused_self, reason = "other systems need it")]
        pub fn watch(&self, _agent: Agent) -> Result<Box<dyn Send>, String> {
            Err("Updraft cannot control this system yet.".into())
        }
    }
}
