//! Renaming a project's repo (plan M6): `dovetail project rename-repo <id> <old> <new>`. CLI
//! only, with Dovetail closed on the project.
//!
//! A repo is stored by id wherever it can be (`agents.repo_id`), so a rename touches only what
//! stores its name. [`plan_rename_repo`] changes nothing (it counts on copies of the databases);
//! [`apply_rename_repo`] then:
//! 1. renames it in the registry (`repos.name`, unique per project); a failure changes nothing;
//! 2. points queued slice starts (`slice_queue.repo`, by name) at the new name;
//! 3. renames its `[repos.<name>]` tables in the recipe, keeping comments;
//! 4. holds a note for the coordinator, whose conversation knows the old name, and posts one
//!    Activity note.
//!
//! Steps 2 to 4 go on past a failure and list it. History (chat, decisions) is never rewritten.

use std::fs;

use crate::paths::Paths;
use crate::projects::{self, Project};
use crate::recipe;
use crate::storage::{Db, Scratch};

use super::project_ops::ProjectOpError;
use super::project_ops::{note, refuse_open};

/// Every change a repo rename makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRenamePlan {
    /// The project as registered.
    pub project: Project,
    /// The repo's name now.
    pub old: String,
    /// Its new name (kebab case, as `:project repo add` makes names).
    pub new: String,
    /// Queued slice starts that name the repo.
    pub queued: usize,
    /// The recipe's table headers renamed, as they will read.
    pub recipe_tables: Vec<String>,
}

/// Works out renaming project `id`'s repo `old` to `new`. Changes nothing.
pub fn plan_rename_repo(
    paths: &Paths,
    id: &str,
    old: &str,
    new: &str,
) -> Result<RepoRenamePlan, ProjectOpError> {
    refuse_open(paths, &[id])?;
    let new = projects::repo_name(new)?;
    let scratch = Scratch::copy(paths, &[id])?;
    let sp = scratch.paths();
    let registry = Db::open(sp, None)?;
    let project = projects::find(&registry, id)?;
    // Done on the copy: the same checks the real rename makes.
    registry
        .rename_repo(id.to_owned(), old.to_owned(), new.clone())
        .wait()?;
    drop(registry);
    let queued = if sp.state_db(id).is_file() {
        Db::open(sp, Some(id))?
            .rename_queued_repo(old.to_owned(), new.clone())
            .wait()?
    } else {
        0
    };
    let recipe_tables = match fs::read_to_string(paths.recipe(id)) {
        Ok(text) => recipe::rename_repo_tables(&text, old, &new)
            .map(|(_, headers)| headers)
            .unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(source) => {
            return Err(ProjectOpError::Io {
                path: paths.recipe(id),
                source,
            });
        }
    };
    Ok(RepoRenamePlan {
        project,
        old: old.to_owned(),
        new,
        queued,
        recipe_tables,
    })
}

impl RepoRenamePlan {
    /// One line per change, in the order [`apply_rename_repo`] makes them (what `--dry-run`
    /// prints).
    pub fn describe(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "1. registry: project {}'s repo {} becomes {} (its id, and so its slices, stay)",
                self.project.id, self.old, self.new
            ),
            format!(
                "2. queued slice starts for repo {}: {} row(s) in state.db",
                self.old, self.queued
            ),
        ];
        if self.recipe_tables.is_empty() {
            lines.push("3. recipe: no [repos.".to_owned() + &self.old + "] table");
        } else {
            lines.push(format!(
                "3. recipe: rename the table headers to {}",
                self.recipe_tables.join(", ")
            ));
        }
        lines.push("4. a note for the coordinator and an Activity note".into());
        lines
    }
}

/// What a repo rename did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRenameDone {
    /// The project as the registry has it now.
    pub project: Project,
    /// Queued slice starts re-pointed.
    pub queued: usize,
    /// Recipe headers renamed.
    pub recipe_tables: usize,
    /// Steps that failed after the registry changed; each can be redone by hand.
    pub problems: Vec<String>,
}

impl RepoRenameDone {
    /// What the CLI prints after the rename.
    pub fn summary(&self, plan: &RepoRenamePlan) -> Vec<String> {
        let mut lines = vec![
            format!(
                "project {}'s repo {} is now {}",
                self.project.id, plan.old, plan.new
            ),
            format!(
                "{} queued slice start(s) and {} recipe table(s) follow it",
                self.queued, self.recipe_tables
            ),
        ];
        lines.extend(self.problems.iter().map(|p| format!("problem: {p}")));
        lines
    }
}

/// Makes the changes [`plan_rename_repo`] listed. Blocking.
pub fn apply_rename_repo(
    paths: &Paths,
    plan: &RepoRenamePlan,
) -> Result<RepoRenameDone, ProjectOpError> {
    let id = plan.project.id.clone();
    refuse_open(paths, &[&id])?;
    let registry = Db::open(paths, None)?;
    let project = registry
        .rename_repo(id.clone(), plan.old.clone(), plan.new.clone())
        .wait()?;
    drop(registry);
    let mut problems = Vec::new();
    let mut queued = 0;
    let db = if paths.state_db(&id).is_file() {
        match Db::open(paths, Some(&id)) {
            Ok(db) => Some(db),
            Err(e) => {
                problems.push(format!("state.db: {e}"));
                None
            }
        }
    } else {
        None
    };
    if let Some(db) = &db {
        match db
            .rename_queued_repo(plan.old.clone(), plan.new.clone())
            .wait()
        {
            Ok(n) => queued = n,
            Err(e) => problems.push(format!("queued slice starts: {e}")),
        }
    }
    let mut recipe_tables = 0;
    let file = paths.recipe(&id);
    match fs::read_to_string(&file) {
        Ok(text) => {
            if let Some((renamed, headers)) =
                recipe::rename_repo_tables(&text, &plan.old, &plan.new)
            {
                match fs::write(&file, renamed) {
                    Ok(()) => recipe_tables = headers.len(),
                    Err(e) => problems.push(format!("writing {}: {e}", file.display())),
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => problems.push(format!(
            "reading {}: {e}; rename its [repos.{}] tables by hand",
            file.display(),
            plan.old
        )),
    }
    if let Some(db) = &db {
        let text = format!("repo {} renamed to {}", plan.old, plan.new);
        let held = format!(
            "Dovetail: the repo `{}` is now named `{}`. Use the new name for `repo` when you \
             start a slice.",
            plan.old, plan.new
        );
        if let Err(e) = db.add_note(held).wait() {
            problems.push(format!("the coordinator note: {e}"));
        }
        if let Err(e) = note(db, text) {
            problems.push(format!("the Activity note: {e}"));
        }
    }
    Ok(RepoRenameDone {
        project,
        queued,
        recipe_tables,
        problems,
    })
}
