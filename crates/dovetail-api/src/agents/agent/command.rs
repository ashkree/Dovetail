//! The `agent` feature's commands.

use crate::agent::{AgentId, PermissionMode};
use serde::{Deserialize, Serialize};

/// Agents: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentCommand {
    /// Stop an agent's current turn.
    Interrupt {
        /// The agent.
        agent: AgentId,
    },
    /// Move a session to its next permission mode.
    CyclePermissionMode {
        /// The session.
        agent: AgentId,
    },
    /// Put a session in a permission mode, whichever it is in now.
    SetPermissionMode {
        /// The session.
        agent: AgentId,
        /// The mode.
        mode: PermissionMode,
    },
    /// End a slice session or side chat.
    CloseSlice {
        /// The slice or side chat.
        agent: AgentId,
    },
    /// Open a side chat with `question` as its first prompt (ADR 0011).
    NewSideChat {
        /// The first prompt.
        question: String,
    },
}
