//! Merging one project into another (ADR 0033 points 4 and 6, plan M5): `dovetail project
//! merge <from> <into> [--drop-repos]`. CLI only, with Dovetail closed on both projects.
//!
//! [`plan_merge`] changes nothing: it reads copies of the databases ([`Scratch`]), runs the
//! state merge on them as a dry run for the report, and lists every other change. [`apply_merge`]
//! then does them in this order:
//! 1. the state merge ([`merge_state`]), one transaction; a failure changes nothing;
//! 2. Claude Code's `tasks/<list>` folders follow the renamed task lists, never overwriting;
//! 3. the merged project's research files are rebuilt;
//! 4. one registry transaction moves (or detaches) the from project's repos and deletes its row;
//! 5. only then the from project's recipe, data folder and setup state are deleted.
//!
//! A failure in steps 2 or 4 stops before any delete: the from project is still registered and
//! complete ([`ProjectOpError::AfterCommit`] says what is left). Worktrees of the from project's
//! agents are never removed: they are listed with how to remove them.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::app::upgrade::answering_sockets;
use crate::paths::Paths;
use crate::projects::{self, Project, ProjectError};
use crate::research::{RebuildError, Rebuilt, rebuild_files, root_of};
use crate::session::carry::{self, CarryError, CarryReport};
use crate::storage::{
    AgentFolder, Db, DbError, MergeError, MergeOptions, MergeReport, Scratch, merge_state,
    repo_clash,
};

/// Why a merge or an id rename refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum ProjectOpError {
    /// An app is open on the project.
    #[error("close Dovetail first: it is open on project {0}")]
    Open(String),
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
        cause: String,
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
    /// A file or folder could not be read or moved.
    #[error("{}: {source}", .path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
}

/// Refuses when an app answers on one of `projects`' sockets (`answering_sockets`, as
/// `upgrade` checks).
pub(crate) fn refuse_open(paths: &Paths, projects: &[&str]) -> Result<(), ProjectOpError> {
    let open = answering_sockets(&paths.runtime);
    match projects.iter().find(|id| open.contains(&paths.socket(id))) {
        Some(id) => Err(ProjectOpError::Open((*id).to_owned())),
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

/// A worktree of the from project's agents still on disk; the merge leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftWorktree {
    /// The agent's id in the from project.
    pub agent: String,
    /// The worktree.
    pub path: PathBuf,
}

/// Every change a merge makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    /// The project merged in, which then no longer exists.
    pub from: Project,
    /// The base, which keeps its numbers.
    pub into: Project,
    /// The from project's repos are detached rather than moved.
    pub drop_repos: bool,
    /// The state merge's report, from a dry run on copies.
    pub report: MergeReport,
    /// Claude Code task-list folders to carry over: `(old, new)`.
    pub list_folders: Vec<(PathBuf, PathBuf)>,
    /// Worktrees of the from project's agents still on disk, left as they are.
    pub worktrees: Vec<LeftWorktree>,
    /// Where the merged project's research files go.
    pub research_root: PathBuf,
    /// The from project's files deleted at the end (the ones that exist).
    pub deletes: Vec<PathBuf>,
}

/// The coordinator suffix of a merge: `(<from name>, before merge)`.
pub fn coordinator_suffix(from: &Project) -> String {
    format!("({}, before merge)", from.name)
}

/// Works out merging project `from` into project `into`. Changes nothing: the databases are
/// read from copies.
pub fn plan_merge(
    paths: &Paths,
    from: &str,
    into: &str,
    drop_repos: bool,
) -> Result<MergePlan, ProjectOpError> {
    if from == into {
        return Err(ProjectOpError::SameProject(from.to_owned()));
    }
    for id in [from, into] {
        if id == dovetail_api::agents::tangent::TANGENTS_PROJECT {
            return Err(ProjectOpError::Reserved(id.to_owned()));
        }
    }
    refuse_open(paths, &[from, into])?;
    let scratch = Scratch::copy(paths, &[from, into])?;
    let sp = scratch.paths();
    let registry = Db::open(sp, None)?;
    let from_p = projects::find(&registry, from)?;
    let into_p = projects::find(&registry, into)?;
    drop(registry);
    if !drop_repos && let Some(clash) = repo_clash(&from_p, &into_p) {
        return Err(ProjectOpError::RepoClash(clash));
    }
    let legacy = legacy_worktrees(paths, from)?;
    if !legacy.is_empty() {
        return Err(ProjectOpError::LegacyWorktrees {
            project: from.to_owned(),
            paths: legacy,
        });
    }
    ensure_state(sp, into)?;
    let into_agents = Db::open(sp, Some(into))?.agent_folders().wait()?;
    let prefix = format!("{from}.");
    if into_agents.iter().any(|a| a.id.starts_with(&prefix)) {
        return Err(ProjectOpError::AlreadyMerged {
            from: from.to_owned(),
            into: into.to_owned(),
        });
    }
    let (report, from_agents) = if sp.state_db(from).is_file() {
        let report = merge_state(
            &sp.state_db(into),
            &sp.state_db(from),
            &options(&from_p, &into_p, drop_repos, true),
        )?;
        let agents = Db::open(sp, Some(from))?.agent_folders().wait()?;
        (report, agents)
    } else {
        (
            MergeReport {
                dry_run: true,
                ..MergeReport::default()
            },
            Vec::new(),
        )
    };
    let list_folders = carry::task_list_folders(&claude_homes(&from_agents), &report.task_lists);
    let worktrees = from_agents
        .iter()
        .filter_map(|a| {
            let path = a.worktree.clone()?;
            path.exists().then(|| LeftWorktree {
                agent: a.id.clone(),
                path,
            })
        })
        .collect();
    let research_root = root_of(paths, &into_p).map_err(RebuildError::from)?;
    let deletes = [
        paths.recipe(from),
        paths.project_dir(from),
        paths.setup_root(from),
    ]
    .into_iter()
    .filter(|p| fs::symlink_metadata(p).is_ok())
    .collect();
    Ok(MergePlan {
        from: from_p,
        into: into_p,
        drop_repos,
        report,
        list_folders,
        worktrees,
        research_root,
        deletes,
    })
}

fn options(from: &Project, into: &Project, drop_repos: bool, dry_run: bool) -> MergeOptions {
    MergeOptions {
        from_project: from.id.clone(),
        into_project: into.id.clone(),
        coordinator_suffix: coordinator_suffix(from),
        drop_repo_ids: drop_repos,
        dry_run,
    }
}

/// The entries of `<data>/projects/<id>/worktrees/` (worktrees made before ADR 0034).
fn legacy_worktrees(paths: &Paths, id: &str) -> Result<Vec<PathBuf>, ProjectOpError> {
    let dir = paths.worktrees(id);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(ProjectOpError::Io { path: dir, source }),
    };
    let mut out: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    out.sort();
    Ok(out)
}

/// The report of a state merge, one line each: per-table counts, the task numbers, what was
/// left out, and the notes.
pub fn report_lines(report: &MergeReport) -> Vec<String> {
    let mut lines = Vec::new();
    for t in report.tables.iter().filter(|t| t.source > 0) {
        let mut line = format!("  {}: {} imported", t.table, t.imported);
        if t.merged > 0 {
            line.push_str(&format!(", {} already there", t.merged));
        }
        if t.excluded > 0 {
            line.push_str(&format!(", {} left out", t.excluded));
        }
        lines.push(line);
    }
    if !report.tasks.is_empty() {
        lines.push("  task numbers (old text keeps the old ones):".into());
        let pairs: Vec<String> = report
            .tasks
            .iter()
            .map(|(old, new)| format!("#{} -> #{}", old.0, new.0))
            .collect();
        for chunk in pairs.chunks(8) {
            lines.push(format!("    {}", chunk.join(", ")));
        }
    }
    for e in &report.excluded {
        lines.push(format!("  left out: {} {} ({})", e.table, e.row, e.reason));
    }
    for (old, new) in &report.task_lists {
        lines.push(format!("  task list {old} -> {new}"));
    }
    for note in &report.notes {
        lines.push(format!("  note: {note}"));
    }
    lines
}

impl MergePlan {
    /// One line per change, in the order [`apply_merge`] makes them (what `--dry-run` prints).
    pub fn describe(&self) -> Vec<String> {
        let (from, into) = (&self.from.id, &self.into.id);
        let mut lines = vec![
            format!(
                "merge project {from} ({}) into {into} ({}); {into} keeps its numbers",
                self.from.name, self.into.name
            ),
            format!(
                "1. import {from}'s state.db into {into}'s in one transaction ({from}'s agents \
                 come in archived, coordinators marked {}):",
                coordinator_suffix(&self.from)
            ),
        ];
        lines.extend(report_lines(&self.report));
        lines.extend(self.after_state_merge());
        lines
    }

    /// The steps after the state merge, numbered from 2.
    fn after_state_merge(&self) -> Vec<String> {
        let (from, into) = (&self.from.id, &self.into.id);
        let mut lines = Vec::new();
        if self.list_folders.is_empty() {
            lines.push("2. Claude Code task-list folders: none to rename".into());
        } else {
            lines.push("2. rename Claude Code task-list folders (never overwriting):".into());
            for (old, new) in &self.list_folders {
                lines.push(format!("  {} -> {}", old.display(), new.display()));
            }
        }
        lines.push(format!(
            "3. post an Activity note in {into} with the task-number changes; write missing \
             research files into {}",
            self.research_root.display()
        ));
        lines.push("4. registry, in one transaction:".to_owned());
        for repo in &self.from.repos {
            lines.push(if self.drop_repos {
                format!(
                    "  detach repo {} ({}); the folder is not touched",
                    repo.name,
                    repo.path.display()
                )
            } else {
                format!(
                    "  move repo {} ({}) to {into}",
                    repo.name,
                    repo.path.display()
                )
            });
        }
        lines.push(format!("  delete project {from}"));
        lines.push(format!("5. delete {from}'s files:"));
        for path in &self.deletes {
            lines.push(format!("  delete {}", path.display()));
        }
        for wt in &self.worktrees {
            lines.push(format!(
                "left as it is: worktree {} of {} (archived); remove it once you no longer need \
                 it with `git worktree remove {}`",
                wt.path.display(),
                wt.agent,
                wt.path.display()
            ));
        }
        lines
    }

    /// The steps after `done` (a step number), for [`ProjectOpError::AfterCommit`].
    fn left_after(&self, done: char) -> String {
        self.after_state_merge()
            .into_iter()
            .skip_while(|l| !l.starts_with(|c: char| c.is_ascii_digit() && c > done))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// What a merge did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDone {
    /// The merged project, as the registry has it now.
    pub project: Project,
    /// The state merge's report.
    pub report: MergeReport,
    /// Task-list folders carried.
    pub carried: Vec<CarryReport>,
    /// The research files written.
    pub research: Option<Rebuilt>,
    /// Steps that did not fully succeed; none of them loses data.
    pub problems: Vec<String>,
}

impl MergeDone {
    /// What to print after a merge.
    pub fn summary(&self, plan: &MergePlan) -> Vec<String> {
        let mut lines = vec![format!(
            "merged {} into {}; {} keeps its numbers:",
            plan.from.id, self.project.id, self.project.id
        )];
        lines.extend(report_lines(&self.report));
        let renamed = self
            .carried
            .iter()
            .filter(|c| c.folder != carry::FolderCarry::Absent)
            .count();
        if renamed > 0 {
            lines.push(format!("renamed {renamed} Claude Code task-list folder(s)"));
        }
        if let Some(r) = &self.research {
            lines.push(format!(
                "wrote {} missing research file(s) into {}",
                r.written,
                r.root.display()
            ));
        }
        lines.push(format!("deleted project {}", plan.from.id));
        for wt in &plan.worktrees {
            lines.push(format!(
                "left as it is: worktree {} (`git worktree remove {}` once you no longer need it)",
                wt.path.display(),
                wt.path.display()
            ));
        }
        for p in &self.problems {
            lines.push(format!("problem: {p}"));
        }
        lines
    }
}

/// Carries out `plan` (see the module doc for the order and what a failure leaves).
pub fn apply_merge(paths: &Paths, plan: &MergePlan) -> Result<MergeDone, ProjectOpError> {
    let (from, into) = (plan.from.id.as_str(), plan.into.id.as_str());
    refuse_open(paths, &[from, into])?;
    ensure_state(paths, into)?;
    let report = if paths.state_db(from).is_file() {
        merge_state(
            &paths.state_db(into),
            &paths.state_db(from),
            &options(&plan.from, &plan.into, plan.drop_repos, false),
        )?
    } else {
        MergeReport::default()
    };
    let after = |step: &'static str, done: char, cause: String| ProjectOpError::AfterCommit {
        from: from.to_owned(),
        step,
        cause,
        left: plan.left_after(done),
    };
    let mut problems = Vec::new();

    // The folders as they are now: the plan's list came from the dry run's copy.
    let mut carried = Vec::new();
    for (old, new) in &plan.list_folders {
        let report = carry::carry_folder(old, new)
            .map_err(|e: CarryError| after("renaming the task-list folders", '1', e.to_string()))?;
        if !report.clashes.is_empty() {
            problems.push(clash_note(&report));
        }
        carried.push(report);
    }

    // History is never rewritten: one Activity note explains the old numbers. The research files
    // are a readable copy the app also rebuilds at every start. A failure in either loses nothing.
    let mut research = None;
    match Db::open(paths, Some(into)) {
        Ok(db) => {
            if let Err(e) = crate::relocate::note(&db, merge_note(plan, &report)) {
                problems.push(format!("the merge's Activity note was not posted: {e}"));
            }
            match rebuild_files(&db, paths, &plan.into) {
                Ok(rebuilt) => {
                    problems.extend(
                        rebuilt
                            .problems
                            .iter()
                            .map(|p| format!("research file {p}")),
                    );
                    research = Some(rebuilt);
                }
                Err(e) => problems.push(format!(
                    "research files not rebuilt ({e}); the app writes them when it opens {into}"
                )),
            }
        }
        Err(e) => problems.push(format!(
            "{into}'s database did not open for the Activity note and research files: {e}"
        )),
    }

    let registry = Db::open(paths, None).map_err(|e| after("the registry", '3', e.to_string()))?;
    let project = registry
        .finish_merge(from.to_owned(), into.to_owned(), plan.drop_repos)
        .wait()
        .map_err(|e| after("the registry", '3', e.to_string()))?;
    drop(registry);

    for path in [
        paths.recipe(from),
        paths.project_dir(from),
        paths.setup_root(from),
    ] {
        if let Err(e) = remove(&path) {
            problems.push(format!(
                "{} was not deleted ({e}); delete it by hand",
                path.display()
            ));
        }
    }
    Ok(MergeDone {
        project,
        report,
        carried,
        research,
        problems,
    })
}

/// The merged project's Activity note: what came in, and the task numbers that changed.
fn merge_note(plan: &MergePlan, report: &MergeReport) -> String {
    let mut text = format!(
        "merged project {} ({}) into this one; its agents are archived",
        plan.from.id, plan.from.name
    );
    if !report.tasks.is_empty() {
        let pairs: Vec<String> = report
            .tasks
            .iter()
            .map(|(old, new)| format!("#{} -> #{}", old.0, new.0))
            .collect();
        text.push_str(&format!(
            "; its tasks were renumbered (old text keeps the old numbers): {}",
            pairs.join(", ")
        ));
    }
    text
}

/// Removes a file or a folder; a missing one is fine.
fn remove(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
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
