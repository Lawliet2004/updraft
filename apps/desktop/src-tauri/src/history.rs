//! What the agent did, for the user to look back at. Holds only labels without
//! typed text. The request, the answers and everything from the screen stay out.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use updraft_core::{ActionId, Event, EventKind, Outcome, Status, TaskId, config::write_atomic};

const KEEP: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds.
    pub ended_at: u64,
    pub status: Status,
    pub steps: Vec<Step>,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub label: String,
    pub outcome: Option<Outcome>,
    pub ms: u32,
}

pub struct History {
    path: PathBuf,
    entries: Mutex<Vec<Entry>>,
}

impl History {
    pub fn open(path: &Path) -> Self {
        let entries = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!("the history file is damaged and will be replaced: {e}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self { path: path.to_owned(), entries: Mutex::new(entries) }
    }

    pub fn list(&self) -> Vec<Entry> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner).iter().rev().cloned().collect()
    }

    pub fn add(&self, entry: Entry) -> io::Result<()> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.push(entry);
        let extra = entries.len().saturating_sub(KEEP);
        entries.drain(..extra);
        write_atomic(&self.path, &serde_json::to_vec(&*entries)?)
    }

    pub fn clear(&self) -> io::Result<()> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner).clear();
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Collects the events of one task into an entry.
#[derive(Default)]
pub struct Recorder {
    task: Option<TaskId>,
    steps: Vec<(ActionId, Step)>,
    models: Vec<String>,
}

impl Recorder {
    pub fn push(&mut self, event: &Event) -> Option<Entry> {
        if event.task.is_some() && self.task != event.task {
            *self = Self { task: event.task, ..Self::default() };
        }
        match &event.kind {
            EventKind::ActionPlanned { id, private_label, .. } => {
                let step = Step { label: private_label.clone(), outcome: None, ms: 0 };
                self.steps.push((id.clone(), step));
            }
            EventKind::ActionEnded { id, outcome, ms } => {
                if let Some((_, step)) = self.steps.iter_mut().find(|(known, _)| known == id) {
                    // Reasons can quote names from the screen.
                    step.outcome = Some(match outcome {
                        Outcome::Failed { .. } => Outcome::Failed { reason: String::new() },
                        other => other.clone(),
                    });
                    step.ms = *ms;
                }
            }
            EventKind::ModelRequest { model, .. } if !self.models.contains(model) => {
                self.models.push(model.clone());
            }
            EventKind::TaskEnded { status, .. } => {
                let done = std::mem::take(self);
                return Some(Entry {
                    ended_at: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs()),
                    status: *status,
                    steps: done.steps.into_iter().map(|(_, step)| step).collect(),
                    models: done.models,
                });
            }
            _ => {}
        }
        None
    }
}
