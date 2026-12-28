//! The controls the user has over a running task. Everything here can be called
//! from any thread, including the system's input hook.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tokio::{
    runtime::Handle,
    sync::{oneshot, watch},
};
use tokio_util::sync::CancellationToken;
use updraft_core::{
    ApprovalId, Decision, EventBus, EventKind, State, StateMachine, StopSource, TaskId, Trigger,
    config::{ActionSpeed, Limits, ModelChoice},
};
use updraft_platform::{Capture, Desktop, InputGate, Permit, Signal};
use updraft_policy::Policy;
use updraft_providers::{Feature, ModelProvider};

use crate::{Models, local, local::LocalCommand, runner::Runner};

/// After the user hands control back, their hand is still on the mouse.
pub(crate) const HAND_BACK: Duration = Duration::from_millis(400);

#[derive(Clone)]
pub struct Deps {
    pub desktop: Arc<dyn Desktop>,
    pub capture: Arc<dyn Capture>,
    pub gate: Arc<InputGate>,
    pub provider: Arc<dyn ModelProvider>,
    pub bus: EventBus,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub models: Models,
    pub choice: ModelChoice,
    pub speed: ActionSpeed,
    pub limits: Limits,
    pub custom_instructions: String,
    pub policy: Policy,
}

#[derive(Clone)]
pub struct Agent {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) struct Shared {
    pub deps: Deps,
    pub config: Config,
    live: Mutex<Live>,
    state: watch::Sender<State>,
    /// Shortcuts and the input watcher call from threads of their own.
    runtime: Handle,
}

#[derive(Default)]
struct Live {
    machine: StateMachine,
    task: Option<(TaskId, CancellationToken)>,
    /// Cancels the model request and the batch that are running now.
    step: CancellationToken,
    /// What the user said since the last request.
    said: Vec<String>,
    /// The server took a correction. Its old answer must be ignored until the
    /// new one starts.
    steering: bool,
    /// The current answer has already begun to call a tool.
    tool_started: bool,
    approval: Option<(ApprovalId, oneshot::Sender<Decision>)>,
}

/// The step is over because the user did something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Interrupted;

impl Agent {
    /// Must be called on a Tokio runtime. All other methods work on any thread.
    pub fn new(deps: Deps, config: Config) -> Self {
        deps.gate.close();
        Self {
            shared: Arc::new(Shared {
                deps,
                config,
                live: Mutex::default(),
                state: watch::Sender::new(State::Idle),
                runtime: Handle::current(),
            }),
        }
    }

    pub fn state(&self) -> State {
        *self.shared.state.borrow()
    }

    pub fn watch(&self) -> watch::Receiver<State> {
        self.shared.state.subscribe()
    }

    /// A finished instruction, typed or spoken. Starts a task, answers a
    /// question or corrects the task that is running.
    pub fn submit(&self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        match local::parse(text) {
            Some(LocalCommand::Stop) => return self.stop(StopSource::Command),
            Some(LocalCommand::Resume) if self.state() != State::Idle => return self.resume(),
            _ => {}
        }
        let shared = &self.shared;
        let mut live = shared.lock();
        match live.machine.state() {
            State::Idle | State::Listening | State::Finished | State::Failed => {
                let (id, token) = (TaskId::new(), CancellationToken::new());
                live.task = Some((id, token.clone()));
                live.said.clear();
                live.steering = false;
                if shared.apply(&mut live, Trigger::Submit).is_ok() {
                    let runner = Runner::new(shared.clone(), id, token, text.to_owned());
                    shared.runtime.spawn(runner.run());
                }
            }
            // The answer to the card is on the card. Remember this for later.
            State::NeedsApproval => live.said.push(text.to_owned()),
            State::UserControl => {
                live.said.push(text.to_owned());
                self.hand_back(Trigger::Submit);
            }
            State::Paused => {
                live.said.push(text.to_owned());
                let _ = shared.apply(&mut live, Trigger::Submit);
            }
            State::Thinking | State::Acting | State::Verifying | State::WaitingForApp => {
                live.said.push(text.to_owned());
                let can_steer = live.machine.state() == State::Thinking
                    && !live.tool_started
                    && shared.deps.provider.capabilities().has(Feature::Steering);
                if can_steer {
                    live.steering = true;
                    let steer = shared.clone().steer(text.to_owned(), live.step.clone());
                    shared.runtime.spawn(steer);
                } else {
                    live.step.cancel();
                    let _ = shared.apply(&mut live, Trigger::Submit);
                }
            }
        }
    }

    /// Called from the input hook.
    pub fn signal(&self, signal: Signal) {
        match signal {
            Signal::StopEscTwice => self.stop(StopSource::EscTwice),
            Signal::StopKey => self.stop(StopSource::GlobalKey),
            Signal::TookOver => self.take_over(),
        }
    }

    /// When this returns, no more input is sent and nothing is held down.
    pub fn stop(&self, by: StopSource) {
        let start = Instant::now();
        // First, before waiting for any other lock.
        self.shared.deps.gate.close();
        let mut live = self.shared.lock();
        if live.machine.state() == State::Idle {
            return;
        }
        // Changing the state closes the gate again, in case it was opened
        // between the two lines above.
        let task = live.task.take();
        live.step.cancel();
        live.approval = None;
        live.said.clear();
        if let Some((_, token)) = &task {
            token.cancel();
        }
        let _ = self.shared.apply(&mut live, Trigger::Stop);
        let ms_to_halt = millis(start);
        self.shared.deps.bus.publish(task.map(|t| t.0), EventKind::Stopped { by, ms_to_halt });
    }

    fn take_over(&self) {
        let mut live = self.shared.lock();
        // Only a running agent can be interrupted. While an approval is open
        // nothing can be sent, and the user needs the mouse to answer.
        if !live.machine.state().is_running() {
            return;
        }
        live.step.cancel();
        if self.shared.apply(&mut live, Trigger::UserInput).is_ok() {
            self.shared.deps.bus.publish(live.task_id(), EventKind::UserTookOver);
        }
    }

    /// The user began to correct something. Nothing more happens until it is
    /// clear what they want.
    pub fn hold(&self) {
        let mut live = self.shared.lock();
        if live.machine.state().is_running() {
            live.step.cancel();
            let _ = self.shared.apply(&mut live, Trigger::Pause);
        }
    }

    /// Only ever called because the user asked for it.
    pub fn resume(&self) {
        let mut live = self.shared.lock();
        match live.machine.state() {
            State::UserControl => self.hand_back(Trigger::Resume),
            State::Paused => {
                let _ = self.shared.apply(&mut live, Trigger::Resume);
            }
            _ => {}
        }
    }

    fn hand_back(&self, trigger: Trigger) {
        let shared = self.shared.clone();
        self.shared.runtime.spawn(async move {
            tokio::time::sleep(HAND_BACK).await;
            // Fails if the user pressed Stop in the meantime, as it should.
            let mut live = shared.lock();
            if live.machine.state() == State::UserControl {
                let _ = shared.apply(&mut live, trigger);
            }
        });
    }

    pub fn decide(&self, id: ApprovalId, decision: Decision) {
        let mut live = self.shared.lock();
        if live.approval.as_ref().is_some_and(|(open, _)| *open == id)
            && let Some((_, answer)) = live.approval.take()
        {
            let _ = answer.send(decision);
        }
    }

    /// Opens the bar for a new instruction.
    pub fn open(&self) {
        let _ = self.shared.apply(&mut self.shared.lock(), Trigger::Open);
    }

    pub fn dismiss(&self) {
        let _ = self.shared.apply(&mut self.shared.lock(), Trigger::Dismiss);
    }
}

impl Live {
    fn task_id(&self) -> Option<TaskId> {
        self.task.as_ref().map(|t| t.0)
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The only place where the state changes. The gate is open in exactly one
    /// state, and this keeps it that way.
    fn apply(&self, live: &mut Live, trigger: Trigger) -> Result<(), Interrupted> {
        let (from, to) = live.machine.apply(trigger).map_err(|_| Interrupted)?;
        if to.may_send_input() {
            self.deps.gate.open();
        } else {
            self.deps.gate.close();
        }
        // Before the event, so that whoever reacts to it sees the new state.
        self.state.send_replace(to);
        if from != to {
            self.deps.bus.publish(live.task_id(), EventKind::StateChanged { from, to });
        }
        Ok(())
    }

    /// For the runner. Fails when the user got there first, or when this task
    /// is not the current one any more.
    pub fn advance(&self, task: TaskId, trigger: Trigger) -> Result<(), Interrupted> {
        let mut live = self.lock();
        if live.task_id() != Some(task) {
            return Err(Interrupted);
        }
        self.apply(&mut live, trigger)
    }

    /// After a batch, whatever became of it. Does nothing if already thinking.
    pub fn think_again(&self, task: TaskId) -> Result<(), Interrupted> {
        let mut live = self.lock();
        if live.task_id() != Some(task) {
            return Err(Interrupted);
        }
        match live.machine.state() {
            State::Thinking => Ok(()),
            _ => self.apply(&mut live, Trigger::Checked),
        }
    }

    /// Permission to send input for the next action. None after the user did or
    /// said something, even if they gave the control back in the meantime.
    pub fn permit(&self, task: TaskId) -> Result<Permit, Interrupted> {
        let mut live = self.lock();
        if live.task_id() != Some(task) || live.steering || live.step.is_cancelled() {
            return Err(Interrupted);
        }
        match live.machine.state() {
            State::Acting => {}
            State::Thinking => self.apply(&mut live, Trigger::ActionReady)?,
            _ => return Err(Interrupted),
        }
        Ok(self.deps.gate.open())
    }

    /// Starts a new step. Returns its token and what the user said meanwhile.
    pub fn begin_step(
        &self,
        task: TaskId,
        parent: &CancellationToken,
    ) -> Result<(CancellationToken, Vec<String>), Interrupted> {
        let mut live = self.lock();
        if live.task_id() != Some(task) || live.machine.state() != State::Thinking {
            return Err(Interrupted);
        }
        live.step = parent.child_token();
        live.steering = false;
        live.tool_started = false;
        Ok((live.step.clone(), std::mem::take(&mut live.said)))
    }

    /// The same for a simple command, which needs no model.
    pub fn begin_local_step(
        &self,
        task: TaskId,
        parent: &CancellationToken,
    ) -> Result<CancellationToken, Interrupted> {
        let mut live = self.lock();
        let ready = live.task_id() == Some(task) && live.machine.state() == State::Thinking;
        if !ready || !live.said.is_empty() {
            return Err(Interrupted);
        }
        live.step = parent.child_token();
        live.steering = false;
        Ok(live.step.clone())
    }

    /// What the user said last, if it needs no model.
    pub fn new_command(&self) -> Option<(String, Vec<crate::action::Action>)> {
        let mut live = self.lock();
        let Some(LocalCommand::Run(actions)) = local::parse(live.said.last()?) else {
            return None;
        };
        let text = live.said.pop()?;
        live.said.clear();
        Some((text, actions))
    }

    pub fn take_said(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().said)
    }

    /// True if this event belongs to an answer that the user has corrected.
    pub fn is_outdated(&self, starts_answer: bool, starts_tool: bool) -> bool {
        let mut live = self.lock();
        if live.steering && starts_answer {
            live.steering = false;
            return false;
        }
        live.tool_started |= starts_tool && !live.steering;
        live.steering
    }

    async fn steer(self: Arc<Self>, text: String, step: CancellationToken) {
        if let Err(e) = self.deps.provider.steer(&text).await {
            tracing::debug!("steering not possible, starting the step again: {e}");
            // The text is still in `said`, so the next request has it.
            step.cancel();
        }
    }

    /// Opens an approval. The answer never comes if the task stops.
    pub fn ask(
        &self,
        task: TaskId,
        id: ApprovalId,
    ) -> Result<oneshot::Receiver<Decision>, Interrupted> {
        let mut live = self.lock();
        if live.task_id() != Some(task) {
            return Err(Interrupted);
        }
        self.apply(&mut live, Trigger::ApprovalNeeded)?;
        let (tx, rx) = oneshot::channel();
        live.approval = Some((id, tx));
        Ok(rx)
    }

    pub fn end_task(&self, task: TaskId, trigger: Trigger) {
        let mut live = self.lock();
        if live.task_id() == Some(task) {
            let _ = self.apply(&mut live, trigger);
            live.task = None;
        }
    }

    pub fn state(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }
}

pub(crate) fn millis(since: Instant) -> u32 {
    u32::try_from(since.elapsed().as_millis()).unwrap_or(u32::MAX)
}
