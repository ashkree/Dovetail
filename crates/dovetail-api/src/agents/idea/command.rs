//! The `idea` feature's commands.

use super::IdeaId;
use serde::{Deserialize, Serialize};

/// Ideas: what the UI asks the core to do. Talking about one is an ordinary prompt to
/// [`super::idea_agent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeaCommand {
    /// Start an idea.
    Start {
        /// The user's first words about it.
        text: String,
    },
    /// Read its page again: the user may have changed the file.
    Look {
        /// The idea.
        idea: IdeaId,
    },
    /// Send its page to the coordinator, to be shaped into a plan.
    Send {
        /// The idea.
        idea: IdeaId,
    },
    /// Close it. Its page stays on disk.
    Close {
        /// The idea.
        idea: IdeaId,
    },
}
