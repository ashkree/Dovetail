//! Slice worktrees: creation for the `WorktreeCreate` hook, recipe setup, inspection and removal.
//!
//! Layout (ADR 0034): a worktree named `<name>` lives at `<main checkout>/.worktrees/<name>` on
//! branch `dovetail/<name>`, anchored to the repo's main checkout so worktrees never nest.
//! `.worktrees/` is listed in `<git common dir>/info/exclude`; no tracked file is touched.
//! Slices are named after the slice; subagent worktrees are named `agent-<id>` (so their branch
//! is `dovetail/agent-<id>`). Worktrees made before ADR 0034 sit at
//! `Paths::worktrees(project)/<name>` ([`legacy_worktree_path`]) until `dovetail worktrees
//! migrate` moves them; every function here works with either layout ([`locate`]).
//!
//! Setup state lives in the directory `Paths::setup_state(project, name)`:
//! `state.json` ([`SetupState`]), `setup.log` (output of the setup commands) and `links`
//! (one symlink path per line, relative to the worktree, so inspect and remove know which
//! untracked entries are ours).
//!
//! All git work goes through the `git` CLI.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use dovetail_platform::proc;
use serde::{Deserialize, Serialize};

use crate::paths::Paths;
use crate::recipe::Recipe;

/// Prefix of every branch Dovetail creates.
pub const BRANCH_PREFIX: &str = "dovetail/";
/// Name prefix that marks a subagent worktree (symlinks, no setup).
pub const SUBAGENT_PREFIX: &str = "agent-";
/// The folder in a repo's main checkout that holds its worktrees (ADR 0034).
pub const WORKTREES_DIR: &str = ".worktrees";

/// Errors from worktree operations.
#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    /// The name cannot be used as a directory and branch name.
    #[error("invalid worktree name {0:?}")]
    InvalidName(String),
    /// A git command failed.
    #[error("git {args} failed: {stderr}")]
    Git {
        /// The arguments, space-joined.
        args: String,
        /// Trimmed stderr.
        stderr: String,
    },
    /// Filesystem or process error.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The cause.
        source: std::io::Error,
    },
    /// A setup command failed.
    #[error("worktree setup failed ({reason}); log: {}", .log.display())]
    SetupFailed {
        /// Which command failed and how.
        reason: String,
        /// The setup log.
        log: PathBuf,
    },
    /// Removal refused: the worktree has uncommitted or unpushed work and was not confirmed.
    #[error("worktree has unsaved work (uncommitted: {}, unpushed commits: {})", .0.uncommitted.len(), .0.unpushed_commits)]
    Unsafe(Box<Inspection>),
    /// The state file could not be written.
    #[error("setup state {path}: {message}")]
    State {
        /// The state file.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
    /// `.worktrees/` could not be added to the repo's `info/exclude`.
    #[error("hiding .worktrees/ from git: {0}")]
    Exclude(String),
    /// A git command succeeded but printed something we could not parse.
    #[error("git {args} printed {output:?}, expected a count")]
    UnexpectedOutput {
        /// The command, space-joined.
        args: String,
        /// Trimmed stdout.
        output: String,
    },
}

/// Parses the `--count` output of `git rev-list`. Garbage is an error, never 0: a 0 would make
/// unsaved work look absent and let cleanup delete it.
pub(crate) fn parse_count(output: &str) -> Result<usize, WorktreeError> {
    output
        .trim()
        .parse()
        .map_err(|_| WorktreeError::UnexpectedOutput {
            args: "rev-list --count".to_owned(),
            output: output.trim().to_owned(),
        })
}

fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> WorktreeError {
    let context = context.into();
    move |source| WorktreeError::Io { context, source }
}

/// What kind of session the worktree is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A slice session: symlinks and recipe setup.
    Slice,
    /// A subagent: symlinks only, to stay fast (B12).
    Subagent,
}

impl Kind {
    /// Subagent worktrees are named `agent-<id>`; everything else is a slice.
    pub fn from_name(name: &str) -> Self {
        if name.starts_with(SUBAGENT_PREFIX) {
            Kind::Subagent
        } else {
            Kind::Slice
        }
    }
}

/// Progress of setup for one worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStatus {
    /// Setup commands are executing (or were interrupted: see `pid`).
    Running,
    /// Every setup command succeeded.
    Done,
    /// A setup command failed.
    Failed,
}

/// Contents of `state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupState {
    /// Where setup stands.
    pub status: SetupStatus,
    /// Process that runs setup, to tell a live run from an interrupted one.
    pub pid: u32,
    /// The setup log.
    pub log: PathBuf,
    /// Failure reason, when `status` is `Failed`.
    #[serde(default)]
    pub error: Option<String>,
}

/// Input to [`create`].
#[derive(Debug, Clone)]
pub struct CreateRequest {
    /// Project id.
    pub project: String,
    /// Worktree name: the slice name, or `agent-<id>` for a subagent.
    pub name: String,
    /// Directory git runs in and whose `HEAD` the branch starts from: the main checkout for a
    /// slice, the parent's worktree for a subagent.
    pub cwd: PathBuf,
    /// The project's recipe.
    pub recipe: Recipe,
}

/// Result of [`create`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    /// The worktree path (what the hook prints).
    pub path: PathBuf,
    /// The branch, `dovetail/<name>`.
    pub branch: String,
    /// The setup log, when the recipe has setup commands and this is a slice.
    pub setup_log: Option<PathBuf>,
}

/// State of a worktree, from [`inspect`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inspection {
    /// Whether the worktree directory exists.
    pub exists: bool,
    /// Whether the `dovetail/<name>` branch exists.
    pub branch_exists: bool,
    /// Uncommitted entries (git status entries), excluding our own symlinks.
    pub uncommitted: Vec<String>,
    /// Commits not pushed: ahead of upstream, or, with no upstream, on no remote and not in the
    /// main checkout's `HEAD`.
    pub unpushed_commits: usize,
    /// Whether the branch has an upstream.
    pub has_upstream: bool,
}

impl Inspection {
    /// True when removal needs no confirmation.
    pub fn is_clean(&self) -> bool {
        self.uncommitted.is_empty() && self.unpushed_commits == 0
    }
}

/// Branch name for a worktree name.
pub fn branch_name(name: &str) -> String {
    format!("{BRANCH_PREFIX}{name}")
}

/// The project key a worktree path was made under (`<data>/projects/<key>/worktrees/<name>`),
/// so a worktree made before registration is found where it is.
pub fn project_of(paths: &Paths, worktree: &Path) -> Option<String> {
    let rest = worktree.strip_prefix(paths.data.join("projects")).ok()?;
    let mut parts = rest.components();
    let key = parts.next()?.as_os_str().to_string_lossy().into_owned();
    (parts.next()?.as_os_str() == "worktrees").then_some(key)
}

/// Where a new worktree `name` of the repo whose main checkout is `main` goes (ADR 0034).
pub fn worktree_path(main: &Path, name: &str) -> PathBuf {
    main.join(WORKTREES_DIR).join(name)
}

/// Where worktree `name` was made before ADR 0034: under Dovetail's data folder.
pub fn legacy_worktree_path(paths: &Paths, project: &str, name: &str) -> PathBuf {
    paths.worktrees(project).join(name)
}

/// Where worktree `name` of the repo whose main checkout is `main` is now: in `.worktrees/` when
/// that folder exists, else in the legacy folder when a worktree is there (not migrated yet),
/// else where a new one goes.
pub fn locate(paths: &Paths, project: &str, name: &str, main: &Path) -> PathBuf {
    let new = worktree_path(main, name);
    let legacy = legacy_worktree_path(paths, project, name);
    if !new.exists() && legacy.join(".git").exists() {
        legacy
    } else {
        new
    }
}

/// Reject names that are unsafe as a directory or branch component.
pub fn validate_name(name: &str) -> Result<(), WorktreeError> {
    let ok = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with(['.', '-'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(WorktreeError::InvalidName(name.to_owned()))
    }
}

pub(crate) fn git<I, S>(dir: &Path, args: I) -> Result<String, WorktreeError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<S> = args.into_iter().collect();
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(io("running git"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(WorktreeError::Git {
            args: args
                .iter()
                .map(|a| a.as_ref().to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

pub(crate) fn git_ok<I, S>(dir: &Path, args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The worktrees `git worktree list` names for the repository at `repo`, main checkout first.
pub fn listed_worktrees(repo: &Path) -> Result<Vec<PathBuf>, WorktreeError> {
    let out = git(repo, ["worktree", "list", "--porcelain"])?;
    Ok(out
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect())
}

/// Why the worktree at `wt` is locked (`git worktree lock`), if it is: `Some("")` when locked
/// without a reason. `main` is any checkout of its repo.
pub fn locked_reason(main: &Path, wt: &Path) -> Result<Option<String>, WorktreeError> {
    let out = git(main, ["worktree", "list", "--porcelain"])?;
    let wanted = wt.canonicalize().unwrap_or_else(|_| wt.to_owned());
    for block in out.split("\n\n") {
        let mut lines = block.lines();
        let Some(path) = lines.next().and_then(|l| l.strip_prefix("worktree ")) else {
            continue;
        };
        let path = Path::new(path);
        if path != wt && path.canonicalize().ok().as_deref() != Some(&wanted) {
            continue;
        }
        return Ok(lines.find_map(|l| {
            l.strip_prefix("locked")
                .map(|reason| reason.trim_start().to_owned())
        }));
    }
    Ok(None)
}

/// Moves the worktree at `from` to `to` with `git worktree move` (uncommitted changes and
/// untracked files go with it), then `git worktree repair` so both sides' links agree. `main` is
/// the repo's main checkout. `to`'s parent is created; `to` itself must not exist.
pub fn move_worktree(main: &Path, from: &Path, to: &Path) -> Result<(), WorktreeError> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(io(format!("creating {}", dir.display())))?;
    }
    git(
        main,
        [
            OsStr::new("worktree"),
            "move".as_ref(),
            from.as_os_str(),
            to.as_os_str(),
        ],
    )?;
    repair(main, &[to.to_owned()])
}

/// Re-points the symlinks Dovetail made in worktree `name` (now at `wt`) whose target was at or
/// under `old`, to the same place under `new`. Links into the main checkout, the usual case,
/// are left alone. Returns how many were changed.
pub fn repoint_links(
    paths: &Paths,
    project: &str,
    name: &str,
    wt: &Path,
    old: &Path,
    new: &Path,
) -> Result<usize, WorktreeError> {
    let mut changed = 0;
    for rel in our_links(paths, project, name) {
        let link = wt.join(&rel);
        let Ok(target) = fs::read_link(&link) else {
            continue;
        };
        let Some(moved) = crate::session::carry::rebase(&target, old, new) else {
            continue;
        };
        fs::remove_file(&link).map_err(io(format!("removing {}", link.display())))?;
        std::os::unix::fs::symlink(&moved, &link)
            .map_err(io(format!("linking {}", link.display())))?;
        changed += 1;
    }
    Ok(changed)
}

/// Moves worktree `name`'s setup state from key `from` to key `to` (a worktree made before
/// registration, under `new-<pid>`, now in `.worktrees/`). A state already under `to` stays.
pub fn move_setup_state(
    paths: &Paths,
    from: &str,
    to: &str,
    name: &str,
) -> Result<bool, WorktreeError> {
    let src = paths.setup_state(from, name);
    let dst = paths.setup_state(to, name);
    if from == to || !src.exists() || dst.exists() {
        return Ok(false);
    }
    fs::create_dir_all(paths.setup_root(to)).map_err(io("creating setup state dir"))?;
    fs::rename(&src, &dst).map_err(io(format!("moving {}", src.display())))?;
    Ok(true)
}

/// `git worktree repair <worktrees…>` from the main checkout `repo`: after the main checkout or
/// the worktrees moved, each worktree and the repo point at each other again (ADR 0033). Safe to
/// run again.
pub fn repair(repo: &Path, worktrees: &[PathBuf]) -> Result<(), WorktreeError> {
    if worktrees.is_empty() {
        return Ok(());
    }
    git(
        repo,
        ["worktree", "repair"]
            .into_iter()
            .map(OsStr::new)
            .chain(worktrees.iter().map(|w| w.as_os_str())),
    )
    .map(|_| ())
}

/// The main checkout of the repository that contains `dir` (which may be one of its worktrees).
/// The same rule as project identity: this is [`crate::projects::identify`].
pub fn main_checkout(dir: &Path) -> Result<PathBuf, WorktreeError> {
    crate::projects::identify(dir)
        .map(|identity| identity.repo_path)
        .map_err(|e| WorktreeError::Git {
            args: "rev-parse --path-format=absolute --git-common-dir".into(),
            stderr: e.to_string(),
        })
}

struct StatePaths {
    dir: PathBuf,
    state: PathBuf,
    log: PathBuf,
    links: PathBuf,
}

fn state_paths(paths: &Paths, project: &str, name: &str) -> StatePaths {
    let dir = paths.setup_state(project, name);
    StatePaths {
        state: dir.join("state.json"),
        log: dir.join("setup.log"),
        links: dir.join("links"),
        dir,
    }
}

fn read_state(path: &Path) -> Option<SetupState> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// What the `WorktreeCreate` hook reports when it finishes (`hook.json` in the setup state
/// directory). The core removes it before launching a slice and waits for it, so it knows the
/// worktree is ready, or failed, before it sends the first prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookOutcome {
    /// The worktree path, on success.
    pub path: Option<PathBuf>,
    /// What went wrong, on failure.
    pub error: Option<String>,
}

/// Where the hook writes its [`HookOutcome`].
pub fn hook_outcome_path(paths: &Paths, project: &str, name: &str) -> PathBuf {
    state_paths(paths, project, name).dir.join("hook.json")
}

/// Records the hook's outcome (called by `dovetail hook worktree-create`).
pub fn write_hook_outcome(
    paths: &Paths,
    project: &str,
    name: &str,
    outcome: &HookOutcome,
) -> Result<(), WorktreeError> {
    let path = hook_outcome_path(paths, project, name);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io(format!("creating {}", dir.display())))?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(outcome).map_err(|e| WorktreeError::State {
        path: path.clone(),
        message: e.to_string(),
    })?;
    fs::write(&tmp, bytes).map_err(io(format!("writing {}", tmp.display())))?;
    fs::rename(&tmp, &path).map_err(io(format!("writing {}", path.display())))
}

/// Reads the hook's outcome, if it has finished.
pub fn read_hook_outcome(paths: &Paths, project: &str, name: &str) -> Option<HookOutcome> {
    serde_json::from_slice(&fs::read(hook_outcome_path(paths, project, name)).ok()?).ok()
}

/// Forgets an earlier outcome, before a new launch.
pub fn clear_hook_outcome(paths: &Paths, project: &str, name: &str) {
    // Nothing there is the usual case.
    let _ = fs::remove_file(hook_outcome_path(paths, project, name));
}

fn write_state(path: &Path, state: &SetupState) -> Result<(), WorktreeError> {
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(state).map_err(|e| WorktreeError::State {
        path: path.to_owned(),
        message: e.to_string(),
    })?;
    fs::write(&tmp, bytes).map_err(io(format!("writing {}", tmp.display())))?;
    fs::rename(&tmp, path).map_err(io(format!("writing {}", path.display())))
}

/// Whether another process `pid` exists. One that cannot be checked counts as alive, so a setup
/// that may be running is never started a second time.
pub(crate) fn pid_alive(pid: u32) -> bool {
    pid != std::process::id()
        && proc::is_alive(pid).unwrap_or_else(|e| {
            tracing::warn!("checking a worktree's setup: {e}");
            true
        })
}

pub(crate) fn branch_exists(repo: &Path, branch: &str) -> bool {
    git_ok(
        repo,
        [
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

/// Create the worktree for `req` (or return the existing one), symlink the recipe's paths, and
/// run setup for slices. Idempotent: a repeat call after completed setup returns at once; an
/// interrupted or failed setup runs again.
pub fn create(paths: &Paths, req: &CreateRequest) -> Result<Created, WorktreeError> {
    validate_name(&req.name)?;
    let kind = Kind::from_name(&req.name);
    let repo = main_checkout(&req.cwd)?;
    let path = locate(paths, &req.project, &req.name, &repo);
    let branch = branch_name(&req.name);
    let sp = state_paths(paths, &req.project, &req.name);
    fs::create_dir_all(&sp.dir).map_err(io(format!("creating {}", sp.dir.display())))?;

    // Wait for a concurrent live setup of the same worktree instead of racing it.
    while let Some(s) = read_state(&sp.state) {
        if s.status == SetupStatus::Running && pid_alive(s.pid) {
            std::thread::sleep(Duration::from_millis(500));
        } else {
            break;
        }
    }

    if !path.join(".git").exists() {
        hide_worktrees(&repo, &path)?;
        git(&repo, ["worktree", "prune"])?;
        if branch_exists(&repo, &branch) {
            git(
                &repo,
                [
                    OsStr::new("worktree"),
                    "add".as_ref(),
                    path.as_os_str(),
                    branch.as_ref(),
                ],
            )?;
        } else {
            git(
                &req.cwd,
                [
                    OsStr::new("worktree"),
                    "add".as_ref(),
                    "-b".as_ref(),
                    branch.as_ref(),
                    path.as_os_str(),
                    "HEAD".as_ref(),
                ],
            )?;
        }
    }

    let links = link_paths(&repo, &path, &req.recipe.worktree.symlink)?;
    if !links.is_empty() {
        let text: String = links.iter().map(|l| format!("{}\n", l.display())).collect();
        fs::write(&sp.links, text).map_err(io("recording symlinks"))?;
    }

    if kind == Kind::Slice && !req.recipe.worktree.setup.is_empty() {
        run_setup(&path, &req.recipe, &sp.state, &sp.log)?;
        Ok(Created {
            path,
            branch,
            setup_log: Some(sp.log),
        })
    } else {
        Ok(Created {
            path,
            branch,
            setup_log: None,
        })
    }
}

/// Before a worktree is made at `path`: its folder exists and git does not show it.
pub(crate) fn hide_worktrees(repo: &Path, path: &Path) -> Result<(), WorktreeError> {
    crate::projects::ensure_git_exclude(repo, crate::projects::WORKTREES_EXCLUDE)
        .map_err(|e| WorktreeError::Exclude(e.to_string()))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io(format!("creating {}", dir.display())))?;
    }
    Ok(())
}

/// The recipe's links and setup for the code copy `name` at `wt`. Setup runs for every job, since
/// what the last job left may be out of date; its commands are safe to run again.
pub(crate) fn link_and_set_up(
    paths: &Paths,
    project: &str,
    name: &str,
    repo: &Path,
    wt: &Path,
    recipe: &Recipe,
) -> Result<(), WorktreeError> {
    let sp = state_paths(paths, project, name);
    fs::create_dir_all(&sp.dir).map_err(io(format!("creating {}", sp.dir.display())))?;
    let links = link_paths(repo, wt, &recipe.worktree.symlink)?;
    let text: String = links.iter().map(|l| format!("{}\n", l.display())).collect();
    fs::write(&sp.links, text).map_err(io("recording symlinks"))?;
    if recipe.worktree.setup.is_empty() {
        return Ok(());
    }
    match fs::remove_file(&sp.state) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(io("forgetting the last setup")(e));
        }
        _ => {}
    }
    run_setup(wt, recipe, &sp.state, &sp.log)
}

/// The folder name of an agent's worktree, which its recorded links and setup state go by. A
/// slice's is the slice's own name; an area's and a reviewer's is the code copy's.
pub(crate) fn name_of(agent: &dovetail_api::agents::agent::Agent) -> String {
    agent
        .worktree
        .as_ref()
        .and_then(|w| w.path.file_name())
        .map_or_else(|| agent.name.clone(), |n| n.to_string_lossy().into_owned())
}

/// Symlink each recipe path from the main checkout into the worktree. Returns the relative paths
/// of links that exist afterwards. Missing sources and occupied destinations are skipped.
fn link_paths(repo: &Path, wt: &Path, wanted: &[PathBuf]) -> Result<Vec<PathBuf>, WorktreeError> {
    let mut made = Vec::new();
    for rel in wanted {
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        let src = repo.join(rel);
        let dst = wt.join(rel);
        if fs::symlink_metadata(&src).is_err() {
            continue;
        }
        match fs::symlink_metadata(&dst) {
            Ok(m) if m.file_type().is_symlink() => made.push(rel.clone()),
            Ok(_) => {}
            Err(_) => {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(io(format!("creating {}", parent.display())))?;
                }
                std::os::unix::fs::symlink(&src, &dst)
                    .map_err(io(format!("linking {}", dst.display())))?;
                made.push(rel.clone());
            }
        }
    }
    Ok(made)
}

fn run_setup(
    wt: &Path,
    recipe: &Recipe,
    state_file: &Path,
    log: &Path,
) -> Result<(), WorktreeError> {
    if matches!(read_state(state_file), Some(s) if s.status == SetupStatus::Done) {
        return Ok(());
    }
    let mut state = SetupState {
        status: SetupStatus::Running,
        pid: std::process::id(),
        log: log.to_owned(),
        error: None,
    };
    write_state(state_file, &state)?;
    let logf = fs::File::create(log).map_err(io("creating setup log"))?;
    let envs: BTreeMap<String, String> = recipe.env_for(wt);
    for cmd in &recipe.worktree.setup {
        let out = logf.try_clone().map_err(io("cloning log handle"))?;
        let err = logf.try_clone().map_err(io("cloning log handle"))?;
        {
            use std::io::Write;
            let mut w = &logf;
            // Best effort: a failed log line must not fail setup.
            let _ = writeln!(w, "$ {cmd}");
        }
        let mut command = Command::new("sh");
        dovetail_platform::window::keep_from(&mut command);
        let status = command
            .arg("-c")
            .arg(cmd)
            .current_dir(wt)
            .envs(&envs)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .status();
        let failure = match status {
            Ok(s) if s.success() => None,
            Ok(s) => Some(format!("`{cmd}` exited with {s}")),
            Err(e) => Some(format!("`{cmd}` could not start: {e}")),
        };
        if let Some(reason) = failure {
            state.status = SetupStatus::Failed;
            state.error = Some(reason.clone());
            write_state(state_file, &state)?;
            return Err(WorktreeError::SetupFailed {
                reason,
                log: log.to_owned(),
            });
        }
    }
    state.status = SetupStatus::Done;
    write_state(state_file, &state)
}

/// Moves the setup state of worktrees made before registration from the folder's key `from` to
/// the new project id `to`. A worktree in `.worktrees/` does not name its key in its path (a
/// legacy one did, see [`project_of`]), so its state has to follow the key. Best effort: a
/// worktree whose setup is still running, a legacy one, or one whose name is taken under `to`,
/// stays.
pub fn adopt_setup_state(paths: &Paths, from: &str, to: &str) {
    if from == to {
        return;
    }
    let Ok(entries) = fs::read_dir(paths.setup_root(from)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let sp = state_paths(paths, from, &name);
        let running = read_state(&sp.state)
            .is_some_and(|s| s.status == SetupStatus::Running && pid_alive(s.pid));
        // A legacy worktree keeps reading its state under the key in its path.
        let legacy = legacy_worktree_path(paths, from, &name).exists();
        if running || legacy {
            continue;
        }
        if let Err(e) = move_setup_state(paths, from, to, &name) {
            tracing::warn!(worktree = %name, "moving its setup state to {to}: {e}");
        }
    }
}

/// Read the recorded setup state, if any.
pub fn setup_state(paths: &Paths, project: &str, name: &str) -> Option<SetupState> {
    read_state(&state_paths(paths, project, name).state)
}

fn recorded_links(links_file: &Path) -> Vec<PathBuf> {
    fs::read_to_string(links_file)
        .map(|t| t.lines().map(PathBuf::from).collect())
        .unwrap_or_default()
}

/// Report uncommitted changes, unpushed commits and branch existence of worktree `name` at `wt`
/// (its stored path, in either layout). `repo` is any checkout of the project (normally the main
/// one).
pub fn inspect(
    paths: &Paths,
    project: &str,
    name: &str,
    wt: &Path,
    repo: &Path,
) -> Result<Inspection, WorktreeError> {
    validate_name(name)?;
    let branch = branch_name(name);
    let mut out = Inspection {
        exists: wt.join(".git").exists(),
        branch_exists: branch_exists(repo, &branch),
        ..Inspection::default()
    };
    if out.exists {
        let ours = our_links(paths, project, name);
        let status = git(wt, STATUS_ARGS)?;
        out.uncommitted = uncommitted_entries(&status, &ours);
    }
    if out.branch_exists {
        out.has_upstream = git_ok(repo, upstream_check_args(&branch));
        let count = git(repo, unpushed_args(&branch, out.has_upstream))?;
        out.unpushed_commits = parse_count(&count)?;
    }
    Ok(out)
}

/// Arguments of the `git status` whose output [`uncommitted_entries`] reads.
pub(crate) const STATUS_ARGS: [&str; 3] = ["status", "--porcelain", "-z"];

/// The symlinks Dovetail made in worktree `name`, relative to it.
pub(crate) fn our_links(paths: &Paths, project: &str, name: &str) -> Vec<PathBuf> {
    recorded_links(&state_paths(paths, project, name).links)
}

/// The entries of `git status --porcelain -z` output (`XY path`), without the untracked ones
/// that are our own symlinks (`ours`) and without rename sources.
pub(crate) fn uncommitted_entries(status: &str, ours: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    let mut entries = status.split('\0').filter(|e| !e.is_empty());
    while let Some(e) = entries.next() {
        let path = e.get(3..).unwrap_or("");
        if e.starts_with('R') || e.starts_with('C') {
            entries.next(); // rename source
        }
        let is_ours = e.starts_with("??")
            && ours
                .iter()
                .any(|l| Path::new(path.trim_end_matches('/')) == l);
        if !is_ours {
            out.push(e.to_owned());
        }
    }
    out
}

/// Arguments that succeed when `branch` has an upstream.
pub(crate) fn upstream_check_args(branch: &str) -> Vec<String> {
    vec![
        "rev-parse".into(),
        "--verify".into(),
        "--quiet".into(),
        format!("{branch}@{{upstream}}"),
    ]
}

/// Arguments of the `git rev-list --count` that counts `branch`'s unpushed commits.
pub(crate) fn unpushed_args(branch: &str, has_upstream: bool) -> Vec<String> {
    if has_upstream {
        vec![
            "rev-list".into(),
            "--count".into(),
            format!("{branch}@{{upstream}}..{branch}"),
        ]
    } else {
        // Only commits after the branch point count: on no remote, and not in the main
        // checkout's HEAD either (work merged there is safe).
        ["rev-list", "--count", branch, "--not", "--remotes", "HEAD"]
            .map(String::from)
            .to_vec()
    }
}

/// Remove worktree `name` at `wt` (its stored path, in either layout): our symlinks and setup
/// state, `git worktree remove`, then the `dovetail/*` branch. Refuses with
/// [`WorktreeError::Unsafe`] unless the worktree is clean and pushed, or `confirmed` is true.
/// Removing something already gone succeeds.
pub fn remove(
    paths: &Paths,
    project: &str,
    name: &str,
    wt: &Path,
    repo: &Path,
    confirmed: bool,
) -> Result<(), WorktreeError> {
    let report = inspect(paths, project, name, wt, repo)?;
    if !confirmed && !report.is_clean() {
        return Err(WorktreeError::Unsafe(Box::new(report)));
    }
    let sp = state_paths(paths, project, name);
    for rel in recorded_links(&sp.links) {
        let p = wt.join(&rel);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            fs::remove_file(&p).map_err(io(format!("removing {}", p.display())))?;
        }
    }
    if report.exists {
        let mut args = vec![OsStr::new("worktree"), "remove".as_ref()];
        if confirmed {
            args.push("--force".as_ref());
        }
        args.push(wt.as_os_str());
        git(repo, args)?;
    } else if wt.exists() {
        // A directory that is not a worktree (failed create): ours to clean.
        fs::remove_dir_all(wt).map_err(io(format!("removing {}", wt.display())))?;
    }
    git(repo, ["worktree", "prune"])?;
    if report.branch_exists {
        git(repo, ["branch", "-D", &branch_name(name)])?;
    }
    if sp.dir.exists() {
        fs::remove_dir_all(&sp.dir).map_err(io("removing setup state"))?;
    }
    Ok(())
}

/// What [`remove_if_unchanged`] found and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentCleanup {
    /// There was no such worktree or branch: the subagent shared its parent's.
    Absent,
    /// The worktree was unchanged and is gone, with its branch.
    Removed,
    /// The subagent left work behind; nothing was touched.
    Changed {
        /// Uncommitted entries, excluding our symlinks.
        uncommitted: usize,
        /// Commits that exist only on the subagent's branch.
        commits: usize,
    },
}

/// Commits reachable from `branch` and from no other branch or remote: the work done on it.
/// A subagent's branch starts from its parent's `HEAD`, so the parent's own unpushed commits
/// are not counted.
fn own_commits(repo: &Path, branch: &str) -> Result<usize, WorktreeError> {
    // With `--branches` the pattern names the branch without `refs/heads/` (git-rev-list(1)).
    let exclude = format!("--exclude={branch}");
    let count = git(
        repo,
        [
            "rev-list",
            "--count",
            branch,
            "--not",
            exclude.as_str(),
            "--branches",
            "--remotes",
        ],
    )?;
    parse_count(&count)
}

/// Removes a finished subagent's worktree (`agent-<id>`) if it is unchanged: no uncommitted
/// entries besides our symlinks and no commits of its own (digest §6: `WorktreeRemove` does not
/// fire when subagents finish, so Dovetail cleans up). A changed one is left for the parent.
/// `repo` is the main checkout; the worktree is found in either layout ([`locate`]).
pub fn remove_if_unchanged(
    paths: &Paths,
    project: &str,
    name: &str,
    repo: &Path,
) -> Result<SubagentCleanup, WorktreeError> {
    remove_if_unchanged_with(paths, project, name, repo, own_commits)
}

/// [`remove_if_unchanged`] with the commit count injectable, so tests can feed it bad output.
fn remove_if_unchanged_with(
    paths: &Paths,
    project: &str,
    name: &str,
    repo: &Path,
    own_commits: impl Fn(&Path, &str) -> Result<usize, WorktreeError>,
) -> Result<SubagentCleanup, WorktreeError> {
    let wt = locate(paths, project, name, repo);
    let report = inspect(paths, project, name, &wt, repo)?;
    if !report.exists && !report.branch_exists {
        return Ok(SubagentCleanup::Absent);
    }
    let commits = if report.branch_exists {
        own_commits(repo, &branch_name(name))?
    } else {
        0
    };
    if !report.uncommitted.is_empty() || commits > 0 {
        return Ok(SubagentCleanup::Changed {
            uncommitted: report.uncommitted.len(),
            commits,
        });
    }
    // Checked above; the parent's unpushed commits on the branch are not the subagent's work,
    // so `remove`'s own unpushed check would refuse wrongly.
    remove(paths, project, name, &wt, repo, true)?;
    Ok(SubagentCleanup::Removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git")
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A repo with a slice worktree that has an unpushed commit of its own, and a subagent
    /// worktree made from the slice (as the hook does), with `.env` symlinked into both.
    fn scratch() -> (tempfile::TempDir, Paths, PathBuf, PathBuf) {
        // By its real path, as `main_checkout` gives it: macOS's temp folder is behind a symlink.
        let temp = std::env::temp_dir().canonicalize().expect("temp folder");
        let dir = tempfile::tempdir_in(temp).expect("tempdir");
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).expect("repo");
        run_git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a\n").expect("write");
        fs::write(repo.join(".env"), "SECRET=1\n").expect("write");
        fs::write(repo.join(".gitignore"), ".env\n").expect("write");
        run_git(&repo, &["add", "a.txt", ".gitignore"]);
        run_git(&repo, &["commit", "-q", "-m", "init"]);
        let recipe = Recipe {
            worktree: crate::recipe::WorktreeRecipe {
                symlink: vec![PathBuf::from(".env")],
                setup: Vec::new(),
            },
            ..Recipe::default()
        };
        let slice = create(
            &paths,
            &CreateRequest {
                project: "p".into(),
                name: "slice".into(),
                cwd: repo.clone(),
                recipe: recipe.clone(),
            },
        )
        .expect("slice worktree");
        fs::write(slice.path.join("b.txt"), "b\n").expect("write");
        run_git(&slice.path, &["add", "b.txt"]);
        run_git(&slice.path, &["commit", "-q", "-m", "slice work"]);
        let sub = create(
            &paths,
            &CreateRequest {
                project: "p".into(),
                name: "agent-a1".into(),
                cwd: slice.path.clone(),
                recipe,
            },
        )
        .expect("subagent worktree");
        assert!(fs::symlink_metadata(sub.path.join(".env")).is_ok());
        (dir, paths, repo, sub.path)
    }

    #[test]
    fn an_unchanged_subagent_worktree_is_removed_with_its_branch() {
        let (_dir, paths, repo, sub) = scratch();
        let done = remove_if_unchanged(&paths, "p", "agent-a1", &repo).expect("cleanup");
        assert_eq!(done, SubagentCleanup::Removed);
        assert!(!sub.exists());
        assert!(!branch_exists(&repo, "dovetail/agent-a1"));
        // The slice is untouched.
        assert!(branch_exists(&repo, "dovetail/slice"));
        assert!(worktree_path(&repo, "slice").join("b.txt").exists());
    }

    #[test]
    fn a_subagent_worktree_with_work_is_left_alone() {
        let (_dir, paths, repo, sub) = scratch();
        fs::write(sub.join("c.txt"), "c\n").expect("write");
        let found = remove_if_unchanged(&paths, "p", "agent-a1", &repo).expect("cleanup");
        assert_eq!(
            found,
            SubagentCleanup::Changed {
                uncommitted: 1,
                commits: 0
            }
        );
        run_git(&sub, &["add", "c.txt"]);
        run_git(&sub, &["commit", "-q", "-m", "sub work"]);
        let found = remove_if_unchanged(&paths, "p", "agent-a1", &repo).expect("cleanup");
        assert_eq!(
            found,
            SubagentCleanup::Changed {
                uncommitted: 0,
                commits: 1
            }
        );
        assert!(sub.join("c.txt").exists());
    }

    #[test]
    fn an_unparsable_commit_count_keeps_the_worktree() {
        let (_dir, paths, repo, sub) = scratch();
        let found =
            remove_if_unchanged_with(&paths, "p", "agent-a1", &repo, |_, _| parse_count("?\n"));
        assert!(matches!(found, Err(WorktreeError::UnexpectedOutput { .. })));
        assert!(sub.exists());
        assert!(branch_exists(&repo, "dovetail/agent-a1"));
    }

    #[test]
    fn worktrees_go_in_the_main_checkouts_folder_and_it_is_excluded_once() {
        let (_dir, paths, repo, sub) = scratch();
        // The subagent was made from the slice's worktree, yet sits beside it, not inside it.
        assert_eq!(sub, repo.join(".worktrees/agent-a1"));
        assert!(repo.join(".worktrees/slice/b.txt").exists());
        let exclude = fs::read_to_string(repo.join(".git/info/exclude")).expect("exclude");
        assert_eq!(exclude.lines().filter(|l| *l == ".worktrees/").count(), 1);
        // The main checkout does not see them, and no tracked file changed.
        let status = git(&repo, STATUS_ARGS).expect("status");
        assert!(status.is_empty(), "main checkout status: {status:?}");
        assert_eq!(
            fs::read_to_string(repo.join(".gitignore")).expect("ignore"),
            ".env\n"
        );
        // A repeat create (the hook runs on every start) reuses the worktree.
        let again = create(
            &paths,
            &CreateRequest {
                project: "p".into(),
                name: "slice".into(),
                cwd: repo.clone(),
                recipe: Recipe::default(),
            },
        )
        .expect("again");
        assert_eq!(again.path, repo.join(".worktrees/slice"));
        let exclude = fs::read_to_string(repo.join(".git/info/exclude")).expect("exclude");
        assert_eq!(exclude.lines().filter(|l| *l == ".worktrees/").count(), 1);
    }

    #[test]
    fn a_worktree_made_before_adr_0034_is_found_where_it_is() {
        let (_dir, paths, repo, _sub) = scratch();
        let legacy = legacy_worktree_path(&paths, "p", "old");
        fs::create_dir_all(legacy.parent().expect("parent")).expect("dir");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "dovetail/old",
                legacy.to_str().expect("utf-8"),
            ],
        );
        assert_eq!(locate(&paths, "p", "old", &repo), legacy);
        let made = create(
            &paths,
            &CreateRequest {
                project: "p".into(),
                name: "old".into(),
                cwd: repo.clone(),
                recipe: Recipe::default(),
            },
        )
        .expect("reuse");
        assert_eq!(made.path, legacy);
        remove(&paths, "p", "old", &legacy, &repo, false).expect("remove");
        assert!(!legacy.exists());
        assert!(!branch_exists(&repo, "dovetail/old"));
        assert_eq!(
            locate(&paths, "p", "old", &repo),
            worktree_path(&repo, "old")
        );
    }

    #[test]
    fn a_subagent_without_a_worktree_needs_no_cleanup() {
        let (_dir, paths, repo, _sub) = scratch();
        let found = remove_if_unchanged(&paths, "p", "agent-none", &repo).expect("cleanup");
        assert_eq!(found, SubagentCleanup::Absent);
    }

    #[test]
    fn a_worktree_path_names_the_key_it_was_made_under() {
        let paths = Paths {
            data: PathBuf::from("/d"),
            config: PathBuf::from("/c"),
            state: PathBuf::from("/s"),
            runtime: PathBuf::from("/r"),
        };
        let path = legacy_worktree_path(&paths, "new-42", "early");
        assert_eq!(project_of(&paths, &path).as_deref(), Some("new-42"));
        assert_eq!(project_of(&paths, Path::new("/elsewhere/early")), None);
    }
}
