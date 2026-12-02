//! Coordinator handoff and fresh-session commands.

use crate::agent::AgentId;
use serde::{Deserialize, Serialize};

/// Coordinator handoff and fresh-session commands: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalCommand {
    /// Start a fresh coordinator with a handoff (`:handoff`, ADR 0032 §4): ask the coordinator
    /// for a concise handoff, save it internally as ephemeral state, and start a new coordinator
    /// session seeded with it and the open tasks. Refused with an error while a turn runs. The
    /// previous session stays resumable through a Needs-you item.
    Handoff,
    /// `:fresh`: a new coordinator session with no handoff and no seed message. Refused while a
    /// turn runs. The previous session stays resumable through the same Needs-you item.
    FreshSession,
    /// `:handoff` on a specific session (used for opt-in effort leads, ADR 0035).
    HandoffAgent {
        /// The session to hand off (coordinator or effort lead).
        agent: AgentId,
    },
    /// `:fresh` on a specific session (used for opt-in effort leads, ADR 0035).
    FreshAgent {
        /// The session to restart fresh (coordinator or effort lead).
        agent: AgentId,
    },
}
