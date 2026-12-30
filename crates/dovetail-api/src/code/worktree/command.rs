//! The `worktree` feature's commands.

use crate::agent::AgentId;
use serde::{Deserialize, Serialize};

/// Worktrees: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeCommand {
    /// Remove a slice's worktree.
    Remove {
        /// The slice.
        agent: AgentId,
        /// The user has confirmed losing unpushed work.
        confirmed: bool,
    },
    /// Gather every slice worktree's git and PR state again (sent when the worktree view
    /// opens): `git fetch origin <base>` first, then local git and `gh pr list`. The core
    /// answers with one [`super::WorktreeEvent::Upserted`] per worktree.
    Refresh,
    /// Read what one worker has changed since its branch began (its page's changes). The core
    /// answers the asking screen with [`super::WorktreeEvent::ChangesLoaded`]. Read-only.
    LoadChanges {
        /// An agent with a worktree.
        agent: AgentId,
    },
    /// Read one file of the project as text, for a screen's page. The core answers the asking
    /// screen with [`super::WorktreeEvent::FileLoaded`]. Read-only. Only regular files inside
    /// the project's repos, worktrees, working directory and research folder are read.
    LoadFile {
        /// Who named it: a relative name starts at that agent's folder, then at each repo.
        agent: AgentId,
        /// The name as written: absolute, `~/...` or relative.
        path: String,
    },
}
