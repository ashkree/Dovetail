//! The `project` feature's commands.

use crate::project::{ProjectId, RepoId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Projects: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectCommand {
    /// Switch to another registered project (B24): the core answers with
    /// [`super::ProjectEvent::Opening`] and quits, ending this project's sessions, and the binary starts
    /// again on the other one.
    Open {
        /// The project.
        id: ProjectId,
        /// Optional initial prompt forwarded across `exec()` to auto-send once the project opens.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Create and register a research project named `name` (`:project new <name> --research`).
    /// It has no repo; its folder is made under Dovetail's state folder. The core answers with a
    /// fresh snapshot, whose `projects` lists it.
    NewResearch {
        /// Display name; the id is its slug.
        name: String,
    },
    /// Create a project (ADR 0021): a name, an optional account, an optional working directory
    /// (ADR 0031) and an optional first repo. Answered with [`super::ProjectEvent::Upserted`].
    /// Home and the core both take it.
    Create {
        /// Display name; the id is its slug, numbered when taken.
        name: String,
        /// A profile name from `config.toml`; `None` for the default Claude home.
        #[serde(default)]
        account: Option<String>,
        /// Optional custom working directory (ADR 0031); `None` uses Dovetail's internal `home/`.
        #[serde(default)]
        working_dir: Option<PathBuf>,
        /// A folder inside a git repo, added as its first repo.
        #[serde(default)]
        repo: Option<PathBuf>,
    },
    /// Rename a project. Its id, and so its folders, stay.
    Rename {
        /// The project.
        id: ProjectId,
        /// The new display name.
        name: String,
    },
    /// Set the Claude account a project's sessions run under; `None` goes back to the recipe's
    /// `profile`, else the default. Running sessions keep theirs until they next start.
    SetAccount {
        /// The project.
        id: ProjectId,
        /// A profile name from `config.toml`.
        account: Option<String>,
    },
    /// Set or clear a project's local working directory (ADR 0031). `None` resets to Dovetail's
    /// internal `home/` folder.
    SetWorkingDir {
        /// The project.
        id: ProjectId,
        /// The new working directory, or `None` to clear.
        path: Option<PathBuf>,
    },
    /// Add a repo to a project, by a path inside it. The open project's coordinator gets it at
    /// its next start, at once when it is idle.
    AddRepo {
        /// The project.
        project: ProjectId,
        /// A folder inside the repo.
        path: PathBuf,
        /// What agents call it; `None` for the slug of the folder's name.
        #[serde(default)]
        name: Option<String>,
    },
    /// Remove a repo from a project. Refused while a slice works in it. Nothing on disk changes.
    RemoveRepo {
        /// The project.
        project: ProjectId,
        /// The repo.
        repo: RepoId,
    },
    /// Re-point a repo whose folder the user moved (ADR 0033 point 1). The core checks that `to`
    /// is the same repo and that its old path no longer holds it, refuses while the coordinator
    /// or one of the repo's agents has a turn running, then updates the registry, repairs the
    /// worktrees and rewrites recipe paths. Dovetail never moves the folder itself. Answered with
    /// [`super::ProjectEvent::Upserted`] and [`super::ProjectEvent::Moved`].
    MoveRepo {
        /// The project.
        project: ProjectId,
        /// The repo's name; `None` when the project has one repo.
        #[serde(default)]
        repo: Option<String>,
        /// Where the repo is now, as typed (`~` is expanded).
        to: PathBuf,
        /// Move a repo with nothing to compare (no commits, no remote) all the same.
        #[serde(default)]
        force: bool,
    },
    /// Accept [`super::ProjectEvent::LooksMoved`]: re-point `repo` of the registered, not open
    /// project `project` to `to` (the folder this app is open on), as [`Self::MoveRepo`] does
    /// for the open one, then switch into the project as [`Self::Open`] does. Valid only while
    /// the app is on an unregistered folder. Refused while another Dovetail has the project
    /// open. Answered with [`super::ProjectEvent::Opening`].
    AdoptMoved {
        /// The project.
        project: ProjectId,
        /// The repo's name.
        repo: String,
        /// Where the repo is now.
        to: PathBuf,
    },
    /// Remove the symlink left at a moved repo's old path ([`super::ProjectEvent::Moved`]'s
    /// `old_link`). Refused unless `path` is a symlink that resolves to `to`, the moved repo's
    /// new path (the event's `to`); a real folder, or a link to anything else, is never touched.
    RemoveOldLink {
        /// The symlink.
        path: PathBuf,
        /// The moved repo's new path.
        to: PathBuf,
    },
    /// Register a folder as a project. Answered with [`super::ProjectEvent::Upserted`].
    Register {
        /// The folder, or one inside the repo. Empty: the open folder, or on Home the one the app
        /// was started in.
        path: PathBuf,
    },
    /// Uncomment `profile = "<profile>"` in the starter recipe [`super::ProjectEvent::RecipeStarted`] named
    /// (task #31). Fails when the line is gone (the file was edited) or config.toml lacks it.
    SetRecipeProfile {
        /// The open project.
        project: ProjectId,
        /// A profile name from `config.toml`.
        profile: String,
    },
}
