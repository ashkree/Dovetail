//! Coordinator handoff state (`:handoff`, `:fresh`, and driver-switch handoffs; ADR 0032 §4).

mod apply;
mod command;
mod event;
pub(crate) use apply::apply;
pub use command::JournalCommand;
pub use event::JournalEvent;

use serde::{Deserialize, Serialize};

/// Where an in-flight coordinator handoff stands (ADR 0032 §4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalState {
    /// `:handoff` (or a driver switch with handoff) is waiting for the outgoing coordinator's
    /// handoff reply.
    pub closing: bool,
}
