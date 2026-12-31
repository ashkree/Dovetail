//! What the project operations of ADR 0033 share: moving a repo ([`super::relocate`]), merging
//! ([`super::merge_project`]), renaming an id ([`super::rename_id`]), setting the working
//! directory ([`super::working_dir`]) and renaming a repo ([`super::rename_repo`]).
//!
//! Each refuses while an app is open on a project it changes ([`refuse_open`], one wording for
//! the CLI and the app), posts its Activity note from outside the core ([`note`]), and formats
//! carries and task numbers the same way.

use std::collections::BTreeSet;
use std::path::PathBuf;

use dovetail_api::activity::{ActivityItem, ActivityKind};
use dovetail_api::tracking::task::TaskId;

use crate::app::upgrade::answering_sockets;
use crate::paths::Paths;
use crate::projects::ProjectError;
use crate::research::RebuildError;
use crate::session::carry::{CarryError, CarryReport, MemoryCopy};
use crate::storage::{AgentFolder, Db, DbError, MergeError};

/// An app is open on a project the change would touch: it holds that project's sessions.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("close Dovetail first: it is open on project {0}")]
pub struct OpenElsewhere(pub String);

/// Refuses when an app answers on one of `projects`' sockets (`answering_sockets`, as
/// `upgrade` checks), naming the first.
pub fn refuse_open(paths: &Paths, projects: &[&str]) -> Result<(), OpenElsewhere> {
    let open = answering_sockets(&paths.runtime);
    match projects.iter().find(|id| open.contains(&paths.socket(id))) {
        Some(id) => Err(OpenElsewhere((*id).to_owned())),
        None => Ok(()),
    }
}

/// Creates project `id`'s empty `state.db` when it has none (a project never opened).
pub(crate) fn ensure_state(paths: &Paths, id: &str) -> Result<(), DbError> {
    if !paths.state_db(id).is_file() {
        drop(Db::open(paths, Some(id))?);
    }
    Ok(())
}

/// Posts `text` as a Lifecycle Activity note in the project `db` has open, from outside the core
/// (the CLI, before the app starts): a move, a merge, an id rename. Blocking.
pub fn note(db: &Db, text: String) -> Result<(), DbError> {
    let id = db.max_ids().wait()?.activity + 1;
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    db.add_activity(ActivityItem {
        id,
        at_ms,
        agent: None,
        kind: ActivityKind::Lifecycle,
        text,
    })
    .wait()
}

/// The Claude homes `agents` ran under (their own, or the default one for a row without one),
/// each once.
pub(crate) fn claude_homes(agents: &[AgentFolder]) -> Vec<PathBuf> {
    let default = crate::profile::default_dir();
    let homes: BTreeSet<PathBuf> = agents
        .iter()
        .map(|a| a.claude_home.clone().unwrap_or_else(|| default.clone()))
        .collect();
    homes.into_iter().collect()
}

/// The memory files a copy left out because the new memory folder has files of the same name.
pub(crate) fn memory_clash_note(copy: &MemoryCopy) -> String {
    format!(
        "coordinator memory: kept {} in {} (it has its own); not copied from {}",
        copy.clashes
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        copy.to.display(),
        copy.from.display()
    )
}

/// The files a carry left in place because the new folder had files of the same name.
pub(crate) fn clash_note(report: &CarryReport) -> String {
    format!(
        "kept in {} (a file of the same name is in {}): {}",
        report.from.display(),
        report.to.display(),
        report
            .clashes
            .iter()
            .map(|c| c.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Renumbered tasks, one `#old -> #new` each.
pub(crate) fn task_pairs(tasks: &[(TaskId, TaskId)]) -> Vec<String> {
    tasks
        .iter()
        .map(|(old, new)| format!("#{} -> #{}", old.0, new.0))
        .collect()
}

/// Why a project operation (merge, id rename, working directory, repo rename) refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum ProjectOpError {
    /// An app is open on the project.
    #[error(transparent)]
    Open(#[from] OpenElsewhere),
    /// A project cannot be merged into itself.
    #[error("project {0} cannot be merged into itself")]
    SameProject(String),
    /// The new id is not a project id.
    #[error("{0:?} is not a valid project id: use lower case letters, digits and single dashes")]
    InvalidId(String),
    /// The new id is in use or reserved.
    #[error("project id {0} is taken or reserved")]
    Taken(String),
    /// Tangents' id never changes (ADR 0017).
    #[error("{0} is Tangents' reserved id: it cannot be merged or renamed")]
    Reserved(String),
    /// Something is already at a path the rename would move to.
    #[error("{} exists already: move it away first", .0.display())]
    Exists(PathBuf),
    /// The from project's repos cannot join the into project's.
    #[error("{0}")]
    RepoClash(String),
    /// The from project still has worktrees under its data folder, which the merge deletes.
    #[error(
        "project {project} has worktrees under its data folder ({}), which the merge deletes: \
         run `dovetail worktrees migrate --project {project}` first, or remove them with \
         `git worktree remove <path>`",
        .paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
    )]
    LegacyWorktrees {
        /// The project.
        project: String,
        /// The worktrees.
        paths: Vec<PathBuf>,
    },
    /// The into project already holds the from project's rows.
    #[error(
        "project {into} already has agents imported from {from} (ids {from}.…): it looks merged \
         already, so merging again would import everything twice"
    )]
    AlreadyMerged {
        /// The from project.
        from: String,
        /// The into project.
        into: String,
    },
    /// The state merge is committed, then a later step failed; nothing was deleted.
    #[error(
        "the state merge is committed, then {step} failed: {cause}. Nothing was deleted: project \
         {from} is still registered with all its files. Do not run the merge again (it would \
         import everything twice); fix the cause, then do what is left by hand:\n{left}"
    )]
    AfterCommit {
        /// The from project.
        from: String,
        /// The step that failed.
        step: &'static str,
        /// Why.
        #[source]
        cause: Box<AfterCommitCause>,
        /// The steps still to do, one per line.
        left: String,
    },
    /// Finding a project failed.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The registry or a project's database failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// The state merge refused or failed; nothing was written.
    #[error(transparent)]
    Merge(#[from] MergeError),
    /// Reading the merged project's research root failed.
    #[error(transparent)]
    Research(#[from] RebuildError),
    /// Moving the data folder failed, and renaming the registry back failed too.
    #[error(
        "{}: {source}; renaming the registry back failed too ({undo}): the project is registered \
         as {new} with its folder still at the old path",
        .path.display()
    )]
    NotRenamedBack {
        /// The data folder.
        path: PathBuf,
        /// Why it did not move.
        source: std::io::Error,
        /// Why the registry was not renamed back.
        undo: Box<DbError>,
        /// The id the registry has now.
        new: String,
    },
    /// A file or folder could not be read or moved.
    #[error("{}: {source}", .path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
}

/// Why a step after the committed state merge failed ([`ProjectOpError::AfterCommit`]).
#[derive(Debug, thiserror::Error)]
pub enum AfterCommitCause {
    /// Renaming a task-list folder failed.
    #[error(transparent)]
    Carry(#[from] CarryError),
    /// The registry failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// An idea's page could not be copied.
    #[error("an idea's page could not be copied: {0}")]
    Pages(std::io::Error),
}
