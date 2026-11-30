//! Setting a project's working directory from the shell (ADR 0031, plan M6): `dovetail project
//! set-dir <id> <path>` and `--clear`. The same checks as `:project dir` in the app
//! ([`ProjectOp::SetWorkingDir`](super::project_admin::ProjectOp)), with Dovetail closed on the
//! project.
//!
//! [`plan_working_dir`] changes nothing. [`apply_working_dir`] then:
//! 1. creates the folder when missing, adds `.dovetail/` to its `.git/info/exclude` (when it is
//!    in a git repo) and sets it in the registry (`prepare_working_dir`, uniqueness enforced);
//! 2. rebuilds the research files into the new research root (the old files stay);
//! 3. when the coordinator has run, gives it a new session and holds the seed the app sends at a
//!    working-directory restart (handoff and open tasks): with the app closed, the coordinator
//!    starts fresh in the new folder at its next start;
//! 4. copies the coordinator's Claude Code memory to its new folder (never overwriting; the old
//!    memory stays with its old session);
//! 5. posts one Activity note.

use std::path::{Path, PathBuf};

use dovetail_api::agents::agent::AgentId;

use crate::agents::journal::{read_handoff, today, working_dir_seed};
use crate::engine::COORDINATOR;
use crate::paths::Paths;
use crate::project_admin::{expand_home, prepare_working_dir};
use crate::projects::{self, Project, ProjectError};
use crate::research::{RebuildError, Rebuilt, rebuild_files, root_of};
use crate::session::carry;
use crate::storage::{Db, DbError, Scratch};

use super::project_ops::ProjectOpError;
use super::project_ops::{ensure_state, memory_clash_note, note, refuse_open};

/// Every change setting (or clearing) a working directory makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingDirPlan {
    /// The project as registered.
    pub project: Project,
    /// The new working directory (`~` expanded, canonical when it exists); `None` clears it.
    pub to: Option<PathBuf>,
    /// The folder does not exist yet and will be created.
    pub create: bool,
    /// The coordinator's folder.
    pub home: Change,
    /// The research root.
    pub research: Change,
    /// The transcript of the coordinator's last session, when it has run in a folder that
    /// changes: that session is replaced by a fresh, seeded one. A coordinator that never ran
    /// has nothing to carry and simply starts in the new folder.
    pub coordinator: Option<PathBuf>,
    /// The coordinator's Claude Code memory, when it has some in the folder it leaves.
    pub memory: Option<MemoryMove>,
}

/// The coordinator's Claude Code memory, copied from its old folder's to its new folder's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryMove {
    /// The Claude home it ran under.
    pub claude_home: PathBuf,
    /// The memory folder it has now.
    pub from: PathBuf,
    /// The memory folder for its new folder.
    pub to: PathBuf,
    /// Files in [`Self::from`].
    pub notes: usize,
}

/// A folder before and after the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Before.
    pub old: PathBuf,
    /// After.
    pub new: PathBuf,
}

/// Works out setting project `id`'s working directory to `to` (`None`: clear it). Changes
/// nothing.
pub fn plan_working_dir(
    paths: &Paths,
    id: &str,
    to: Option<&Path>,
) -> Result<WorkingDirPlan, ProjectOpError> {
    refuse_open(paths, &[id])?;
    let scratch = Scratch::copy(paths, &[id])?;
    let sp = scratch.paths();
    let registry = Db::open(sp, None)?;
    let project = projects::find(&registry, id)?;
    let (to, create) = match to {
        None => (None, false),
        Some(path) => {
            let trimmed = path.to_str().map_or(path, |s| Path::new(s.trim()));
            if trimmed.as_os_str().is_empty() {
                return Err(ProjectError::EmptyWorkingDir.into());
            }
            let expanded = expand_home(trimmed);
            let create = !expanded.exists();
            let dir = if create {
                expanded
            } else {
                let canonical = expanded
                    .canonicalize()
                    .map_err(|source| ProjectOpError::Io {
                        path: expanded.clone(),
                        source,
                    })?;
                if !canonical.is_dir() {
                    return Err(ProjectOpError::Io {
                        path: canonical,
                        source: std::io::Error::new(
                            std::io::ErrorKind::NotADirectory,
                            "not a directory",
                        ),
                    });
                }
                canonical
            };
            (Some(dir), create)
        }
    };
    if let Some(dir) = &to
        && let Some(owner) = registry
            .list_projects()
            .wait()?
            .into_iter()
            .find(|p| p.id != id && p.working_dir.as_ref() == Some(dir))
    {
        return Err(ProjectOpError::Db(DbError::Refused(format!(
            "{} is already the working directory of project {}",
            dir.display(),
            owner.id
        ))));
    }
    drop(registry);
    let mut after = project.clone();
    after.working_dir.clone_from(&to);
    let home = Change {
        old: project.home(paths),
        new: after.home(paths),
    };
    let research = Change {
        old: root_of(paths, &project).map_err(RebuildError::from)?,
        new: root_of(paths, &after).map_err(RebuildError::from)?,
    };
    let row = if sp.state_db(id).is_file() && home.old != home.new {
        Db::open(sp, Some(id))?
            .load_agents()
            .wait()?
            .into_iter()
            .find(|r| r.agent.id.0 == COORDINATOR)
    } else {
        None
    };
    let memory = row.as_ref().and_then(|r| {
        let claude_home = r
            .claude_home
            .clone()
            .unwrap_or_else(crate::profile::default_dir);
        let from = carry::memory_folder(&claude_home, &home.old);
        let notes = carry::count_files(&from);
        (notes > 0).then(|| MemoryMove {
            to: carry::memory_folder(&claude_home, &home.new),
            claude_home,
            from,
            notes,
        })
    });
    let coordinator = row.and_then(|r| r.transcript_path);
    Ok(WorkingDirPlan {
        project,
        to,
        create,
        home,
        research,
        coordinator,
        memory,
    })
}

impl WorkingDirPlan {
    /// One line per change, in the order [`apply_working_dir`] makes them (what `--dry-run`
    /// prints).
    pub fn describe(&self) -> Vec<String> {
        let id = &self.project.id;
        let shown =
            |p: Option<&PathBuf>| p.map_or_else(|| "none".into(), |p| p.display().to_string());
        let mut lines = vec![format!(
            "1. registry: project {id}'s working directory {} -> {}",
            shown(self.project.working_dir.as_ref()),
            shown(self.to.as_ref())
        )];
        if let Some(dir) = &self.to {
            if self.create {
                lines.push(format!("  create {}", dir.display()));
            }
            lines.push(format!(
                "  add {} to {}'s .git/info/exclude when it is in a git repo",
                projects::DOVETAIL_EXCLUDE,
                dir.display()
            ));
        }
        lines.push(format!(
            "2. research files rebuilt into {} (files in {} are left untouched)",
            self.research.new.display(),
            self.research.old.display()
        ));
        match &self.coordinator {
            Some(transcript) => lines.push(format!(
                "3. coordinator: starts fresh in {} at its next start, seeded with the handoff \
                 and the open tasks; its last session stays at {}",
                self.home.new.display(),
                transcript.display()
            )),
            None => lines.push(format!(
                "3. coordinator: runs in {} (no session to replace)",
                self.home.new.display()
            )),
        }
        match &self.memory {
            Some(m) => lines.push(format!(
                "4. copy coordinator memory: {} note(s) from {} to {} (never overwriting; the old \
                 ones stay)",
                m.notes,
                m.from.display(),
                m.to.display()
            )),
            None => lines.push("4. coordinator memory: none to copy".into()),
        }
        lines.push("5. an Activity note".into());
        lines
    }
}

/// What setting the working directory did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingDirDone {
    /// The project as the registry has it now.
    pub project: Project,
    /// The research rebuild.
    pub research: Rebuilt,
    /// The coordinator will start fresh, with a held seed.
    pub coordinator_fresh: bool,
    /// Memory files copied to the coordinator's new folder.
    pub memory_copied: usize,
    /// Steps that failed after the registry changed; each can be redone by hand.
    pub problems: Vec<String>,
}

impl WorkingDirDone {
    /// What the CLI prints after the change.
    pub fn summary(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "project {}'s working directory is now {}",
            self.project.id,
            self.project
                .working_dir
                .as_ref()
                .map_or_else(|| "none".into(), |p| p.display().to_string())
        )];
        lines.push(format!(
            "research: {} file(s) written into {}",
            self.research.written,
            self.research.root.display()
        ));
        if self.coordinator_fresh {
            lines.push("the coordinator starts fresh there at its next start".into());
        }
        if self.memory_copied > 0 {
            lines.push(format!(
                "coordinator memory: {} note(s) copied",
                self.memory_copied
            ));
        }
        for p in &self.problems {
            lines.push(format!("problem: {p}"));
        }
        lines
    }
}

/// Makes the changes [`plan_working_dir`] listed. Blocking.
pub fn apply_working_dir(
    paths: &Paths,
    plan: &WorkingDirPlan,
) -> Result<WorkingDirDone, ProjectOpError> {
    let id = plan.project.id.clone();
    refuse_open(paths, &[&id])?;
    let to = plan.to.as_deref().map(prepare_working_dir).transpose()?;
    let registry = Db::open(paths, None)?;
    let project = registry.set_working_dir(id.clone(), to).wait()?;
    drop(registry);
    ensure_state(paths, &id)?;
    let db = Db::open(paths, Some(&id))?;
    let mut problems = Vec::new();
    let research = match rebuild_files(&db, paths, &project) {
        Ok(rebuilt) => {
            problems.extend(rebuilt.problems.iter().map(|p| format!("research: {p}")));
            rebuilt
        }
        Err(e) => {
            problems.push(format!("research: {e}"));
            Rebuilt::default()
        }
    };
    let new_home = project.home(paths);
    let mut coordinator_fresh = false;
    if plan.coordinator.is_some() {
        match hold_fresh_coordinator(&db, paths, &project, &plan.home.old, &new_home) {
            Ok(fresh) => coordinator_fresh = fresh,
            Err(e) => problems.push(format!("coordinator: {e}")),
        }
    }
    let mut memory_copied = 0;
    if let Some(m) = &plan.memory {
        match carry::copy_memory(&m.claude_home, &plan.home.old, &new_home) {
            Ok(copy) => {
                memory_copied = copy.copied.len();
                if !copy.clashes.is_empty() {
                    problems.push(memory_clash_note(&copy));
                }
            }
            Err(e) => problems.push(format!("coordinator memory: {e}")),
        }
    }
    let text = format!(
        "working directory changed to {}; files in {} were left untouched",
        new_home.display(),
        plan.home.old.display()
    );
    if let Err(e) = note(&db, text) {
        problems.push(format!("the Activity note: {e}"));
    }
    Ok(WorkingDirDone {
        project,
        research,
        coordinator_fresh,
        memory_copied,
        problems,
    })
}

/// The app's held path for a coordinator that is not running when the working directory
/// changes: a new session id with no transcript, and the seed held as a coordinator note.
fn hold_fresh_coordinator(
    db: &Db,
    paths: &Paths,
    project: &Project,
    old_home: &Path,
    new_home: &Path,
) -> Result<bool, DbError> {
    let id = AgentId(COORDINATOR.into());
    let Some(mut row) = db
        .load_agents()
        .wait()?
        .into_iter()
        .find(|r| r.agent.id == id)
    else {
        return Ok(false);
    };
    let tasks = db.load_tasks().wait()?;
    let handoff = read_handoff(&paths.handoff(&project.id));
    let seed = working_dir_seed(
        today(),
        old_home,
        new_home,
        row.transcript_path.as_deref(),
        handoff.as_deref(),
        &tasks,
    );
    row.session_id = Some(uuid::Uuid::new_v4().to_string());
    row.transcript_path = None;
    db.upsert_agent(row).wait()?;
    db.add_note(seed).wait()?;
    Ok(true)
}
