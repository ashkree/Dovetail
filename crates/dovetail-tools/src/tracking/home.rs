//! Tools of the `home` suite: read-only project inspection and confirmed open/create actions
//! for the persistent Home greeter session (task #48).

use dovetail_api::tracking::project::ProjectKind;
use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, text};

/// Tools in the `home` suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeTool {
    /// `home_list_projects`: list registered non-Tangents projects with paths and counts.
    ListProjects(ListProjects),
    /// `home_project_summary`: read-only summary of one project's efforts, Now/Next tasks and Needs you.
    ProjectSummary(ProjectSummary),
    /// `home_open_project`: open a registered project (auto-switches without prompt; confirms with prompt).
    OpenProject(OpenProject),
    /// `home_create_project`: propose creating a new project (always asks for user confirmation).
    CreateProject(CreateProject),
}

impl HomeTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            HomeTool::ListProjects(_) => "home_list_projects",
            HomeTool::ProjectSummary(_) => "home_project_summary",
            HomeTool::OpenProject(_) => "home_open_project",
            HomeTool::CreateProject(_) => "home_create_project",
        }
    }

    pub(crate) fn validate(&self, _role: Role) -> Result<(), ToolError> {
        match self {
            HomeTool::ListProjects(_) => Ok(()),
            HomeTool::ProjectSummary(s) => text("project", &s.project),
            HomeTool::OpenProject(o) => text("id", &o.id),
            HomeTool::CreateProject(c) => {
                text("name", &c.name)?;
                if let Some(path) = &c.path {
                    text("path", path)?;
                }
                Ok(())
            }
        }
    }
}

/// `home_list_projects`: lists all registered non-Tangents projects. Takes no required arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListProjects {}

/// `home_project_summary`: read-only summary of one registered project's `state.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    /// Registered project id (or display name).
    pub project: String,
}

/// `home_open_project`: opens a registered project, optionally forwarding an initial prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenProject {
    /// Registered project id.
    pub id: String,
    /// Optional initial prompt to send to the project's coordinator after user confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// `home_create_project`: proposes creating a new project (always gated by user confirmation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProject {
    /// Display name for the new project.
    pub name: String,
    /// `code` or `research`.
    pub kind: ProjectKind,
    /// Optional repository or working folder path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}
