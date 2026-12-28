//! Shared types, the event bus, the task state machine and configuration.
//!
//! Nothing in this crate talks to the operating system or the network.

pub mod bus;
pub mod config;
pub mod event;
pub mod geometry;
pub mod ids;
pub mod paths;
pub mod state;

pub use bus::{EventBus, EventReceiver};
pub use event::{
    ApprovalRequest, BillingPath, Decision, Event, EventKind, Help, Outcome, Status, StopSource,
};
pub use geometry::{Point, Rect};
pub use ids::{ActionId, ApprovalId, ElementId, SnapshotId, TaskId};
pub use state::{InvalidTransition, State, StateMachine, Trigger};
