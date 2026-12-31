//! Renaming a project's id (ADR 0033 points 5 and 6, plan M5): `dovetail project rename-id <id>
//! <new> [--name <display name>]`. CLI only, with Dovetail closed on the project.
//!
//! [`plan_rename`] changes nothing (it reads copies of the databases). [`apply_rename`] then:
//! 1. renames the id in the registry, in one transaction; a failure changes nothing;
//! 2. moves the data folder (`state.db`, legacy worktrees, the coordinator's `home/`); if that
//!    fails the registry is renamed back;
//! 3. moves the recipe (setting `name`, rewriting paths into the old data folder) and the setup
//!    state;
//! 4. repairs legacy worktrees that moved with the data folder and re-points their symlinks;
//! 5. carries Claude Code's per-folder state for every folder that named the old id, and
//!    re-points the stored paths;
//! 6. renames the task lists (`dovetail-<id>-…`) in `state.db` and their `tasks/` folders.
//!
//! Steps 3 to 6 go on past a failure and list it: each can be redone by hand. History is never
//! rewritten; one Activity note records the rename.

use std::fs;
use std::path::{Path, PathBuf};

use crate::code::worktree;
use crate::paths::Paths;
use crate::projects::{self, Project};
use crate::recipe;
use crate::session::carry::{self, CarryReport, rebase};
use crate::sessions::task_list_prefix;
use crate::storage::{AgentFolder, Db, Scratch};

use super::project_ops::ProjectOpError;
use super::project_ops::{clash_note, claude_homes, note, refuse_open};
use dovetail_api::agents::agent::AgentKind;
use dovetail_api::agents::tangent::TANGENTS_PROJECT;
use dovetail_api::model::DriverKind;

/// A legacy worktree that moves with the data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedWorktree {
    /// Its repo's main checkout, where `git worktree repair` runs.
    pub main: PathBuf,
    /// Where it is now.
    pub from: PathBuf,
    /// Where it will be.
    pub to: PathBuf,
}

/// One folder whose Claude Code state follows the rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CwdCarry {
    /// The Claude home.
    pub home: PathBuf,
    /// The folder before.
    pub from: PathBuf,
    /// The folder after.
    pub to: PathBuf,
}

/// Every change an id rename makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlan {
    /// The project as registered.
    pub project: Project,
    /// Its new id.
    pub new_id: String,
    /// Its new display name, if given.
    pub name: Option<String>,
    /// Files and folders moved, `(old, new)`, the data folder first.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// The recipe keys whose paths change (they named the old data folder).
    pub recipe_keys: Vec<String>,
    /// Legacy worktrees moving with the data folder.
    pub worktrees: Vec<MovedWorktree>,
    /// Folders whose Claude Code state is carried.
    pub carries: Vec<CwdCarry>,
    /// The task-list prefix, old and new.
    pub lists: (String, String),
    /// Rows in `state.db` with a task list under the old prefix.
    pub list_rows: usize,
    /// Claude Code task-list folders renamed, `(old, new)`.
    pub list_folders: Vec<(PathBuf, PathBuf)>,
}

/// Whether `id` can be a project id: what `projects::slug` makes of a folder name.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && projects::slug(id) == id
}

/// Works out renaming project `id` to `new`. Changes nothing.
pub fn plan_rename(
    paths: &Paths,
    id: &str,
    new: &str,
    name: Option<&str>,
) -> Result<RenamePlan, ProjectOpError> {
    if id == TANGENTS_PROJECT {
        return Err(ProjectOpError::Reserved(id.to_owned()));
    }
    if !valid_id(new) {
        return Err(ProjectOpError::InvalidId(new.to_owned()));
    }
    refuse_open(paths, &[id, new])?;
    let scratch = Scratch::copy(paths, &[id])?;
    let sp = scratch.paths();
    let registry = Db::open(sp, None)?;
    let project = projects::find(&registry, id)?;
    if new == TANGENTS_PROJECT || registry.get_project(new.to_owned()).wait()?.is_some() {
        return Err(ProjectOpError::Taken(new.to_owned()));
    }
    drop(registry);

    let (old_dir, new_dir) = (paths.project_dir(id), paths.project_dir(new));
    let mut moves = Vec::new();
    for (from, to) in [
        (old_dir.clone(), new_dir.clone()),
        (paths.recipe(id), paths.recipe(new)),
        (paths.pipeline(Some(id)), paths.pipeline(Some(new))),
        (paths.setup_root(id), paths.setup_root(new)),
    ] {
        if fs::symlink_metadata(&to).is_ok() {
            return Err(ProjectOpError::Exists(to));
        }
        if fs::symlink_metadata(&from).is_ok() {
            moves.push((from, to));
        }
    }
    let recipe_keys = match fs::read_to_string(paths.recipe(id)) {
        Ok(text) => recipe::rewrite_paths(&text, &old_dir, &new_dir)
            .map(|(_, keys)| keys)
            .unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(source) => {
            return Err(ProjectOpError::Io {
                path: paths.recipe(id),
                source,
            });
        }
    };

    let agents = if sp.state_db(id).is_file() {
        Db::open(sp, Some(id))?.agent_folders().wait()?
    } else {
        Vec::new()
    };
    let lists = (task_list_prefix(id), task_list_prefix(new));
    let list_rows = if sp.state_db(id).is_file() {
        // Counted by doing it on the copy.
        Db::open(sp, Some(id))?
            .rename_task_lists(lists.0.clone(), lists.1.clone())
            .wait()?
    } else {
        0
    };
    let mut worktrees = Vec::new();
    for a in &agents {
        let Some(wt) = &a.worktree else { continue };
        let Some(to) = rebase(wt, &old_dir, &new_dir) else {
            continue;
        };
        if !wt.join(".git").exists() || worktrees.iter().any(|w: &MovedWorktree| w.from == *wt) {
            continue;
        }
        if let Ok(main) = worktree::main_checkout(wt) {
            worktrees.push(MovedWorktree {
                main,
                from: wt.clone(),
                to,
            });
        }
    }
    let carries = cwd_carries(paths, &project, &agents, &old_dir, &new_dir);
    let homes = claude_homes(&agents);
    let list_ids: Vec<(String, String)> = agents
        .iter()
        .filter_map(|a| a.task_list.clone())
        .filter_map(|old| {
            let rest = old.strip_prefix(&lists.0)?;
            Some((old.clone(), format!("{}{rest}", lists.1)))
        })
        .collect();
    let mut list_folders = carry::task_list_folders(&homes, &list_ids);
    list_folders.dedup();
    Ok(RenamePlan {
        project,
        new_id: new.to_owned(),
        name: name.map(str::to_owned),
        moves,
        recipe_keys,
        worktrees,
        carries,
        lists,
        list_rows,
        list_folders,
    })
}

/// The folders under the old data folder that sessions ran in, each with the Claude homes of
/// the agents that ran there: the coordinator's `home/` (and other sessions without a worktree,
/// when the project has no working directory) and legacy worktrees. Both the stored form and
/// the canonical one are carried when they differ, as Claude may file a session under either.
fn cwd_carries(
    paths: &Paths,
    project: &Project,
    agents: &[AgentFolder],
    old_dir: &Path,
    new_dir: &Path,
) -> Vec<CwdCarry> {
    let default = crate::profile::default_dir();
    let home_folder = project.home(paths);
    let canonical_old = old_dir.canonicalize().ok().filter(|c| c != old_dir);
    let mut out: Vec<CwdCarry> = Vec::new();
    for a in agents {
        if a.driver != DriverKind::Claude || matches!(a.kind, AgentKind::Subagent { .. }) {
            continue;
        }
        let cwd = a.worktree.clone().unwrap_or_else(|| home_folder.clone());
        let Some(to) = rebase(&cwd, old_dir, new_dir) else {
            continue;
        };
        let home = a.claude_home.clone().unwrap_or_else(|| default.clone());
        let mut pairs = vec![(cwd.clone(), to)];
        if let Some(c_old) = &canonical_old
            && let Ok(c_cwd) = cwd.canonicalize()
            && let Some(c_to) = c_old
                .parent()
                .and_then(|parent| rebase(&c_cwd, c_old, &parent.join(new_dir.file_name()?)))
        {
            pairs.push((c_cwd, c_to));
        }
        for (from, to) in pairs {
            let carry = CwdCarry {
                home: home.clone(),
                from,
                to,
            };
            if !out.contains(&carry) {
                out.push(carry);
            }
        }
    }
    out
}

impl RenamePlan {
    /// One line per change, in the order [`apply_rename`] makes them (what `--dry-run` prints).
    pub fn describe(&self) -> Vec<String> {
        let (id, new) = (&self.project.id, &self.new_id);
        let mut lines = vec![format!(
            "1. registry: project {id} becomes {new}{} (its repos come along)",
            match &self.name {
                Some(name) => format!(", named {name:?}"),
                None => String::new(),
            }
        )];
        lines.push("2-3. move:".into());
        for (from, to) in &self.moves {
            lines.push(format!("  {} -> {}", from.display(), to.display()));
        }
        let has_recipe = self
            .moves
            .iter()
            .any(|(f, _)| f.extension().is_some_and(|e| e == "toml"));
        if let Some(name) = self.name.as_ref().filter(|_| has_recipe) {
            lines.push(format!("  set name = {name:?} in the recipe"));
        }
        if !self.recipe_keys.is_empty() {
            lines.push(format!(
                "  rewrite {} in the recipe (they named the old data folder)",
                self.recipe_keys.join(", ")
            ));
        }
        lines.push("4. legacy worktrees under the data folder:".into());
        if self.worktrees.is_empty() {
            lines.push("  none".into());
        }
        for wt in &self.worktrees {
            lines.push(format!(
                "  git worktree repair {} (from {}); re-point its recorded symlinks",
                wt.to.display(),
                wt.main.display()
            ));
        }
        lines.push("5. carry Claude Code state of folders that named the old id:".into());
        if self.carries.is_empty() {
            lines.push("  none".into());
        }
        for c in &self.carries {
            lines.push(format!(
                "  in {}: {} -> {}",
                c.home.display(),
                c.from.display(),
                c.to.display()
            ));
        }
        lines.push(format!(
            "  rewrite stored paths {} -> {}",
            self.moves
                .first()
                .map_or_else(String::new, |(f, _)| f.display().to_string()),
            self.moves
                .first()
                .map_or_else(String::new, |(_, t)| t.display().to_string()),
        ));
        lines.push(format!(
            "6. task lists {}… -> {}…: {} row(s) in state.db",
            self.lists.0, self.lists.1, self.list_rows
        ));
        for (from, to) in &self.list_folders {
            lines.push(format!("  rename {} -> {}", from.display(), to.display()));
        }
        lines
    }
}

/// What an id rename did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameDone {
    /// The project as the registry has it now.
    pub project: Project,
    /// Worktrees repaired.
    pub repaired: usize,
    /// Symlinks re-pointed.
    pub relinked: usize,
    /// Claude state carried.
    pub carried: Vec<CarryReport>,
    /// Task-list rows renamed.
    pub list_rows: usize,
    /// Task-list folders carried.
    pub list_folders: Vec<CarryReport>,
    /// Steps that failed; each can be redone by hand.
    pub problems: Vec<String>,
}

impl RenameDone {
    /// What to print after a rename.
    pub fn summary(&self, plan: &RenamePlan) -> Vec<String> {
        let mut lines = vec![format!(
            "project {} is now {} ({})",
            plan.project.id, self.project.id, self.project.name
        )];
        lines.push(format!(
            "{} worktree(s) repaired, {} symlink(s) re-pointed, Claude Code state carried for {} \
             folder(s), {} task-list row(s) and {} folder(s) renamed",
            self.repaired,
            self.relinked,
            self.carried
                .iter()
                .filter(|c| c.folder != carry::FolderCarry::Absent)
                .count(),
            self.list_rows,
            self.list_folders
                .iter()
                .filter(|c| c.folder != carry::FolderCarry::Absent)
                .count()
        ));
        for p in &self.problems {
            lines.push(format!("problem: {p}"));
        }
        lines
    }
}

/// Carries out `plan` (see the module doc for the order and what a failure leaves).
pub fn apply_rename(paths: &Paths, plan: &RenamePlan) -> Result<RenameDone, ProjectOpError> {
    let (id, new) = (plan.project.id.as_str(), plan.new_id.as_str());
    refuse_open(paths, &[id, new])?;
    let registry = Db::open(paths, None)?;
    let project = registry
        .rename_project_id(id.to_owned(), new.to_owned(), plan.name.clone())
        .wait()?;
    let (old_dir, new_dir) = (paths.project_dir(id), paths.project_dir(new));
    if old_dir.exists()
        && let Err(source) = fs::rename(&old_dir, &new_dir)
    {
        let undo = registry
            .rename_project_id(
                new.to_owned(),
                id.to_owned(),
                Some(plan.project.name.clone()),
            )
            .wait();
        return Err(match undo {
            Ok(_) => ProjectOpError::Io {
                path: old_dir,
                source,
            },
            Err(undo) => ProjectOpError::NotRenamedBack {
                path: old_dir,
                source,
                undo: Box::new(undo),
                new: new.to_owned(),
            },
        });
    }
    drop(registry);
    let mut problems = Vec::new();
    let moved = |from: &Path, to: &Path, problems: &mut Vec<String>| {
        if fs::symlink_metadata(from).is_ok()
            && let Err(e) = fs::rename(from, to)
        {
            problems.push(format!(
                "{} was not moved to {} ({e}); move it by hand",
                from.display(),
                to.display()
            ));
        }
    };
    moved(&paths.recipe(id), &paths.recipe(new), &mut problems);
    let (from, to) = (paths.pipeline(Some(id)), paths.pipeline(Some(new)));
    moved(&from, &to, &mut problems);
    moved(&paths.setup_root(id), &paths.setup_root(new), &mut problems);
    if let Err(e) = edit_recipe(&paths.recipe(new), &old_dir, &new_dir, plan.name.as_deref()) {
        problems.push(format!("the recipe was not updated: {e}"));
    }

    let mut repaired = 0;
    let mut relinked = 0;
    for wt in &plan.worktrees {
        match worktree::repair(&wt.main, std::slice::from_ref(&wt.to)) {
            Ok(()) => repaired += 1,
            Err(e) => problems.push(format!(
                "repairing {} ({e}): run `git worktree repair {}` in {}",
                wt.to.display(),
                wt.to.display(),
                wt.main.display()
            )),
        }
        let Some(name) = wt.to.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        match worktree::repoint_links(paths, new, name, &wt.to, &old_dir, &new_dir) {
            Ok(n) => relinked += n,
            Err(e) => problems.push(format!(
                "re-pointing the symlinks in {}: {e}",
                wt.to.display()
            )),
        }
    }

    let mut carried = Vec::new();
    for c in &plan.carries {
        match carry::carry_claude_state(&c.home, &c.from, &c.to) {
            Ok(report) => {
                if !report.clashes.is_empty() {
                    problems.push(format!("Claude Code files {}", clash_note(&report)));
                }
                carried.push(report);
            }
            Err(e) => problems.push(format!(
                "carrying Claude Code state of {}: {e}",
                c.from.display()
            )),
        }
    }

    let mut list_rows = 0;
    match Db::open(paths, Some(new)) {
        Ok(db) => {
            if let Err(e) = db
                .rewrite_agent_paths(old_dir.clone(), new_dir.clone(), carried.clone())
                .wait()
            {
                problems.push(format!("updating the agents' stored paths: {e}"));
            }
            match db
                .rename_task_lists(plan.lists.0.clone(), plan.lists.1.clone())
                .wait()
            {
                Ok(n) => list_rows = n,
                Err(e) => problems.push(format!("renaming the task lists in state.db: {e}")),
            }
            let text = format!(
                "project id renamed from {id} to {new}: older paths in this history name {}",
                old_dir.display()
            );
            if let Err(e) = note(&db, text) {
                problems.push(format!("the rename's Activity note was not posted: {e}"));
            }
        }
        Err(e) => problems.push(format!(
            "{new}'s database did not open ({e}): stored paths and task lists still name {id}"
        )),
    }

    let mut list_folders = Vec::new();
    for (from, to) in &plan.list_folders {
        match carry::carry_folder(from, to) {
            Ok(report) => {
                if !report.clashes.is_empty() {
                    problems.push(format!("task-list files {}", clash_note(&report)));
                }
                list_folders.push(report);
            }
            Err(e) => problems.push(format!("renaming {}: {e}", from.display())),
        }
    }
    Ok(RenameDone {
        project,
        repaired,
        relinked,
        carried,
        list_rows,
        list_folders,
        problems,
    })
}

/// Sets `name` and re-points paths into the old data folder in the recipe at `file`, if any.
fn edit_recipe(
    file: &Path,
    old: &Path,
    new: &Path,
    name: Option<&str>,
) -> Result<(), ProjectOpError> {
    let io = |source| ProjectOpError::Io {
        path: file.to_owned(),
        source,
    };
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(e)),
    };
    let mut out = recipe::rewrite_paths(&text, old, new).map_or_else(|| text.clone(), |(t, _)| t);
    if let Some(name) = name {
        out = recipe::set_name_text(&out, name);
    }
    if out != text {
        fs::write(file, out).map_err(io)?;
    }
    Ok(())
}
