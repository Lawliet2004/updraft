//! Chooses between the fast and the strong model, and notices when the fast one
//! is stuck.

use updraft_core::config::ModelChoice;
use updraft_providers::ModelInfo;

use crate::snapshot::Snapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Models {
    pub fast: String,
    pub fast_effort: String,
    pub best: String,
    pub best_effort: String,
}

impl Models {
    /// One model for everything.
    pub fn same(slug: &str) -> Self {
        Self {
            fast: slug.to_owned(),
            fast_effort: "low".to_owned(),
            best: slug.to_owned(),
            best_effort: "medium".to_owned(),
        }
    }

    /// Luna and Terra from the account's own list, or what is closest to them.
    pub fn pick(list: &[ModelInfo], choice: &ModelChoice) -> Option<Self> {
        if let ModelChoice::Specific { slug } = choice {
            return Some(Self::same(slug));
        }
        let find = |exact: &str, family: &str| {
            list.iter()
                .find(|m| m.slug == exact)
                .or_else(|| list.iter().find(|m| m.slug.contains(family)))
                .map(|m| m.slug.clone())
        };
        let fast = find("gpt-6-luna", "luna");
        let best = find("gpt-6.1-terra", "terra");
        Some(Self {
            fast: fast.clone().or_else(|| best.clone())?,
            best: best.or(fast)?,
            ..Self::same("")
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub model: String,
    pub effort: String,
    pub tier: u8,
}

/// Hand over after this many steps, because long tasks are the fast model's
/// weak spot.
const FAST_STEPS: u32 = 6;

#[derive(Debug)]
pub struct Router {
    models: Models,
    choice: ModelChoice,
    strong: bool,
    steps: u32,
    failed_checks: u32,
    stale: u32,
    last_batch: Option<(String, u64)>,
}

impl Router {
    pub fn new(models: Models, choice: ModelChoice, goal: &str, first: &Snapshot) -> Self {
        let strong = match choice {
            ModelChoice::Best => true,
            ModelChoice::Automatic => !looks_simple(goal, first),
            ModelChoice::Fast | ModelChoice::Specific { .. } => false,
        };
        Self { models, choice, strong, steps: 0, failed_checks: 0, stale: 0, last_batch: None }
    }

    pub fn pick(&self) -> Pick {
        let m = &self.models;
        let (model, effort, tier) = match (&self.choice, self.strong) {
            (ModelChoice::Specific { slug }, _) => (slug, &m.best_effort, 2),
            (_, true) => (&m.best, &m.best_effort, 2),
            (_, false) => (&m.fast, &m.fast_effort, 1),
        };
        Pick { model: model.clone(), effort: effort.clone(), tier }
    }

    /// Returns the reason if this call changed the model.
    pub fn escalate(&mut self, reason: &str) -> Option<String> {
        // A pinned model stays pinned.
        if self.strong || self.choice != ModelChoice::Automatic {
            return None;
        }
        self.strong = true;
        Some(reason.to_owned())
    }

    /// A batch ran. `fingerprint` describes its actions, `changes` is the
    /// desktop's change counter after it.
    pub fn batch(
        &mut self,
        fingerprint: String,
        changes: u64,
        passed: Option<bool>,
    ) -> Option<String> {
        self.steps += 1;
        self.failed_checks = if passed == Some(false) { self.failed_checks + 1 } else { 0 };
        let repeated = self.last_batch.as_ref() == Some(&(fingerprint.clone(), changes));
        self.last_batch = Some((fingerprint, changes));
        if self.failed_checks >= 2 {
            self.escalate("two checks failed in a row")
        } else if repeated {
            self.escalate("the same action changed nothing")
        } else if self.steps > FAST_STEPS {
            self.escalate("the task needs more than six steps")
        } else {
            None
        }
    }

    pub fn missed_target(&mut self) -> Option<String> {
        self.stale += 1;
        (self.stale >= 2).then(|| self.escalate("no element matched")).flatten()
    }
}

/// One short instruction that names something visible.
fn looks_simple(goal: &str, screen: &Snapshot) -> bool {
    let goal = goal.to_lowercase();
    let words = goal.split_whitespace().count();
    let joined = [" then ", " and ", " after ", ", ", " every ", " all "];
    let parts = 1 + joined.iter().map(|j| goal.matches(j).count()).sum::<usize>();
    words <= 14
        && parts <= 2
        && screen.tree.elements.iter().any(|e| {
            let name = e.name.trim().to_lowercase();
            e.role.is_interactive() && name.chars().count() >= 3 && goal.contains(&name)
        })
}
