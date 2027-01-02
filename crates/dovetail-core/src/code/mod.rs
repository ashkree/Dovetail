//! Code domain: git worktree lifecycle, read-only worktree status inspection, and the one-off
//! worktree migration into `.worktrees/` (ADR 0034).

pub(crate) mod command;
pub mod copies;
mod files;
pub mod fingerprint;
pub mod heavy;
pub mod migrate;
pub mod worktree;
mod worktree_changes;
pub(crate) mod worktree_info;

use std::collections::BTreeMap;

use dovetail_api::agents::agent::AgentId;
use dovetail_api::code::worktree::{WorktreeCommand, WorktreeInfo};

use crate::engine::Core;

/// State owned by the code domain.
#[derive(Default)]
pub(crate) struct CodeState {
    /// The worktree view's data, per slice (M12b, `worktree_info`).
    pub(crate) worktrees: BTreeMap<AgentId, WorktreeInfo>,
}

impl Core {
    pub(crate) fn handle_worktree_command(&mut self, command: WorktreeCommand) {
        match command {
            WorktreeCommand::Remove { agent, confirmed } => {
                self.remove_worktree(&agent, confirmed);
            }
            WorktreeCommand::Refresh => self.refresh_worktrees(),
            WorktreeCommand::LoadChanges { agent } => self.load_changes(agent),
            WorktreeCommand::LoadFile { agent, path } => self.load_file(agent, path),
        }
    }
}
