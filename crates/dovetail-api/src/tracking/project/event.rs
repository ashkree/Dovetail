//! The `project` feature's events.

use crate::project::{CrossProjectNeedsYou, ProjectId, ProjectKind, ProjectSummary};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A change to the client's snapshot, or an answer, in the feature `project`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectEvent {
    /// The user picked another project (B24): the core is quitting so the binary can start on
    /// `id`, and the UI quits too, without asking. Changes nothing in the snapshot.
    ///
    /// A joined screen gets it when the user asked Home's agent there: the core stays, and the
    /// screen opens `id` itself.
    Opening {
        /// The project to open next.
        id: ProjectId,
    },
    /// A project was created or changed: renamed, its account set, a repo added or removed
    /// (ADR 0021). Replaces it in `projects`, or adds it; replaces `project` too when it is the
    /// open one.
    Upserted(ProjectSummary),
    /// A repo was re-pointed to where the user moved it ([`super::ProjectCommand::MoveRepo`]). The
    /// project itself arrives in [`ProjectEvent::Upserted`]; this changes nothing in the snapshot.
    Moved {
        /// The project.
        project: ProjectId,
        /// The repo's name.
        repo: String,
        /// Its old path.
        from: PathBuf,
        /// Its new path.
        to: PathBuf,
        /// What was done, in one line (worktrees repaired, links re-pointed, recipe keys).
        summary: String,
        /// The old path, when it is a symlink to the new one: the UI offers to remove it with
        /// [`super::ProjectCommand::RemoveOldLink`].
        old_link: Option<PathBuf>,
    },
    /// The folder this app opened on looks like a registered repo that was moved: it shares a
    /// root commit or remote with it, and the repo's old path no longer holds it. The UI asks
    /// and answers with [`super::ProjectCommand::AdoptMoved`]. Changes nothing in the snapshot.
    LooksMoved {
        /// The project the repo belongs to.
        project: ProjectId,
        /// Its display name.
        project_name: String,
        /// The repo's name.
        repo: String,
        /// Where the registry has it.
        old_path: PathBuf,
        /// The folder this app is open on.
        path: PathBuf,
    },
    /// [`super::ProjectCommand::Register`] wrote a starter recipe for the project, which had none
    /// (task #31). The UI offers `profiles` (config.toml's, empty for none) and answers with
    /// [`super::ProjectCommand::SetRecipeProfile`]. Changes nothing in the snapshot.
    RecipeStarted {
        /// The project just added.
        project: ProjectId,
        /// Its display name.
        name: String,
        /// The recipe file written.
        path: PathBuf,
        /// The profile names in `config.toml`, sorted.
        profiles: Vec<String>,
    },
    /// Refreshed cross-project Needs you list scanned read-only for Home. Replaces
    /// `Snapshot::cross_project_needs_you`.
    CrossProjectNeedsYou(Vec<CrossProjectNeedsYou>),
    /// The Home agent asked to open a registered project with an initial prompt; the UI confirms
    /// with the user before sending [`super::ProjectCommand::Open`]. Changes nothing in the
    /// snapshot.
    ConfirmOpen {
        /// The project to open.
        id: ProjectId,
        /// Its display name.
        name: String,
        /// Initial prompt to forward once opened.
        prompt: String,
    },
    /// The Home agent asked to create a new project; the UI confirms with the user before sending
    /// [`super::ProjectCommand::Create`]. Changes nothing in the snapshot.
    ConfirmCreate {
        /// Display name for the new project.
        name: String,
        /// Code or research project.
        kind: ProjectKind,
        /// Optional repo or working folder path.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
}
