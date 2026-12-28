use serde::{Deserialize, Serialize};

use crate::{ActionId, ApprovalId, Rect, SnapshotId, State, TaskId};

/// One thing that really happened. The overlay, the logs and the evals all read
/// this same stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub task: Option<TaskId>,
    /// Milliseconds since the bus was created, from a monotonic clock.
    pub at_ms: u64,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    StateChanged {
        from: State,
        to: State,
    },
    TranscriptPartial {
        text: String,
    },
    TranscriptFinal {
        text: String,
    },
    SnapshotTaken {
        id: SnapshotId,
        elements: u32,
        image: bool,
        ms: u32,
    },
    ModelRequest {
        model: String,
        tier: u8,
        billing: BillingPath,
        image: bool,
    },
    ModelFirstToken {
        ms: u32,
    },
    ModelUsage {
        model: String,
        input: u64,
        cached: u64,
        output: u64,
    },
    Say {
        text: String,
    },
    ActionPlanned {
        id: ActionId,
        /// `click`, `type` and so on. Picks the icon.
        op: String,
        /// Made by the app from the real action.
        label: String,
        /// The same, without typed text. The only version that may be stored.
        private_label: String,
        target: Option<Rect>,
    },
    ActionStarted {
        id: ActionId,
    },
    ActionEnded {
        id: ActionId,
        outcome: Outcome,
        ms: u32,
    },
    /// The app looked at the screen after a batch. `passed` is `None` when there
    /// was nothing it could check.
    Checked {
        actions: Vec<ActionId>,
        passed: Option<bool>,
        expected: String,
    },
    WaitingForApp {
        app: String,
    },
    /// The bar lies on something that the agent wants to use. It has to move.
    BarInTheWay {
        area: Rect,
    },
    /// The user asked to be shown something. Input is not sent for these.
    Annotated {
        id: ActionId,
        shape: String,
        /// The marked element, so that the mark can follow it.
        element: Option<String>,
        area: Rect,
        text: Option<String>,
    },
    AnnotationsCleared,
    ApprovalAsked {
        request: ApprovalRequest,
    },
    ApprovalAnswered {
        id: ApprovalId,
        decision: Decision,
    },
    QuestionAsked {
        question: String,
        options: Vec<String>,
    },
    Escalated {
        reason: String,
    },
    UserTookOver,
    Stopped {
        by: StopSource,
        ms_to_halt: u32,
    },
    Notice {
        text: String,
        /// A button that helps with this, if there is one.
        help: Option<Help>,
    },
    TaskEnded {
        status: Status,
        summary: String,
        evidence: String,
    },
}

impl EventKind {
    /// Urgent events skip the per-frame batching on the way to the UI.
    pub fn is_urgent(&self) -> bool {
        matches!(self, Self::Stopped { .. } | Self::ApprovalAsked { .. } | Self::UserTookOver)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Help {
    ManageUsage,
    SignIn,
    Settings,
}

/// Who pays for a request. Shown to the user, and never changed without a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingPath {
    ChatGptPlan,
    ApiKey,
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    /// Input was sent and the local check passed.
    Done,
    /// Input was sent. Nothing has been checked yet, or no check was possible.
    Sent,
    Failed {
        reason: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Done,
    PartlyDone,
    CouldNotDo,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopSource {
    EscTwice,
    GlobalKey,
    Button,
    Voice,
    /// The user typed or said "stop".
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    /// Written by the app from the real action, never by the model.
    pub title: String,
    pub reason: String,
    pub app: String,
    /// Exact details: recipient, full text, file names, item and total.
    pub details: Vec<(String, String)>,
    /// Set when the user may change the text before approving.
    pub editable_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case")]
pub enum Decision {
    Approve,
    /// Approve, but with this text instead.
    Edit {
        text: String,
    },
    Cancel,
}
