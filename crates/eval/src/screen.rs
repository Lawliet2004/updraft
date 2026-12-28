//! Where the tasks happen: an invisible Chrome on any system, or the real screen
//! of a Windows PC.

use std::{path::Path, sync::Arc};

use serde_json::Value;
use updraft_agent::Agent;
use updraft_platform::{Capture, Desktop, InputGate};

use crate::{browser::Browser, pages::Pages, task::Task};

pub struct Screen {
    pub desktop: Arc<dyn Desktop>,
    pub capture: Arc<dyn Capture>,
    pub gate: Arc<InputGate>,
    pages: Pages,
    kind: Kind,
}

enum Kind {
    Chrome(Arc<Browser>),
    #[cfg(windows)]
    Windows,
}

/// One prepared task. What it opened is closed again when this is dropped.
pub struct Stage<'a> {
    pages: &'a Pages,
    run: String,
    folder: Option<tempfile::TempDir>,
    #[cfg(windows)]
    _window: Option<crate::browser::AppWindow>,
}

impl Stage<'_> {
    pub fn state(&self) -> Value {
        self.pages.state(&self.run)
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_ref().map(tempfile::TempDir::path)
    }
}

impl Screen {
    pub async fn chrome() -> Result<Self, String> {
        let browser = Arc::new(Browser::start().await.map_err(|e| e.to_string())?);
        Ok(Self {
            desktop: browser.clone(),
            capture: browser.clone(),
            gate: Arc::new(InputGate::new(browser.clone())),
            pages: Pages::start().await.map_err(|e| e.to_string())?,
            kind: Kind::Chrome(browser),
        })
    }

    #[cfg(windows)]
    pub async fn windows() -> Result<Self, String> {
        use updraft_platform_windows::{WindowsCapture, WindowsDesktop, WindowsInput};
        Ok(Self {
            desktop: Arc::new(WindowsDesktop::new().map_err(|e| e.to_string())?),
            capture: Arc::new(WindowsCapture),
            gate: Arc::new(InputGate::new(Arc::new(WindowsInput))),
            pages: Pages::start().await.map_err(|e| e.to_string())?,
            kind: Kind::Windows,
        })
    }

    #[cfg(not(windows))]
    pub async fn windows() -> Result<Self, String> {
        Err("The real screen can only be used on Windows. Use --screen chrome here.".into())
    }

    /// Opens the page or the program of a task in a clean state.
    pub async fn prepare(&self, task: &Task, run: u32) -> Result<Stage<'_>, String> {
        let name = format!("{}-{run}-{}", task.id, self.pages.next());
        match &self.kind {
            Kind::Chrome(browser) => {
                if task.page.is_empty() {
                    return Err("this task needs --screen windows".into());
                }
                let (browser, url) = (browser.clone(), self.pages.url(&name, &task.page));
                tokio::task::spawn_blocking(move || browser.show(&url))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                Ok(Stage {
                    pages: &self.pages,
                    run: name,
                    folder: None,
                    #[cfg(windows)]
                    _window: None,
                })
            }
            #[cfg(windows)]
            Kind::Windows => self.prepare_windows(task, name).await,
        }
    }

    #[cfg(windows)]
    async fn prepare_windows(&self, task: &Task, run: String) -> Result<Stage<'_>, String> {
        use std::time::{Duration, Instant};

        let before = self.desktop.active_window().ok().map(|w| w.handle);
        let (mut folder, mut window) = (None, None);
        if task.page.is_empty() {
            let dir = tempfile::Builder::new()
                .prefix("updraft-task-")
                .tempdir()
                .map_err(|e| e.to_string())?;
            for (name, text) in &task.files {
                std::fs::write(dir.path().join(name), text).map_err(|e| e.to_string())?;
            }
            let [program, target] = task.open.as_slice() else {
                return Err(format!("{} opens nothing", task.id));
            };
            let path = if target == "." { dir.path().to_owned() } else { dir.path().join(target) };
            std::process::Command::new(program).arg(path).spawn().map_err(|e| e.to_string())?;
            folder = Some(dir);
        } else {
            let url = self.pages.url(&run, &task.page);
            window = Some(crate::browser::AppWindow::open(&url).map_err(|e| e.to_string())?);
        }
        // The new window must be in front and quiet before the clock starts.
        let start = Instant::now();
        let mut quiet = (self.desktop.change_count(), Instant::now());
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let now = self.desktop.change_count();
            if now != quiet.0 {
                quiet = (now, Instant::now());
            }
            let front = self.desktop.active_window().ok().map(|w| w.handle);
            if front.is_some() && front != before && quiet.1.elapsed() > Duration::from_millis(700)
            {
                return Ok(Stage { pages: &self.pages, run, folder, _window: window });
            }
            if start.elapsed() > Duration::from_secs(20) {
                return Err(format!("the window for {} did not come to the front", task.id));
            }
        }
    }

    /// On a real screen the user can always stop the run or take over.
    #[cfg_attr(not(windows), allow(clippy::unnecessary_wraps, clippy::unused_self))]
    pub fn watch(&self, agent: &Agent) -> Result<Option<Box<dyn Send>>, String> {
        #[cfg(windows)]
        if matches!(self.kind, Kind::Windows) {
            let agent = agent.clone();
            let stop = "ctrl+alt+backspace".parse().map_err(|_| "the stop key is not valid")?;
            let watcher = updraft_platform_windows::InputWatcher::start(
                stop,
                Box::new(move |signal| agent.signal(signal)),
            );
            return Ok(Some(Box::new(watcher.map_err(|e| e.to_string())?)));
        }
        let _ = agent;
        Ok(None)
    }

    pub fn anything_held(&self) -> bool {
        match &self.kind {
            Kind::Chrome(browser) => browser.anything_held(),
            // The gate releases what it pressed, and its own tests cover that.
            #[cfg(windows)]
            Kind::Windows => false,
        }
    }
}
