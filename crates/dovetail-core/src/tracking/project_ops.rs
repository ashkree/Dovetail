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
use crate::session::carry::CarryReport;
use crate::storage::{AgentFolder, Db, DbError};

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
