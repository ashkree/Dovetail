//! The one-off move of worktrees made under Dovetail's data folder into their repo's
//! `.worktrees/` (ADR 0034), for `dovetail worktrees migrate`. Run only while no app of the
//! project is open: the caller checks.
//!
//! [`plan`] only reads (git and the filesystem); [`apply`] does one move: `git worktree move`,
//! `git worktree repair`, the setup state and recorded symlinks, Claude's per-folder state
//! ([`crate::session::carry`]) and the stored paths. Once git has moved a worktree, the stored
//! paths are always rewritten, even when a later step fails, so no slice is left pointing at a
//! folder that is gone.

use std::path::PathBuf;

use dovetail_api::agents::agent::AgentId;
use dovetail_api::agents::model::DriverKind;

use crate::code::worktree::{self, WorktreeError};
use crate::db::{AgentRow, Db, DbError};
use crate::paths::Paths;
use crate::session::carry::{self, CarryReport, Rewritten};

/// Errors that stop one move.
#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    /// Git refused or failed.
    #[error(transparent)]
    Worktree(#[from] WorktreeError),
    /// The stored paths could not be rewritten.
    #[error("rewriting stored paths: {0}")]
    Db(#[from] DbError),
}

/// One worktree to move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// The agent that owns it.
    pub agent: AgentId,
    /// The worktree name (its folder name; the branch is `dovetail/<name>`).
    pub name: String,
    /// Where it is now, under the data folder.
    pub from: PathBuf,
    /// Where it goes: `<main checkout>/.worktrees/<name>`.
    pub to: PathBuf,
    /// The repo's main checkout.
    pub main: PathBuf,
    /// The key its setup state is filed under (the one in its old path).
    pub key: String,
    /// The Claude home whose per-folder state follows it; `None` for agy, which resumes by
    /// conversation id.
    pub claude_home: Option<PathBuf>,
}

impl Planned {
    /// The steps [`apply`] takes, one line each (what a dry run prints).
    pub fn steps(&self, project: &str) -> Vec<String> {
        let mut steps = vec![
            format!(
                "ensure `{}` in {}'s .git/info/exclude",
                crate::projects::WORKTREES_EXCLUDE,
                self.main.display()
            ),
            format!(
                "git worktree move {} {}",
                self.from.display(),
                self.to.display()
            ),
            format!("git worktree repair {}", self.to.display()),
        ];
        if self.key != project {
            steps.push(format!("move setup state {} -> {}", self.key, project));
        }
        steps.push("re-point recorded symlinks that pointed into the old folder".into());
        if let Some(home) = &self.claude_home {
            steps.push(format!(
                "carry Claude state in {}: {} -> {}",
                home.display(),
                self.from.display(),
                self.to.display()
            ));
        }
        steps.push(format!(
            "rewrite stored paths {} -> {}",
            self.from.display(),
            self.to.display()
        ));
        steps
    }
}

/// A worktree [`plan`] leaves where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The agent's name.
    pub name: String,
    /// The worktree's path.
    pub path: PathBuf,
    /// Why.
    pub reason: String,
}

/// What [`plan`] found for one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Worktrees to move.
    pub moves: Vec<Planned>,
    /// Worktrees left alone, with the reason.
    pub skipped: Vec<Skipped>,
}

/// The moves for one project: every live agent (`agents`, as [`Db::load_agents`] returns
/// them: archived ones are not there) whose worktree sits under the data folder. Locked
/// worktrees, taken-over sessions, missing folders and occupied targets are skipped with a note.
/// Reads only.
pub fn plan(paths: &Paths, agents: &[AgentRow]) -> Plan {
    let mut out = Plan::default();
    for row in agents {
        let Some(wt) = &row.agent.worktree else {
            continue;
        };
        let Some(key) = worktree::project_of(paths, &wt.path) else {
            continue; // in a repo's `.worktrees/` already
        };
        let skip = |reason: String| Skipped {
            name: row.agent.name.clone(),
            path: wt.path.clone(),
            reason,
        };
        let Some(name) = wt
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
        else {
            out.skipped.push(skip("its path has no folder name".into()));
            continue;
        };
        if !wt.path.join(".git").exists() {
            out.skipped
                .push(skip("the folder is gone or not a worktree".into()));
            continue;
        }
        if row.takeover.is_some() {
            out.skipped
                .push(skip("taken over in a terminal; hand it back first".into()));
            continue;
        }
        let main = match worktree::main_checkout(&wt.path) {
            Ok(main) => main,
            Err(e) => {
                out.skipped
                    .push(skip(format!("its repo is not found: {e}")));
                continue;
            }
        };
        match worktree::locked_reason(&main, &wt.path) {
            Ok(None) => {}
            Ok(Some(reason)) if reason.is_empty() => {
                out.skipped.push(skip("locked (git worktree lock)".into()));
                continue;
            }
            Ok(Some(reason)) => {
                out.skipped.push(skip(format!("locked: {reason}")));
                continue;
            }
            Err(e) => {
                out.skipped
                    .push(skip(format!("git worktree list failed: {e}")));
                continue;
            }
        }
        let to = worktree::worktree_path(&main, &name);
        if std::fs::symlink_metadata(&to).is_ok() {
            out.skipped
                .push(skip(format!("{} exists already", to.display())));
            continue;
        }
        let claude_home = (row.agent.driver == DriverKind::Claude).then(|| {
            row.claude_home
                .clone()
                .unwrap_or_else(crate::profile::default_dir)
        });
        out.moves.push(Planned {
            agent: row.agent.id.clone(),
            name,
            from: wt.path.clone(),
            to,
            main,
            key,
            claude_home,
        });
    }
    out
}

/// What [`apply`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// Symlinks re-pointed.
    pub links: usize,
    /// Claude state carried (one per folder form: as stored, and canonical when it differs).
    pub carried: Vec<CarryReport>,
    /// Stored paths changed.
    pub rewritten: Rewritten,
    /// Steps after the move that failed; the move itself and the stored paths held.
    pub warnings: Vec<String>,
}

/// Does move `mv` of project `project`, whose `state.db` `db` holds. See the module doc for the
/// order.
pub fn apply(paths: &Paths, project: &str, db: &Db, mv: &Planned) -> Result<Applied, MigrateError> {
    crate::projects::ensure_git_exclude(&mv.main, crate::projects::WORKTREES_EXCLUDE)
        .map_err(|e| WorktreeError::Exclude(e.to_string()))?;
    // Claude may file a session under the canonical folder: both forms are carried.
    let canonical_from = mv.from.canonicalize().ok().filter(|c| *c != mv.from);
    worktree::move_worktree(&mv.main, &mv.from, &mv.to)?;

    let mut done = Applied::default();
    if let Some(home) = &mv.claude_home {
        let mut pairs = vec![(mv.from.clone(), mv.to.clone())];
        if let Some(c) = canonical_from {
            let to = mv.to.canonicalize().unwrap_or_else(|_| mv.to.clone());
            pairs.push((c, to));
        }
        for (old, new) in pairs {
            match carry::carry_claude_state(home, &old, &new) {
                Ok(report) => {
                    if !report.clashes.is_empty() {
                        done.warnings.push(format!(
                            "Claude state: kept in {} (a file of the same name is in {}): {}",
                            report.from.display(),
                            report.to.display(),
                            report
                                .clashes
                                .iter()
                                .map(|c| c.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    done.carried.push(report);
                }
                Err(e) => done.warnings.push(format!("carrying Claude state: {e}")),
            }
        }
    }
    done.rewritten = db
        .rewrite_agent_paths(mv.from.clone(), mv.to.clone(), done.carried.clone())
        .wait()?;

    if let Err(e) = worktree::move_setup_state(paths, &mv.key, project, &mv.name) {
        done.warnings.push(format!("moving setup state: {e}"));
    }
    let key = if paths.setup_state(project, &mv.name).exists() {
        project
    } else {
        &mv.key
    };
    match worktree::repoint_links(paths, key, &mv.name, &mv.to, &mv.from, &mv.to) {
        Ok(n) => done.links = n,
        Err(e) => done.warnings.push(format!("re-pointing symlinks: {e}")),
    }
    Ok(done)
}
