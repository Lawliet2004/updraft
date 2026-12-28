//! The agent: sees, decides, acts, checks.

pub mod action;
mod approval;
mod control;
mod exec;
mod history;
pub mod local;
pub mod parser;
mod router;
mod runner;
pub mod snapshot;
mod view;

pub use control::{Agent, Config, Deps};
pub use exec::{ExecError, Executor, holds};
pub use router::{Models, Pick, Router};
