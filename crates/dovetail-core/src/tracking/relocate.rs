//! Moving a registered repo (ADR 0033 point 1): the user moved the folder; Dovetail re-points it.
//!
//! [`plan_move`] checks that the new path is the same repo and that the old one no longer holds
//! it, and lists every change; it changes nothing, so `--dry-run` prints it. [`apply_move`] then
//! updates the registry, repairs the worktrees, re-points recorded worktree symlinks, rewrites
//! recipe paths and carries per-folder agent state. History is never rewritten: one Activity note
//! records the move ([`MoveReport::summary`]).
//!
//! Both block (git, files, the DB thread): call them before the tokio runtime starts or from a
//! blocking task. Whether a turn is running is the caller's to check: the core knows its live
//! sessions, the CLI refuses while the project is open at all.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use dovetail_api::agents::agent::{AgentId, AgentKind};
use dovetail_api::model::DriverKind;

use crate::code::fingerprint::{self, Fingerprint, FingerprintError};
use crate::code::worktree::{self, WorktreeError};
use crate::paths::Paths;
use crate::project_admin::expand_home;
use crate::projects::{self, Project, ProjectError, Repo};
use crate::recipe;
use crate::session::carry::{self, rebase};
use crate::session::launch;
use crate::storage::{AgentRow, Db, DbError, NewRepo};

use super::project_ops::{OpenElsewhere, clash_note, note, refuse_open};
use super::registration::ProjectState;

/// Why a repo cannot be moved, or a link removed.
#[derive(Debug, thiserror::Error)]
pub enum RelocateError {
    /// The project has no repo to move.
    #[error("project {0} has no repos to move")]
    NoRepos(String),
    /// The project has several repos and none was named.
    #[error("project {project} has several repos ({names}): name the one to move")]
    WhichRepo {
        /// The project.
        project: String,
        /// Its repos' names.
        names: String,
    },
    /// No repo of that name.
    #[error("project {project} has no repo named {name}")]
    NoSuchRepo {
        /// The project.
        project: String,
        /// The name given.
        name: String,
    },
    /// The new path does not exist or cannot be read.
    #[error("{}: {source}", .path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The new path is not the top of a git repo.
    #[error("{} is not the top folder of a git repo{}", .path.display(), match .root {
        Some(root) => format!(" (its repo starts at {})", root.display()),
        None => String::new(),
    })]
    NotARepoRoot {
        /// The path given.
        path: PathBuf,
        /// The repo it is inside, if any.
        root: Option<PathBuf>,
    },
    /// Another repo is registered with the new path's git dir.
    #[error("{} is already repo {repo} of project {project}", .path.display())]
    Owned {
        /// The path given.
        path: PathBuf,
        /// The project that has it.
        project: String,
        /// Its repo name there.
        repo: String,
    },
    /// The old path still holds the repo.
    #[error(
        "{repo} is still at {}: it hasn't moved. Move the folder first; Dovetail never moves it",
        .old.display()
    )]
    NotMoved {
        /// The repo.
        repo: String,
        /// Its stored path.
        old: PathBuf,
    },
    /// The new path is a different repo.
    #[error(
        "{} is not repo {repo}: they share no root commit and no remote",
        .path.display()
    )]
    NotTheSameRepo {
        /// The path given.
        path: PathBuf,
        /// The repo.
        repo: String,
    },
    /// Nothing to compare: the stored repo had no commits and no remote.
    #[error(
        "repo {repo} has no commits or remote to compare with, so Dovetail cannot tell it is the \
         same repo: run `dovetail project move {project} --repo {repo} <path> --force` if it is"
    )]
    NothingToCompare {
        /// The project.
        project: String,
        /// The repo.
        repo: String,
    },
    /// A turn is running in sessions the move would change.
    #[error("a turn is running ({0}): wait for it or interrupt it, then move again")]
    Busy(String),
    /// Another Dovetail has the project open.
    #[error(transparent)]
    OpenElsewhere(#[from] OpenElsewhere),
    /// Only the open project is moved from the app.
    #[error(
        "{0} is not the open project: move it from its own Dovetail, or close that and run \
         `dovetail project move {0} <path>`"
    )]
    NotOpen(String),
    /// `RemoveOldLink` on something that is not a symlink to the moved repo's new path.
    #[error("{} is not a symlink to {}: left as it is", .link.display(), .to.display())]
    NotALink {
        /// The path given.
        link: PathBuf,
        /// The moved repo's new path.
        to: PathBuf,
    },
    /// Listing the repo's worktrees failed.
    #[error("{}: {source}", .path.display())]
    Worktrees {
        /// The repo.
        path: PathBuf,
        /// The cause.
        source: WorktreeError,
    },
    /// Reading the new path's fingerprint failed.
    #[error(transparent)]
    Fingerprint(#[from] FingerprintError),
    /// Finding the repo failed.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The registry or the project's database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// What is at the repo's old path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldPath {
    /// Nothing: the normal case.
    Gone,
    /// A symlink to the new path, offered for removal afterwards.
    LinkToNew,
    /// Something else: a folder without the repo, or another repo.
    Stale,
}

/// A recorded worktree symlink whose target is under the old path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relink {
    /// The symlink, in its worktree.
    pub link: PathBuf,
    /// Where it points now.
    pub from: PathBuf,
    /// Where it will point.
    pub to: PathBuf,
}

/// An agent whose working folder is the repo or inside it, so it changes with the move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMove {
    /// The agent.
    pub agent: AgentId,
    /// Its name, for messages.
    pub name: String,
    /// Its Claude home, for a Claude session that has run; `None`: nothing to carry (agy
    /// resumes by conversation id, a session that never ran has no state).
    pub claude_home: Option<PathBuf>,
    /// Its recorded transcript.
    pub transcript: Option<PathBuf>,
    /// Its folder before.
    pub from: PathBuf,
    /// Its folder after.
    pub to: PathBuf,
}

/// The repo path's own Claude Code folder under one Claude home, `<home>/projects/<encoded old
/// path>/`: transcripts of sessions that ran in the main checkout and the repo's memory, which
/// slices in its worktrees read too. It follows the move whether or not an agent is recorded
/// there (ADR 0033 point 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFolder {
    /// The Claude home.
    pub home: PathBuf,
    /// The folder for the old path.
    pub from: PathBuf,
    /// The folder for the new path.
    pub to: PathBuf,
    /// Files in the old folder.
    pub files: usize,
    /// Files in its `memory/`.
    pub notes: usize,
}

/// Every change a move makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovePlan {
    /// The project id.
    pub project: String,
    /// The repo as stored.
    pub repo: Repo,
    /// Its stored path.
    pub from: PathBuf,
    /// Its new path, canonical.
    pub to: PathBuf,
    /// The new path's git common dir.
    pub git_common_dir: PathBuf,
    /// The new path's fingerprint.
    pub fingerprint: Fingerprint,
    /// Worktrees to repair, at their paths after the move.
    pub worktrees: Vec<PathBuf>,
    /// Worktrees recorded but not on disk: left alone, listed.
    pub missing: Vec<PathBuf>,
    /// Recorded symlinks to re-point.
    pub links: Vec<Relink>,
    /// The recipe file and the keys whose paths change.
    pub recipe: Option<(PathBuf, Vec<String>)>,
    /// Agents whose folder changes.
    pub agents: Vec<AgentMove>,
    /// The repo path's own Claude Code folders that no agent of [`Self::agents`] carries.
    pub repo_folders: Vec<RepoFolder>,
    /// The working directory, when it is the repo or inside it: before and after.
    pub working_dir: Option<(PathBuf, PathBuf)>,
    /// What is at the old path.
    pub old_path: OldPath,
}

impl MovePlan {
    /// One line per change, for `--dry-run`.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "repo {} of project {}: {} -> {}",
            self.repo.name,
            self.project,
            self.from.display(),
            self.to.display()
        )];
        lines.push(format!(
            "store the repo's fingerprint from the new path ({} root commit(s), {} remote(s))",
            self.fingerprint.root_commits.len(),
            self.fingerprint.remotes.len()
        ));
        if let Some((from, to)) = &self.working_dir {
            lines.push(format!(
                "working directory: {} -> {}",
                from.display(),
                to.display()
            ));
        }
        for wt in &self.worktrees {
            lines.push(format!("repair worktree {}", wt.display()));
        }
        for wt in &self.missing {
            lines.push(format!("worktree {} is missing: left alone", wt.display()));
        }
        for link in &self.links {
            lines.push(format!(
                "re-point {} -> {}",
                link.link.display(),
                link.to.display()
            ));
        }
        if let Some((path, keys)) = &self.recipe {
            lines.push(format!("rewrite {} in {}", keys.join(", "), path.display()));
        }
        for agent in &self.agents {
            lines.push(format!(
                "{} now works in {}{}",
                agent.name,
                agent.to.display(),
                if agent.claude_home.is_some() {
                    " (its Claude Code state comes along)"
                } else {
                    ""
                }
            ));
        }
        for folder in &self.repo_folders {
            lines.push(format!(
                "carry Claude Code folder {} -> {} ({} file(s); memory: {} note(s)), merging \
                 file by file, never overwriting",
                folder.from.display(),
                folder.to.display(),
                folder.files,
                folder.notes
            ));
        }
        lines.push(format!(
            "post an Activity note: moved {} from {} to {}",
            self.repo.name,
            self.from.display(),
            self.to.display()
        ));
        if self.old_path == OldPath::LinkToNew {
            lines.push(format!(
                "{} is a symlink to the new place: offered for removal",
                self.from.display()
            ));
        }
        lines
    }
}

/// What a move did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveReport {
    /// The project as it is now.
    pub project: Project,
    /// The repo's name.
    pub repo: String,
    /// Its old path.
    pub from: PathBuf,
    /// Its new path.
    pub to: PathBuf,
    /// Worktrees repaired.
    pub repaired: usize,
    /// Symlinks re-pointed.
    pub relinked: usize,
    /// Recipe keys rewritten.
    pub recipe_keys: Vec<String>,
    /// Agents whose folder changed, with their transcripts where they are now.
    pub agents: Vec<AgentMove>,
    /// The repo path's own Claude Code folders carried (see [`RepoFolder`]).
    pub folders: usize,
    /// The working directory's change, if it moved too.
    pub working_dir: Option<(PathBuf, PathBuf)>,
    /// Steps that failed after the registry was updated; each can be redone by hand.
    pub problems: Vec<String>,
    /// Agents left running, by name: their Claude Code state follows at their next start.
    pub later: Vec<String>,
    /// The old path, when it is a symlink to the new one.
    pub old_link: Option<PathBuf>,
}

impl MoveReport {
    /// The Activity note: "moved <repo> from <old> to <new>", then what was done.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.repaired > 0 {
            done.push(count(
                self.repaired,
                "worktree repaired",
                "worktrees repaired",
            ));
        }
        if self.relinked > 0 {
            done.push(count(self.relinked, "link re-pointed", "links re-pointed"));
        }
        if !self.recipe_keys.is_empty() {
            done.push(format!("recipe {} rewritten", self.recipe_keys.join(", ")));
        }
        if self.folders > 0 {
            done.push(count(
                self.folders,
                "Claude Code folder carried",
                "Claude Code folders carried",
            ));
        }
        if let Some((_, to)) = &self.working_dir {
            done.push(format!("working directory now {}", to.display()));
        }
        if !self.later.is_empty() {
            done.push(format!(
                "{} kept running (Claude Code state follows at the next start)",
                self.later.join(", ")
            ));
        }
        let mut text = format!(
            "moved {} from {} to {}",
            self.repo,
            self.from.display(),
            self.to.display()
        );
        if !done.is_empty() {
            text.push_str(&format!(" ({})", done.join(", ")));
        }
        if !self.problems.is_empty() {
            text.push_str(&format!("; not done: {}", self.problems.join("; ")));
        }
        text
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Works out moving `project`'s repo `repo` (by name; `None` when it has one) to `to`, checking
/// that it is the same repo and that it has moved. `agents` are the project's agents (open
/// ones): the core's rows, or the CLI's read from `state.db`. `force` moves a repo with nothing
/// to compare all the same. Changes nothing.
pub fn plan_move(
    db: &Db,
    paths: &Paths,
    project: &Project,
    agents: &[AgentRow],
    repo: Option<&str>,
    to: &Path,
    force: bool,
) -> Result<MovePlan, RelocateError> {
    let stored = pick_repo(project, repo)?.clone();
    let typed = expand_home(to);
    let to = typed.canonicalize().map_err(|source| RelocateError::Io {
        path: typed.clone(),
        source,
    })?;
    let root = projects::git_toplevel(&to);
    if root.as_deref() != Some(to.as_path()) {
        return Err(RelocateError::NotARepoRoot { path: to, root });
    }
    let identity = projects::identify(&to)?;
    for owner in db.list_projects().wait()? {
        if let Some(other) = owner
            .repos
            .iter()
            .find(|r| r.git_common_dir == identity.git_common_dir && r.id != stored.id)
        {
            return Err(RelocateError::Owned {
                path: to,
                project: owner.id.clone(),
                repo: other.name.clone(),
            });
        }
    }
    let print = fingerprint::fingerprint(&to)?;
    let comparable = stored
        .fingerprint
        .as_ref()
        .filter(|f| !f.root_commits.is_empty() || !f.remotes.is_empty());
    match comparable {
        Some(old) if !old.matches(&print) => {
            return Err(RelocateError::NotTheSameRepo {
                path: to,
                repo: stored.name,
            });
        }
        Some(_) => {}
        None if force => {}
        None => {
            return Err(RelocateError::NothingToCompare {
                project: project.id.clone(),
                repo: stored.name,
            });
        }
    }
    let from = stored.path.clone();
    let old_path = old_path_state(&stored, &to, &print)?;

    let (worktrees, missing) = worktrees_after(project, &stored, agents, &from, &to)?;
    let links = links_to_repoint(paths, &project.id, &worktrees, &from, &to);
    let recipe_file = paths.recipe(&project.id);
    let recipe = match fs::read_to_string(&recipe_file) {
        Ok(text) => recipe::rewrite_paths(&text, &from, &to).map(|(_, keys)| (recipe_file, keys)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(RelocateError::Io {
                path: recipe_file,
                source,
            });
        }
    };
    let working_dir = project
        .working_dir
        .as_ref()
        .and_then(|wd| rebase(wd, &from, &to).map(|new| (wd.clone(), new)));
    let mut after = project.clone();
    if let Some(r) = after.repos.iter_mut().find(|r| r.id == stored.id) {
        r.path = to.clone();
    }
    if let Some((_, new)) = &working_dir {
        after.working_dir = Some(new.clone());
    }
    let (before_state, after_state) = (
        ProjectState::Registered(project.clone()),
        ProjectState::Registered(after),
    );
    let moved: Vec<AgentMove> = agents
        .iter()
        .filter_map(|row| {
            let before = session_folder(row, agents, &before_state, paths)?;
            let now = session_folder(row, agents, &after_state, paths)?;
            let now = rebase(&now, &from, &to).unwrap_or(now);
            (before != now && rebase(&before, &from, &to).is_some()).then(|| AgentMove {
                agent: row.agent.id.clone(),
                name: row.agent.name.clone(),
                claude_home: (row.agent.driver == DriverKind::Claude
                    && row.transcript_path.is_some())
                .then(|| {
                    row.claude_home
                        .clone()
                        .unwrap_or_else(crate::profile::default_dir)
                }),
                transcript: row.transcript_path.clone(),
                from: before,
                to: now,
            })
        })
        .collect();
    let repo_folders = repo_folders(agents, &moved, &from, &to);
    Ok(MovePlan {
        project: project.id.clone(),
        repo: stored,
        from,
        to,
        git_common_dir: identity.git_common_dir,
        fingerprint: print,
        worktrees,
        missing,
        links,
        recipe,
        agents: moved,
        repo_folders,
        working_dir,
        old_path,
    })
}

/// The repo path's Claude Code folder under each Claude home the project's Claude agents use,
/// where it exists and no agent of `moved` (which run in the repo itself) carries it already.
/// Reads only.
fn repo_folders(
    agents: &[AgentRow],
    moved: &[AgentMove],
    from: &Path,
    to: &Path,
) -> Vec<RepoFolder> {
    let homes: std::collections::BTreeSet<PathBuf> = agents
        .iter()
        .filter(|row| row.agent.driver == DriverKind::Claude)
        .map(|row| {
            row.claude_home
                .clone()
                .unwrap_or_else(crate::profile::default_dir)
        })
        .collect();
    homes
        .into_iter()
        .filter(|home| {
            !moved
                .iter()
                .any(|a| a.from == from && a.claude_home.as_ref() == Some(home))
        })
        .filter_map(|home| {
            let old = launch::claude_project_folder(&home, from);
            old.is_dir().then(|| RepoFolder {
                files: carry::count_files(&old),
                notes: carry::count_files(&old.join("memory")),
                to: launch::claude_project_folder(&home, to),
                from: old,
                home,
            })
        })
        .collect()
}

fn pick_repo<'a>(project: &'a Project, name: Option<&str>) -> Result<&'a Repo, RelocateError> {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => project
            .repo_named(name)
            .ok_or_else(|| RelocateError::NoSuchRepo {
                project: project.id.clone(),
                name: name.to_owned(),
            }),
        None => match project.repos.as_slice() {
            [] => Err(RelocateError::NoRepos(project.id.clone())),
            [only] => Ok(only),
            many => Err(RelocateError::WhichRepo {
                project: project.id.clone(),
                names: many
                    .iter()
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            }),
        },
    }
}

/// A registered repo that the folder at a new path looks like, moved there (ADR 0033 point 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedMatch {
    /// The project it belongs to.
    pub project: Project,
    /// The registered repo.
    pub repo: Repo,
    /// Where the registry has it.
    pub old_path: PathBuf,
}

/// The registered repos that the repo at `to` (canonical, with fingerprint `print`) is a moved
/// copy of: a shared root commit or remote, and a stored path that no longer holds the repo
/// (gone, another repo, or a symlink to `to`). A clone, whose original is still in place, is
/// never one; neither is a repo stored without a fingerprint. The same stale check as
/// [`plan_move`]. Runs git: call it off the core loop.
pub fn find_moved(projects: &[Project], to: &Path, print: &Fingerprint) -> Vec<MovedMatch> {
    let mut found = Vec::new();
    for project in projects {
        for repo in project.repos.iter().filter(|r| !r.is_folder()) {
            let Some(stored) = &repo.fingerprint else {
                continue;
            };
            if !stored.matches(print) {
                continue;
            }
            if old_path_state(repo, to, print).is_ok() {
                found.push(MovedMatch {
                    project: project.clone(),
                    repo: repo.clone(),
                    old_path: repo.path.clone(),
                });
            }
        }
    }
    found
}

/// Moves `project`'s repo `repo` to `to` for a project nobody has open (the app is on `to`, an
/// unregistered folder: [`dovetail_api::project::ProjectCommand::AdoptMoved`]). Refused while
/// another Dovetail has the project open. Opens the project's own database, plans and applies
/// the move, and records the Activity note there: the move's one note.
pub fn adopt_moved(
    paths: &Paths,
    project: &str,
    repo: &str,
    to: &Path,
) -> Result<MoveReport, RelocateError> {
    refuse_open(paths, &[project])?;
    let db = Db::open(paths, Some(project))?;
    let found = db
        .get_project(project.to_owned())
        .wait()?
        .ok_or_else(|| ProjectError::UnknownId(project.to_owned()))?;
    let agents = db.load_agents().wait()?;
    let plan = plan_move(&db, paths, &found, &agents, Some(repo), to, false)?;
    let report = apply_move(&db, paths, &plan, &HashSet::new())?;
    record(&db, &report)?;
    Ok(report)
}

/// Posts the move's Activity note in the project's history, from outside the core.
pub fn record(db: &Db, report: &MoveReport) -> Result<(), RelocateError> {
    Ok(note(db, report.summary())?)
}

/// What the stored path holds now; [`RelocateError::NotMoved`] when it is still the repo.
pub(crate) fn old_path_state(
    stored: &Repo,
    to: &Path,
    print: &Fingerprint,
) -> Result<OldPath, RelocateError> {
    let old = &stored.path;
    let meta = match fs::symlink_metadata(old) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(OldPath::Gone),
        Err(source) => {
            return Err(RelocateError::Io {
                path: old.clone(),
                source,
            });
        }
    };
    let resolved = old.canonicalize().ok();
    if meta.file_type().is_symlink() && resolved.as_deref() == Some(to) {
        return Ok(OldPath::LinkToNew);
    }
    let not_moved = || RelocateError::NotMoved {
        repo: stored.name.clone(),
        old: old.clone(),
    };
    let Some(resolved) = resolved else {
        // A dangling symlink holds nothing.
        return Ok(OldPath::Stale);
    };
    if resolved == to {
        return Err(not_moved());
    }
    if projects::git_toplevel(&resolved).as_deref() == Some(resolved.as_path()) {
        let same_dir = projects::identify(&resolved)
            .is_ok_and(|id| id.git_common_dir == stored.git_common_dir);
        let same_repo = fingerprint::fingerprint(&resolved).is_ok_and(|f| f.matches(print));
        if same_dir || same_repo {
            return Err(not_moved());
        }
    }
    Ok(OldPath::Stale)
}

/// The repo's worktrees at their paths after the move (git's list and the agents' records),
/// without the main checkout; then the ones not on disk.
fn worktrees_after(
    project: &Project,
    repo: &Repo,
    agents: &[AgentRow],
    from: &Path,
    to: &Path,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), RelocateError> {
    let mut all: Vec<PathBuf> =
        worktree::listed_worktrees(to).map_err(|source| RelocateError::Worktrees {
            path: to.to_owned(),
            source,
        })?;
    let state = ProjectState::Registered(project.clone());
    for row in agents {
        let Some(wt) = &row.agent.worktree else {
            continue;
        };
        if state
            .repo_of(row, |id| find_row(agents, id))
            .is_some_and(|r| r.id == repo.id)
        {
            all.push(wt.path.clone());
        }
    }
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for path in all {
        let path = rebase(&path, from, to).unwrap_or(path);
        if path == to || found.contains(&path) || missing.contains(&path) {
            continue;
        }
        if path.exists() {
            found.push(path);
        } else {
            missing.push(path);
        }
    }
    Ok((found, missing))
}

fn find_row<'a>(agents: &'a [AgentRow], id: &AgentId) -> Option<&'a AgentRow> {
    agents.iter().find(|r| r.agent.id == *id)
}

/// Where a row's own session runs ([`ProjectState::session_cwd`], as the core has it); `None`
/// for a subagent (it runs in its parent's session) and a tangent (Tangents' folder never
/// moves).
fn session_folder(
    row: &AgentRow,
    agents: &[AgentRow],
    project: &ProjectState,
    paths: &Paths,
) -> Option<PathBuf> {
    if matches!(
        row.agent.kind,
        AgentKind::Subagent { .. } | AgentKind::Tangent
    ) {
        return None;
    }
    Some(project.session_cwd(paths, &row.agent, || {
        project.repo_of(row, |id| find_row(agents, id))
    }))
}

/// The recorded symlinks of `worktrees` that point under `from`.
fn links_to_repoint(
    paths: &Paths,
    project: &str,
    worktrees: &[PathBuf],
    from: &Path,
    to: &Path,
) -> Vec<Relink> {
    let mut out = Vec::new();
    for wt in worktrees {
        let Some(name) = wt.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        for rel in worktree::our_links(paths, project, name) {
            let link = wt.join(&rel);
            let Ok(target) = fs::read_link(&link) else {
                continue;
            };
            if let Some(new) = rebase(&target, from, to) {
                out.push(Relink {
                    link,
                    from: target,
                    to: new,
                });
            }
        }
    }
    out
}

/// Carries out `plan`. The registry is updated first; when that fails nothing has changed.
/// Every later step that fails is listed in [`MoveReport::problems`] and the rest go on: each
/// can be redone (`git worktree repair` is safe to re-run). `db` has the project's `state.db`
/// open. Worktrees in `<repo>/.worktrees/` came along with the folder; legacy ones under the
/// data folder stay put; one repair from the new main checkout fixes both. The Activity note is
/// the caller's to post ([`MoveReport::summary`]).
///
/// `running` are the agents of `plan.agents` whose sessions still run (always empty from the
/// CLI, which refuses while Dovetail is open). Their Claude Code folder is never touched under a
/// live writer, nor is any folder one of them shares: those agents get only their `.claude.json`
/// entry now, and their transcript follows at their next start (the core's launch).
pub fn apply_move(
    db: &Db,
    paths: &Paths,
    plan: &MovePlan,
    running: &HashSet<AgentId>,
) -> Result<MoveReport, RelocateError> {
    let project = db
        .move_repo(
            plan.project.clone(),
            plan.repo.id,
            NewRepo {
                name: plan.repo.name.clone(),
                path: plan.to.clone(),
                git_common_dir: plan.git_common_dir.clone(),
                fingerprint: Some(plan.fingerprint.clone()),
            },
            plan.working_dir.as_ref().map(|(_, new)| new.clone()),
        )
        .wait()?;
    let mut problems = Vec::new();

    let repaired = match worktree::repair(&plan.to, &plan.worktrees) {
        Ok(()) => plan.worktrees.len(),
        Err(e) => {
            problems.push(format!(
                "repairing the worktrees ({e}): run `git worktree repair` in {}",
                plan.to.display()
            ));
            0
        }
    };

    let mut relinked = 0;
    for wt in &plan.worktrees {
        let Some(name) = wt.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        match worktree::repoint_links(paths, &plan.project, name, wt, &plan.from, &plan.to) {
            Ok(n) => relinked += n,
            Err(e) => problems.push(format!("re-pointing the symlinks in {}: {e}", wt.display())),
        }
    }

    // Read again rather than trust the plan's copy: the user may have saved it since.
    let mut recipe_keys = Vec::new();
    if let Some((file, _)) = &plan.recipe {
        let rewritten =
            fs::read_to_string(file).map(|text| recipe::rewrite_paths(&text, &plan.from, &plan.to));
        match rewritten {
            Ok(Some((text, keys))) => match fs::write(file, text) {
                Ok(()) => recipe_keys = keys,
                Err(e) => problems.push(format!("writing {}: {e}", file.display())),
            },
            Ok(None) => {}
            Err(e) => problems.push(format!("reading {}: {e}", file.display())),
        }
    }

    // A folder shared with a running agent waits as a whole (side chats share the repo's).
    let live_folders: Vec<(&Path, &Path)> = plan
        .agents
        .iter()
        .filter(|a| running.contains(&a.agent))
        .filter_map(|a| Some((a.claude_home.as_deref()?, a.from.as_path())))
        .collect();
    let mut agents = Vec::new();
    let mut carried = Vec::new();
    let mut later = Vec::new();
    for agent in &plan.agents {
        let mut agent = agent.clone();
        let waits = agent
            .claude_home
            .as_deref()
            .is_some_and(|home| live_folders.contains(&(home, agent.from.as_path())));
        if waits && let Some(home) = &agent.claude_home {
            if let Err(e) = carry::carry_claude_entry(home, &agent.from, &agent.to) {
                problems.push(format!(
                    "copying {}'s Claude Code settings: {e}",
                    agent.name
                ));
            }
            if agent.agent.0 == crate::engine::COORDINATOR {
                problems.push(format!(
                    "{} was still running, so its Claude Code state stays filed under {}",
                    agent.name,
                    agent.from.display()
                ));
            } else {
                later.push(agent.name.clone());
            }
        } else if let Some(home) = &agent.claude_home {
            match carry::carry_claude_state(home, &agent.from, &agent.to) {
                Ok(report) => {
                    if !report.clashes.is_empty() {
                        problems.push(format!(
                            "{}'s Claude Code files {}",
                            agent.name,
                            clash_note(&report)
                        ));
                    }
                    agent.transcript = agent
                        .transcript
                        .as_deref()
                        .map(|t| report.carried(t).unwrap_or_else(|| t.to_owned()));
                    carried.push(report);
                }
                Err(e) => {
                    problems.push(format!("carrying {}'s Claude Code state: {e}", agent.name))
                }
            }
        }
        agents.push(agent);
    }
    // The repo path's own folder: no agent here runs in it, so none can be writing to it.
    let mut folders = 0;
    for folder in &plan.repo_folders {
        match carry::carry_claude_state(&folder.home, &plan.from, &plan.to) {
            Ok(report) => {
                if !report.clashes.is_empty() {
                    problems.push(format!("Claude Code files {}", clash_note(&report)));
                }
                folders += 1;
                carried.push(report);
            }
            Err(e) => problems.push(format!(
                "carrying Claude Code folder {}: {e}",
                folder.from.display()
            )),
        }
    }
    if let Err(e) = db
        .rewrite_agent_paths(plan.from.clone(), plan.to.clone(), carried)
        .wait()
    {
        problems.push(format!("updating the agents' paths: {e}"));
    }

    Ok(MoveReport {
        project,
        repo: plan.repo.name.clone(),
        from: plan.from.clone(),
        to: plan.to.clone(),
        repaired,
        relinked,
        recipe_keys,
        agents,
        folders,
        working_dir: plan.working_dir.clone(),
        problems,
        later,
        old_link: (plan.old_path == OldPath::LinkToNew).then(|| plan.from.clone()),
    })
}

/// Removes the symlink a move left at `path`, only when it resolves to `to`, the moved repo's
/// new path. A real folder, or a link to anything else (another registered repo included), is
/// never touched.
pub fn remove_old_link(path: &Path, to: &Path) -> Result<(), RelocateError> {
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = path.canonicalize().ok();
    let to_moved = is_link && target.is_some() && target == to.canonicalize().ok();
    if !to_moved {
        return Err(RelocateError::NotALink {
            link: path.to_owned(),
            to: to.to_owned(),
        });
    }
    fs::remove_file(path).map_err(|source| RelocateError::Io {
        path: path.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(root: &str) -> Fingerprint {
        Fingerprint {
            root_commits: vec![root.into()],
            remotes: Vec::new(),
        }
    }

    fn project(id: &str, path: &Path, fp: Option<Fingerprint>) -> Project {
        let mut p = Project::with_repo(id, id, path.to_owned(), path.join(".git"));
        p.repos[0].fingerprint = fp;
        p
    }

    fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    #[test]
    fn one_match_when_the_old_path_is_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("new");
        let projects = [
            project("a", &tmp.path().join("gone"), Some(print("r1"))),
            project("b", &tmp.path().join("gone2"), Some(print("r2"))),
        ];
        let found = find_moved(&projects, &to, &print("r1"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].project.id, "a");
        assert_eq!(found[0].old_path, tmp.path().join("gone"));
    }

    #[test]
    fn two_matches_are_both_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = [
            project("a", &tmp.path().join("g1"), Some(print("r1"))),
            project("b", &tmp.path().join("g2"), Some(print("r1"))),
        ];
        assert_eq!(
            find_moved(&projects, &tmp.path().join("n"), &print("r1")).len(),
            2
        );
    }

    #[test]
    fn no_fingerprint_no_match() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = [project("a", &tmp.path().join("g"), None)];
        assert!(find_moved(&projects, &tmp.path().join("n"), &print("r1")).is_empty());
    }

    #[test]
    fn a_folder_without_the_repo_or_with_another_repo_is_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let plain = tmp.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let other = tmp.path().join("other");
        init(&other);
        let fp = Some(print("r1"));
        let mut foreign = project("other", &other, fp.clone());
        foreign.repos[0].git_common_dir = tmp.path().join("elsewhere/.git");
        let projects = [project("plain", &plain, fp), foreign];
        // `other` holds a different repo (not the stored git dir, no shared root); `plain`
        // holds no repo.
        assert_eq!(
            find_moved(&projects, &tmp.path().join("new"), &print("r1")).len(),
            2
        );
    }

    /// Only a symlink to the moved repo's new path is removed: a link to another (registered)
    /// repo, or a real folder, is refused and left.
    #[test]
    fn only_a_link_to_the_moved_repo_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let moved = tmp.path().join("moved");
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let to_other = tmp.path().join("old");
        std::os::unix::fs::symlink(&other, &to_other).unwrap();
        assert!(matches!(
            remove_old_link(&to_other, &moved),
            Err(RelocateError::NotALink { .. })
        ));
        assert!(std::fs::symlink_metadata(&to_other).is_ok());
        assert!(matches!(
            remove_old_link(&other, &other),
            Err(RelocateError::NotALink { .. })
        ));
        assert!(other.is_dir());

        let to_moved = tmp.path().join("old2");
        std::os::unix::fs::symlink(&moved, &to_moved).unwrap();
        remove_old_link(&to_moved, &moved).unwrap();
        assert!(std::fs::symlink_metadata(&to_moved).is_err());
        assert!(moved.is_dir());
    }

    #[test]
    fn a_symlink_to_the_new_path_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("new");
        std::fs::create_dir_all(&to).unwrap();
        let to = to.canonicalize().unwrap();
        let old = tmp.path().join("old");
        std::os::unix::fs::symlink(&to, &old).unwrap();
        let projects = [project("a", &old, Some(print("r1")))];
        assert_eq!(find_moved(&projects, &to, &print("r1")).len(), 1);
    }
}
