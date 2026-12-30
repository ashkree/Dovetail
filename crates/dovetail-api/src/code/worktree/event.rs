//! The `worktree` feature's events.

use crate::agent::AgentId;
use crate::worktree::{ChangesError, WorktreeDiff, WorktreeInfo};
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, or an answer, in the feature `worktree`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeEvent {
    /// A slice's worktree state was gathered afresh. A worktree's entry goes with its agent
    /// ([`crate::agent::AgentEvent::Removed`]).
    Upserted(WorktreeInfo),
    /// The answer to [`super::WorktreeCommand::LoadChanges`], for the screen that asked. Not
    /// part of the snapshot.
    ChangesLoaded {
        /// The agent asked about.
        agent: AgentId,
        /// Its changes, or why they could not be read.
        changes: Result<WorktreeDiff, ChangesError>,
    },
}
