//! Tools of the `project` suite: project registration.

use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::ToolError;

/// Tools in the `project` suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTool {
    /// `project_add` (ADR 0005).
    AddProject(AddProject),
}

impl ProjectTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            ProjectTool::AddProject(_) => "project_add",
        }
    }

    pub(crate) fn validate(&self, _role: Role) -> Result<(), ToolError> {
        match self {
            ProjectTool::AddProject(_) => Ok(()),
        }
    }
}

/// The first word of a `tasks_archive` answer that did not fail.
pub mod archive_result {
    /// The slice is gone: session stopped, worktree and branch removed, its place freed.
    pub const ARCHIVED: &str = "archived";
    /// The worktree has uncommitted or unpushed work: the user is asked before it goes.
    pub const WAITING_FOR_USER: &str = "waiting_for_user";
}

/// `project_add`: register the folder the coordinator runs in as a Dovetail project (ADR 0005).
/// Takes no arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddProject {}
