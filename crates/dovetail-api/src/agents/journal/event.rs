//! Coordinator handoff events.

use crate::journal::JournalState;
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, or an answer, in the feature `journal`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalEvent {
    /// Coordinator handoff state changed: `:handoff` or a driver switch started waiting for the
    /// outgoing coordinator's reply, or finished (ADR 0032 §4).
    Changed(JournalState),
}
