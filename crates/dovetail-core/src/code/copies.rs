//! The project's code copies (ADR 0038 point 7): worktrees that belong to the project and are
//! borrowed for one job at a time, `copy-1`, `copy-2` and so on in each repo. A copy stays between jobs with its build output. Nothing here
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
/// Longest a fetch may take before the job starts from what is here.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a folder in `.worktrees/` is a code copy, by its name.
pub fn is_copy(name: &str) -> bool {
    name.strip_prefix(COPY_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Copy `n` of the repo whose main checkout is `repo`; the first one is 1.
pub fn copy_path(repo: &Path, n: usize) -> PathBuf {
    worktree::worktree_path(repo, &format!("{COPY_PREFIX}{n}"))
}

/// The name of the copy at `path`.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// What a copy is prepared for.
#[derive(Debug, Clone)]
pub struct PrepareRequest {
    /// Project id.
    pub project: String,
    /// The repo's main checkout.
    pub repo: PathBuf,
    /// The copy.
    pub copy: PathBuf,
    /// The job's branch: made if it does not exist, gone on with if it does.
    pub branch: String,
    /// The job has no work yet: a branch of that name is somebody else's, unless the copy is on it
    /// already (an earlier try got that far), and the job gets another name.
    pub first: bool,
    /// Where a branch that is not there starts: the commit the job goes on from. `None`: the
    /// default branch.
    pub from: Option<String>,
    /// The branch the job lands on in place of the default branch: its build's own. It is made
    /// from the default branch when it is not there yet, and the job starts from it.
    pub onto: Option<String>,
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
    /// The commit where the work left the default branch.
    pub fork: String,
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
    /// What a copy holds that is not there yet.
    pub fn nothing() -> Self {
        Self {
            uncommitted: Vec::new(),
            commit: String::new(),
            on_branch: true,
        }
    }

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
    let path = req.copy.clone();
    let fresh = is_missing(&path)?;
    fetch(&repo);
    let main = start_point(&repo)?;
    let start = match &req.onto {
        Some(onto) => tip_or_new(&repo, onto, &main)?,
        None => main.clone(),
    };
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
    worktree::link_and_set_up(
        paths,
        &req.project,
        &name_of(&path),
        &repo,
        &path,
        &req.recipe,
    )?;
    let left = |from: &str| -> Result<String, WorktreeError> {
        Ok(git(&path, ["merge-base", "HEAD", from])?.trim().to_owned())
    };
    let (base, fork) = (left(&start)?, left(&main)?);
    Ok(Prepared {
        path,
        branch,
        base,
        fork,
    })
}

/// The commit `branch` is at, made at `main` when it is not there yet.
fn tip_or_new(repo: &Path, branch: &str, main: &str) -> Result<String, WorktreeError> {
    let tip = || {
        git(
            repo,
            ["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        )
    };
    let at = match tip() {
        Ok(at) => at,
        Err(_) => {
            // Another job of the build may have made it just now.
            let made = git(repo, ["branch", "--no-track", branch, main]);
            tip().or_else(|e| made.and(Err(e)))?
        }
    };
    Ok(at.trim().to_owned())
}

/// The tip of `branch`, when all that the copy at `path` has committed is on it.
pub fn landed_on(path: &Path, branch: &str) -> Result<Option<String>, WorktreeError> {
    let branch = format!("refs/heads/{branch}");
    if !git_ok(path, ["merge-base", "--is-ancestor", "HEAD", &branch]) {
        return Ok(None);
    }
    Ok(Some(git(path, ["rev-parse", &branch])?.trim().to_owned()))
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

/// Puts finished work in the copy at `path` of `repo` for the user to try, on no branch: the
/// default branch when `commit` is on it, else `commit`. Refuses as [`prepare`] does.
pub fn show(
    paths: &Paths,
    project: &str,
    repo: &Path,
    path: &Path,
    commit: &str,
    recipe: &Recipe,
) -> Result<(), WorktreeError> {
    let repo = worktree::main_checkout(repo)?;
    let fresh = is_missing(path)?;
    fetch(&repo);
    let main = start_point(&repo)?;
    let landed = git_ok(&repo, ["merge-base", "--is-ancestor", commit, &main]);
    let at = if landed { main.as_str() } else { commit };
    if fresh {
        worktree::hide_worktrees(&repo, path)?;
        git(&repo, ["worktree", "prune"])?;
        let path_text = path.to_string_lossy();
        git(&repo, ["worktree", "add", "--detach", &path_text, at])?;
    } else {
        git(path, ["switch", "--detach", at])?;
    }
    worktree::link_and_set_up(paths, project, &name_of(path), &repo, path, recipe)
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
/// is on the default branch, or on `onto`, goes. Refuses when it holds work that is not saved.
pub fn release(path: &Path, onto: Option<&str>) -> Result<(), WorktreeError> {
    // Without its `.git`, git would find the main checkout around it.
    if is_missing(path)? {
        return Ok(());
    }
    let branch = git(path, ["rev-parse", "--abbrev-ref", "HEAD"])?;
    let branch = branch.trim();
    git(path, ["switch", "--detach"])?;
    let repo = worktree::main_checkout(path)?;
    let is_on = |other: &str| git_ok(&repo, ["merge-base", "--is-ancestor", branch, other]);
    let landed = onto.is_some_and(|onto| branch != onto && is_on(&format!("refs/heads/{onto}")))
        || start_point(&repo).is_ok_and(|main| is_on(&main));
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
        let copy = copy_path(repo, 1);
        std::fs::create_dir_all(&copy).unwrap();
        release(&copy, None).unwrap();
        let branch = git(repo, ["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
        assert_eq!(branch.trim(), "main");
    }
}
