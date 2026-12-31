//! The `effort` feature's events.

use crate::effort::{Effort, Trying};
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, or an answer, in the feature `effort`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
// As `AgentEvent`: boxing the whole effort would change the signature for every caller.
#[allow(clippy::large_enum_variant)]
pub enum EffortEvent {
    /// An effort was created or changed: its fields, its "where was I" card or its criteria.
    /// It carries the whole effort. Efforts are never removed.
    Upserted(Effort),
    /// What is being tried now, and whether the project's recipe can start anything to try.
    Trying {
        /// The build, and how far that is; `None` when nothing is.
        now: Option<Trying>,
        /// The recipe names a `try` command.
        can: bool,
    },
}
