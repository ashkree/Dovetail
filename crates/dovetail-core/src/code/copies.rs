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
    /// The job has no work yet: a branch of that name is somebody else's, unless the copy is on it
    /// already (an earlier try got that far), and the job gets another name.
    pub first: bool,
    /// Where a branch that is not there starts: the commit the job goes on from. `None`: the
    /// default branch.
    pub from: Option<String>,
    /// The project's recipe, for this repo.
    pub recipe: Recipe,
}

/// A copy ready for a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The copy.
    pub path: PathBuf,
    /// The branch it is on.
    pub branch: String,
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
    let fresh = is_missing(&path)?;
    fetch(&repo);
    let start = start_point(&repo)?;
    let from = req.from.as_deref().unwrap_or(&start);
    let on = |branch: &str| {
        !fresh
            && git(&path, ["rev-parse", "--abbrev-ref", "HEAD"]).is_ok_and(|b| b.trim() == branch)
    };
    let mut branch = req.branch.clone();
    let mut exists = worktree::branch_exists(&repo, &branch);
    let mut n = 1;
    // Work goes on from `from`. What a job that was given up left after that is not part of it,
    // and stays on its branch.
    let left_over = |branch: &str| {
        req.from.as_deref().is_some_and(|from| {
            git(&repo, ["rev-parse", &format!("refs/heads/{branch}")])
                .is_ok_and(|tip| tip.trim() != from)
        })
    };
    while req.first && exists && (left_over(&branch) || req.from.is_none() && !on(&branch)) {
        n += 1;
        branch = format!("{}-{n}", req.branch);
        exists = worktree::branch_exists(&repo, &branch);
    }
    let path_text = path.to_string_lossy().into_owned();
    if fresh {
        worktree::hide_worktrees(&repo, &path)?;
        git(&repo, ["worktree", "prune"])?;
        if exists {
            git(&repo, ["worktree", "add", &path_text, &branch])?;
        } else {
            let args = [
                "worktree",
                "add",
                "--no-track",
                "-b",
                &branch,
                &path_text,
                from,
            ];
            git(&repo, args)?;
        }
    } else if exists {
        git(&path, ["switch", &branch])?;
    } else {
        git(&path, ["switch", "--no-track", "-c", &branch, from])?;
    }
    worktree::link_and_set_up(paths, &req.project, COPY_NAME, &repo, &path, &req.recipe)?;
    let base = git(&path, ["merge-base", "HEAD", &start])?
        .trim()
        .to_owned();
    Ok(Prepared { path, branch, base })
}

/// Whether the copy at `path` still has to be made. Refuses with [`WorktreeError::Unsafe`] when it
/// holds work that is not saved on a branch.
fn is_missing(path: &Path) -> Result<bool, WorktreeError> {
    if !path.join(".git").exists() {
        return Ok(true);
    }
    let held = held(path)?;
    if held.is_saved() {
        return Ok(false);
    }
    Err(WorktreeError::Unsafe(Box::new(worktree::Inspection {
        exists: true,
        uncommitted: held.uncommitted,
        unpushed_commits: usize::from(!held.on_branch),
        ..worktree::Inspection::default()
    })))
}

/// Puts finished work in the copy of `repo` for the user to try, on no branch: the default branch
/// when `commit` is on it, else `commit`. Refuses as [`prepare`] does.
pub fn show(
    paths: &Paths,
    project: &str,
    repo: &Path,
    commit: &str,
    recipe: &Recipe,
) -> Result<PathBuf, WorktreeError> {
    let repo = worktree::main_checkout(repo)?;
    let path = worktree::worktree_path(&repo, COPY_NAME);
    let fresh = is_missing(&path)?;
    fetch(&repo);
    let main = start_point(&repo)?;
    let landed = git_ok(&repo, ["merge-base", "--is-ancestor", commit, &main]);
    let at = if landed { main.as_str() } else { commit };
    if fresh {
        worktree::hide_worktrees(&repo, &path)?;
        git(&repo, ["worktree", "prune"])?;
        let path_text = path.to_string_lossy();
        git(&repo, ["worktree", "add", "--detach", &path_text, at])?;
    } else {
        git(&path, ["switch", "--detach", at])?;
    }
    worktree::link_and_set_up(paths, project, COPY_NAME, &repo, &path, recipe)?;
    Ok(path)
}

/// What the copy at `path` holds now.
pub fn held(path: &Path) -> Result<Held, WorktreeError> {
    let repo = worktree::main_checkout(path)?;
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
        uncommitted: worktree::uncommitted_entries(&status, &links_into(&repo, path, &status)),
        commit,
        on_branch: !refs.trim().is_empty(),
    })
}

/// The untracked symlinks that lead to the same place in the main checkout: Dovetail's own. The
/// record of them is not used here, since the copies of all repos share it.
fn links_into(repo: &Path, copy: &Path, status: &str) -> Vec<PathBuf> {
    status
        .split('\0')
        .filter_map(|entry| entry.strip_prefix("?? "))
        .map(PathBuf::from)
        .filter(|rel| std::fs::read_link(copy.join(rel)).is_ok_and(|to| to == repo.join(rel)))
        .collect()
}

/// Whether the work in the copy at `path` has commits after `base`.
pub fn has_commits(path: &Path, base: &str) -> Result<bool, WorktreeError> {
    let count = git(path, ["rev-list", "--count", &format!("{base}..HEAD")])?;
    Ok(worktree::parse_count(&count)? > 0)
}

/// Hands the copy at `path` back: it lets go of its branch, and a `dovetail/` branch whose work
/// is on the default branch goes. Refuses when it holds work that is not saved.
pub fn release(path: &Path) -> Result<(), WorktreeError> {
    // Without its `.git`, git would find the main checkout around it.
    if is_missing(path)? {
        return Ok(());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_without_its_git_file_leaves_the_main_checkout_alone() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, ["init", "-q", "-b", "main"]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let commit = ["commit", "-q", "--allow-empty", "-m", "one"];
        git(repo, who.into_iter().chain(commit)).unwrap();
        let copy = worktree::worktree_path(repo, COPY_NAME);
        std::fs::create_dir_all(&copy).unwrap();
        release(&copy).unwrap();
        let branch = git(repo, ["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
        assert_eq!(branch.trim(), "main");
    }
}
