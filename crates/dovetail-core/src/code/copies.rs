//! The project's code copies (ADR 0038 point 7): worktrees that belong to the project and are
//! borrowed for one job at a time. A copy stays between jobs with its build output. Nothing here
//! commits, and nothing takes a copy that holds unsaved work.
//!
//! The parts it shares with slices' worktrees (links, setup, where they live) are in
//! [`super::worktree`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::paths::Paths;
use crate::recipe::Recipe;
use crate::worktree::{self, WorktreeError, git, git_ok};

/// The folder names of code copies start with this; slices may not take them.
pub const COPY_PREFIX: &str = "copy-";
/// The one copy each repo has for now.
pub const COPY_NAME: &str = "copy-1";
/// Longest a fetch may take before the job starts from what is here.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a folder in `.worktrees/` is a code copy, by its name.
pub fn is_copy(name: &str) -> bool {
    name.strip_prefix(COPY_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What a copy is prepared for.
#[derive(Debug, Clone)]
pub struct PrepareRequest {
    /// Project id.
    pub project: String,
    /// The repo's main checkout.
    pub repo: PathBuf,
    /// The job's branch: made if it does not exist, gone on with if it does.
    pub branch: String,
    /// The project's recipe, for this repo.
    pub recipe: Recipe,
}

/// A copy ready for a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The copy.
    pub path: PathBuf,
    /// The commit the job's work starts after.
    pub base: String,
}

/// What a copy holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// Uncommitted entries, without Dovetail's own links.
    pub uncommitted: Vec<String>,
    /// The commit it is at.
    pub commit: String,
    /// Whether that commit is on a branch.
    pub on_branch: bool,
}

impl Held {
    /// Nothing would be lost if the copy went to another job.
    pub fn is_saved(&self) -> bool {
        self.uncommitted.is_empty() && self.on_branch
    }
}

/// Makes the copy of `req.repo` ready for a job: the job's branch from the up-to-date default
/// branch, the recipe's links and setup. Refuses with [`WorktreeError::Unsafe`] when the copy
/// holds work that is not saved on a branch.
pub fn prepare(paths: &Paths, req: &PrepareRequest) -> Result<Prepared, WorktreeError> {
    let repo = worktree::main_checkout(&req.repo)?;
    let path = worktree::worktree_path(&repo, COPY_NAME);
    let fresh = !path.join(".git").exists();
    if !fresh {
        let held = held(paths, &req.project, &path)?;
        if !held.is_saved() {
            return Err(WorktreeError::Unsafe(Box::new(worktree::Inspection {
                exists: true,
                uncommitted: held.uncommitted,
                unpushed_commits: usize::from(!held.on_branch),
                ..worktree::Inspection::default()
            })));
        }
    }
    fetch(&repo);
    let start = start_point(&repo)?;
    let exists = worktree::branch_exists(&repo, &req.branch);
    let path_text = path.to_string_lossy().into_owned();
    if fresh {
        worktree::hide_worktrees(&repo, &path)?;
        git(&repo, ["worktree", "prune"])?;
        if exists {
            git(&repo, ["worktree", "add", &path_text, &req.branch])?;
        } else {
            let args = [
                "worktree",
                "add",
                "--no-track",
                "-b",
                &req.branch,
                &path_text,
                &start,
            ];
            git(&repo, args)?;
        }
    } else if exists {
        git(&path, ["switch", &req.branch])?;
    } else {
        git(&path, ["switch", "--no-track", "-c", &req.branch, &start])?;
    }
    worktree::link_and_set_up(paths, &req.project, COPY_NAME, &repo, &path, &req.recipe)?;
    let base = git(&path, ["merge-base", "HEAD", &start])?
        .trim()
        .to_owned();
    Ok(Prepared { path, base })
}

/// What the copy at `path` holds now.
pub fn held(paths: &Paths, project: &str, path: &Path) -> Result<Held, WorktreeError> {
    let ours = worktree::our_links(paths, project, COPY_NAME);
    let status = git(path, worktree::STATUS_ARGS)?;
    let commit = git(path, ["rev-parse", "HEAD"])?.trim().to_owned();
    let refs = git(
        path,
        [
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            "HEAD",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    Ok(Held {
        uncommitted: worktree::uncommitted_entries(&status, &ours),
        commit,
        on_branch: !refs.trim().is_empty(),
    })
}

/// Whether the work in the copy at `path` has commits after `base`.
pub fn has_commits(path: &Path, base: &str) -> Result<bool, WorktreeError> {
    let count = git(path, ["rev-list", "--count", &format!("{base}..HEAD")])?;
    Ok(worktree::parse_count(&count)? > 0)
}

/// Hands the copy at `path` back: it lets go of its branch, and a `dovetail/` branch whose work
/// is on the default branch goes. Refuses when it holds work that is not saved.
pub fn release(paths: &Paths, project: &str, path: &Path) -> Result<(), WorktreeError> {
    let held = held(paths, project, path)?;
    if !held.is_saved() {
        return Err(WorktreeError::Unsafe(Box::new(worktree::Inspection {
            exists: true,
            uncommitted: held.uncommitted,
            unpushed_commits: usize::from(!held.on_branch),
            ..worktree::Inspection::default()
        })));
    }
    let branch = git(path, ["rev-parse", "--abbrev-ref", "HEAD"])?;
    let branch = branch.trim();
    git(path, ["switch", "--detach"])?;
    let repo = worktree::main_checkout(path)?;
    let landed = start_point(&repo).is_ok_and(|main| {
        git_ok(
            &repo,
            ["merge-base", "--is-ancestor", branch, main.as_str()],
        )
    });
    if branch.starts_with(worktree::BRANCH_PREFIX) && landed {
        git(&repo, ["branch", "-D", branch])?;
    }
    Ok(())
}

/// Where new work starts: the default branch as `origin` has it, unless the one here is ahead of
/// it. Without a remote, the main checkout's commit.
fn start_point(repo: &Path) -> Result<String, WorktreeError> {
    let head = || git(repo, ["rev-parse", "HEAD"]).map(|c| c.trim().to_owned());
    let Ok(remote) = git(repo, ["rev-parse", "--abbrev-ref", "origin/HEAD"]) else {
        return head();
    };
    let remote = remote.trim().to_owned();
    let Some(local) = remote.strip_prefix("origin/") else {
        return head();
    };
    let local = format!("refs/heads/{local}");
    let ahead = git_ok(repo, ["merge-base", "--is-ancestor", &remote, &local]);
    let point = if ahead { local } else { remote };
    Ok(git(repo, ["rev-parse", &point])?.trim().to_owned())
}

/// Brings `origin` up to date, as far as that works without asking anyone anything.
fn fetch(repo: &Path) {
    if !git_ok(repo, ["remote", "get-url", "origin"]) {
        return;
    }
    let child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["fetch", "--quiet", "origin"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh -o BatchMode=yes".into()),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return tracing::warn!("fetching {}: {e}", repo.display()),
    };
    let until = Instant::now() + FETCH_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return,
            Ok(Some(status)) => {
                return tracing::warn!("fetching {}: {status}", repo.display());
            }
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) | Err(_) => {
                tracing::warn!("fetching {} took too long", repo.display());
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}
