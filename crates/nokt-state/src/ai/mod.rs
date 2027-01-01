//! L4 AI subsystem (`nokt_state::ai`): sessions, proposals, settings, commands, and events.
//!
//! L5 consumes only this module (never `nokt-ai`): all DTOs, enums, commands, and events are
//! defined or re-exported here. Disk I/O, keyring access, network calls and CPU analysis all
//! execute on dedicated background workers; L4 never blocks the UI thread.

pub mod types;
pub use types::*;

pub(crate) mod actions;
mod candidates;
mod confirmation;
pub(crate) mod diff;
pub(crate) mod events;
pub(crate) mod integration;
pub(crate) mod local_grade;
pub(crate) mod local_grade_worker;
mod local_worker;
mod models;
mod peak_cache;
mod plan;
pub(crate) mod prompt_worker;
mod proposal;
pub(crate) mod queues;
mod reference;
mod refinement;
mod semantic;
pub(crate) mod send;
pub(crate) mod session;
pub(crate) mod settings_api;
pub(crate) mod settings_test;
pub(crate) mod settings_util;
pub(crate) mod settings_worker;
pub(crate) mod state;
pub(crate) mod view;
pub(crate) mod worker_util;
pub(crate) use state::AiState;

#[cfg(test)]
mod tests;
