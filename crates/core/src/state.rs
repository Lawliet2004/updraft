//! The one state machine that decides what the app is doing. Every transition
//! is listed in [`next`]; anything else is an error.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Acting,
    Verifying,
    WaitingForApp,
    NeedsApproval,
    UserControl,
    Paused,
    Finished,
    Failed,
}

impl State {
    pub const ALL: [State; 11] = [
        Self::Idle,
        Self::Listening,
        Self::Thinking,
        Self::Acting,
        Self::Verifying,
        Self::WaitingForApp,
        Self::NeedsApproval,
        Self::UserControl,
        Self::Paused,
        Self::Finished,
        Self::Failed,
    ];

    /// The agent is working and could still send input.
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Thinking | Self::Acting | Self::Verifying | Self::WaitingForApp)
    }

    /// The only state in which synthetic input may leave the app.
    pub const fn may_send_input(self) -> bool {
        matches!(self, Self::Acting)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// The user opened the bar.
    Open,
    /// The user submitted text, or an utterance ended.
    Submit,
    /// The first action is ready to run.
    ActionReady,
    /// Every action in the batch was sent.
    BatchEnded,
    /// The result was checked, whether it held or not. The model goes next.
    Checked,
    /// The app under control is still loading.
    AppBusy,
    AppSettled,
    ApprovalNeeded,
    /// The user approved, or edited and approved.
    Approved,
    /// The user refused. The model is told, and may try something else.
    Refused,
    /// Real mouse or keyboard input from the user.
    UserInput,
    /// The user explicitly handed control back.
    Resume,
    /// A limit, a question or an error that needs the user.
    Pause,
    Succeed,
    Fail,
    Dismiss,
    Stop,
}

impl Trigger {
    pub const ALL: [Trigger; 17] = [
        Self::Open,
        Self::Submit,
        Self::ActionReady,
        Self::BatchEnded,
        Self::Checked,
        Self::AppBusy,
        Self::AppSettled,
        Self::ApprovalNeeded,
        Self::Approved,
        Self::Refused,
        Self::UserInput,
        Self::Resume,
        Self::Pause,
        Self::Succeed,
        Self::Fail,
        Self::Dismiss,
        Self::Stop,
    ];
}

/// The full transition table. `None` means the trigger makes no sense here.
pub const fn next(state: State, trigger: Trigger) -> Option<State> {
    use State as S;
    use Trigger as T;
    Some(match (state, trigger) {
        // Stop works from everywhere, and always lands in the same place.
        (_, T::Stop) => S::Idle,

        (S::Idle | S::Finished | S::Failed, T::Open) => S::Listening,
        (S::Idle | S::Listening | S::Finished | S::Failed, T::Submit) => S::Thinking,
        (S::Listening | S::Finished | S::Failed, T::Dismiss) => S::Idle,

        // Steering: a new instruction during a task returns to thinking.
        (S::Thinking | S::Acting | S::Verifying | S::WaitingForApp | S::Paused, T::Submit) => {
            S::Thinking
        }

        (S::Thinking, T::ActionReady) => S::Acting,
        (S::Thinking | S::Acting, T::ApprovalNeeded) => S::NeedsApproval,
        (S::NeedsApproval, T::Approved) => S::Acting,
        (S::NeedsApproval, T::Refused) => S::Thinking,

        (S::Acting, T::BatchEnded) => S::Verifying,
        (S::Acting | S::Verifying, T::AppBusy) => S::WaitingForApp,
        (S::WaitingForApp, T::AppSettled) => S::Verifying,
        // `Acting -> Thinking` covers a batch dropped because a target went stale.
        (S::Acting | S::Verifying | S::WaitingForApp, T::Checked) => S::Thinking,

        // Not while an approval is open: the user needs the mouse to answer it,
        // and no input can be sent in that state anyway.
        (S::Thinking | S::Acting | S::Verifying | S::WaitingForApp, T::UserInput) => S::UserControl,
        // A new instruction is as explicit as pressing "continue".
        (S::UserControl, T::Submit) | (S::UserControl | S::Paused, T::Resume) => S::Thinking,

        (
            S::Thinking
            | S::Acting
            | S::Verifying
            | S::WaitingForApp
            | S::NeedsApproval
            | S::UserControl,
            T::Pause,
        ) => S::Paused,

        (S::Thinking | S::Acting | S::Verifying | S::WaitingForApp, T::Succeed) => S::Finished,
        (
            S::Thinking
            | S::Acting
            | S::Verifying
            | S::WaitingForApp
            | S::NeedsApproval
            | S::UserControl
            | S::Paused,
            T::Fail,
        ) => S::Failed,

        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{trigger:?} is not valid while {state:?}")]
pub struct InvalidTransition {
    pub state: State,
    pub trigger: Trigger,
}

#[derive(Debug, Clone)]
pub struct StateMachine {
    state: State,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self { state: State::Idle }
    }
}

impl StateMachine {
    pub fn state(&self) -> State {
        self.state
    }

    /// Applies a trigger and returns `(from, to)`. On error nothing changes.
    pub fn apply(&mut self, trigger: Trigger) -> Result<(State, State), InvalidTransition> {
        let from = self.state;
        let to = next(from, trigger).ok_or(InvalidTransition { state: from, trigger })?;
        self.state = to;
        Ok((from, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use State as S;
    use Trigger as T;

    /// Written out by hand, separately from `next`, so a change to either one
    /// has to be made on purpose in both.
    const VALID: &[(S, T, S)] = &[
        (S::Idle, T::Open, S::Listening),
        (S::Idle, T::Submit, S::Thinking),
        (S::Listening, T::Submit, S::Thinking),
        (S::Listening, T::Dismiss, S::Idle),
        (S::Thinking, T::Submit, S::Thinking),
        (S::Thinking, T::ActionReady, S::Acting),
        (S::Thinking, T::ApprovalNeeded, S::NeedsApproval),
        (S::Thinking, T::UserInput, S::UserControl),
        (S::Thinking, T::Pause, S::Paused),
        (S::Thinking, T::Succeed, S::Finished),
        (S::Thinking, T::Fail, S::Failed),
        (S::Acting, T::Submit, S::Thinking),
        (S::Acting, T::BatchEnded, S::Verifying),
        (S::Acting, T::Checked, S::Thinking),
        (S::Acting, T::AppBusy, S::WaitingForApp),
        (S::Acting, T::ApprovalNeeded, S::NeedsApproval),
        (S::Acting, T::UserInput, S::UserControl),
        (S::Acting, T::Pause, S::Paused),
        (S::Acting, T::Succeed, S::Finished),
        (S::Acting, T::Fail, S::Failed),
        (S::Verifying, T::Submit, S::Thinking),
        (S::Verifying, T::Checked, S::Thinking),
        (S::Verifying, T::AppBusy, S::WaitingForApp),
        (S::Verifying, T::UserInput, S::UserControl),
        (S::Verifying, T::Pause, S::Paused),
        (S::Verifying, T::Succeed, S::Finished),
        (S::Verifying, T::Fail, S::Failed),
        (S::WaitingForApp, T::Submit, S::Thinking),
        (S::WaitingForApp, T::AppSettled, S::Verifying),
        (S::WaitingForApp, T::Checked, S::Thinking),
        (S::WaitingForApp, T::UserInput, S::UserControl),
        (S::WaitingForApp, T::Pause, S::Paused),
        (S::WaitingForApp, T::Succeed, S::Finished),
        (S::WaitingForApp, T::Fail, S::Failed),
        (S::NeedsApproval, T::Approved, S::Acting),
        (S::NeedsApproval, T::Refused, S::Thinking),
        (S::NeedsApproval, T::Pause, S::Paused),
        (S::NeedsApproval, T::Fail, S::Failed),
        (S::UserControl, T::Resume, S::Thinking),
        (S::UserControl, T::Submit, S::Thinking),
        (S::UserControl, T::Pause, S::Paused),
        (S::UserControl, T::Fail, S::Failed),
        (S::Paused, T::Submit, S::Thinking),
        (S::Paused, T::Resume, S::Thinking),
        (S::Paused, T::Fail, S::Failed),
        (S::Finished, T::Open, S::Listening),
        (S::Finished, T::Submit, S::Thinking),
        (S::Finished, T::Dismiss, S::Idle),
        (S::Failed, T::Open, S::Listening),
        (S::Failed, T::Submit, S::Thinking),
        (S::Failed, T::Dismiss, S::Idle),
    ];

    #[test]
    fn every_pair_matches_the_table() {
        for state in S::ALL {
            for trigger in T::ALL {
                let want = if trigger == T::Stop {
                    Some(S::Idle)
                } else {
                    VALID.iter().find(|(s, t, _)| (*s, *t) == (state, trigger)).map(|v| v.2)
                };
                assert_eq!(next(state, trigger), want, "{state:?} + {trigger:?}");
            }
        }
    }

    #[test]
    fn only_an_explicit_choice_leaves_user_control_for_work() {
        for trigger in T::ALL {
            if next(S::UserControl, trigger).is_some_and(S::is_running) {
                assert!(matches!(trigger, T::Resume | T::Submit));
            }
        }
    }

    #[test]
    fn invalid_triggers_change_nothing() {
        let mut m = StateMachine::default();
        assert!(m.apply(T::BatchEnded).is_err());
        assert_eq!(m.state(), S::Idle);
    }
}
