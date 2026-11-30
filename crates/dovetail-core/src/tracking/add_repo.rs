//! Adding a repo to a project from the shell: `dovetail project add-repo <id> <path>`. CLI only,
//! with Dovetail closed on the project; the app's own way in is `ProjectCommand::AddRepo`
//! (ADR 0021), which makes the same repo ([`new_repo`]) and the same registry change.
//!
//! [`plan_add_repo`] changes nothing: it makes the change on a copy of the registry, so every
//! refusal the real one would give shows in a dry run. [`apply_add_repo`] then:
//! 1. adds the repo to the registry (its path, git common dir and fingerprint); a failure
//!    changes nothing;
//! 2. holds a note for the coordinator and posts one Activity note.
//!
//! Nothing is written into the repo: `.worktrees/` goes into its `.git/info/exclude` when the
//! first slice worktree is made there (ADR 0034). The recipe is not touched.

use std::path::{Path, PathBuf};

use crate::paths::Paths;
use crate::projects::{self, Project, ProjectError};
use crate::storage::{Db, NewRepo, Scratch};

use super::project_admin::expand_home;
use super::project_ops::ProjectOpError;
use super::project_ops::{note, refuse_open};

/// The repo at `path` (a folder inside it; `~` allowed) as a project would add it, named `name`
/// or after its folder. A repo nested in another folder, or in another repo, is the repo whose
/// top level holds `path`. Blocks on `git`.
pub fn new_repo(path: &Path, name: Option<&str>) -> Result<NewRepo, ProjectError> {
    projects::repo_at(&expand_home(path), name)
}

/// An open slice without a worktree, and the folder it runs in before and after the repo joins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceFolder {
    /// The slice's name.
    pub name: String,
    /// The folder its session runs in now.
    pub before: PathBuf,
    /// The folder it runs in once the repo is added.
    pub after: PathBuf,
}

/// Every change adding a repo makes, worked out without making any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddRepoPlan {
    /// The project as registered.
    pub project: Project,
    /// The repo as it will be stored.
    pub repo: NewRepo,
    /// The coordinator's folder.
    pub coordinator: PathBuf,
    /// Whether the coordinator gets the repo with `--add-dir`: it does unless the repo is in its
    /// folder, where it sees it already.
    pub add_dir: bool,
    /// Whether the project had no repos and ran its slices in its working directory
    /// (worktree-less, ADR 0031's transitional case).
    pub had_folder_slices: bool,
    /// Its open slices without a worktree.
    pub slices: Vec<SliceFolder>,
}

/// Works out adding the repo at `path` to project `id`, called `name` or after its folder.
/// Changes nothing.
pub fn plan_add_repo(
    paths: &Paths,
    id: &str,
    path: &Path,
    name: Option<&str>,
) -> Result<AddRepoPlan, ProjectOpError> {
    refuse_open(paths, &[id])?;
    let repo = new_repo(path, name)?;
    let scratch = Scratch::copy(paths, &[id])?;
    let sp = scratch.paths();
    let registry = Db::open(sp, None)?;
    let project = projects::find(&registry, id)?;
    // Done on the copy: the same checks the real change makes (a repo of another project, a
    // name or path the project has).
    let after = registry.add_repo(id.to_owned(), repo.clone()).wait()?;
    drop(registry);
    let coordinator = project.home(paths);
    let add_dir = !inside(&repo.path, &coordinator);
    let slices = if paths.state_db(id).is_file() {
        Db::open(sp, Some(id))?
            .load_agents()
            .wait()?
            .into_iter()
            .filter(|r| {
                r.agent.kind == dovetail_api::agents::agent::AgentKind::Slice
                    && r.agent.worktree.is_none()
            })
            .map(|r| SliceFolder {
                name: r.agent.name.clone(),
                before: slice_folder(&project, paths, r.repo),
                after: slice_folder(&after, paths, r.repo),
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(AddRepoPlan {
        had_folder_slices: project.folder_repo().is_some(),
        project,
        repo,
        coordinator,
        add_dir,
        slices,
    })
}

/// The folder a worktree-less slice of `project` working in `repo` runs in: what the core
/// launches it in (`ProjectState::session_cwd`).
fn slice_folder(
    project: &Project,
    paths: &Paths,
    repo: Option<dovetail_api::tracking::project::RepoId>,
) -> PathBuf {
    match repo {
        Some(id) => project.repo(id).cloned(),
        None => project.first_repo().cloned(),
    }
    .or_else(|| project.folder_repo())
    .map_or_else(|| project.home(paths), |r| r.path)
}

/// Whether `path` is `dir` or inside it, comparing resolved paths where they exist.
fn inside(path: &Path, dir: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    canon(path).starts_with(canon(dir))
}

impl AddRepoPlan {
    /// One line per change, in the order [`apply_add_repo`] makes them (what `--dry-run`
    /// prints).
    pub fn describe(&self) -> Vec<String> {
        let print = match &self.repo.fingerprint {
            Some(f) => format!(
                "{} root commit(s), {} remote(s)",
                f.root_commits.len(),
                f.remotes.len()
            ),
            None => "none: no commits and no remote".to_owned(),
        };
        let mut lines = vec![
            format!(
                "1. registry: add repo {} to project {} at {} (git dir {}; fingerprint: {print})",
                self.repo.name,
                self.project.id,
                self.repo.path.display(),
                self.repo.git_common_dir.display()
            ),
            "   nothing is written into the repo now: .worktrees/ goes into its \
             .git/info/exclude when the first slice worktree is made; the recipe is unchanged"
                .to_owned(),
        ];
        lines.push(if self.add_dir {
            format!(
                "   the coordinator gets it with --add-dir at its next start (it runs in {})",
                self.coordinator.display()
            )
        } else {
            format!(
                "   the coordinator sees it from its next start: it is inside the coordinator's \
                 folder {}",
                self.coordinator.display()
            )
        });
        if self.had_folder_slices {
            lines.push(format!(
                "   new slices get a worktree in {}/.worktrees/ instead of working in the shared \
                 folder {}",
                self.repo.path.display(),
                self.coordinator.display()
            ));
        }
        for s in &self.slices {
            if s.before == s.after {
                lines.push(format!(
                    "   open slice {} keeps running in {} (no worktree)",
                    s.name,
                    s.before.display()
                ));
            } else {
                lines.push(format!(
                    "   open slice {} moves from {} to {} at its next start: its chat is filed \
                     under the old folder, so it starts fresh",
                    s.name,
                    s.before.display(),
                    s.after.display()
                ));
            }
        }
        lines.push("2. a note for the coordinator and an Activity note".into());
        lines
    }
}

/// What adding a repo did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddRepoDone {
    /// The project as the registry has it now.
    pub project: Project,
    /// Steps that failed after the registry changed; each can be redone by hand.
    pub problems: Vec<String>,
}

impl AddRepoDone {
    /// What the CLI prints after the change.
    pub fn summary(&self, plan: &AddRepoPlan) -> Vec<String> {
        let mut lines = vec![format!(
            "project {} now has repo {} at {}",
            self.project.id,
            plan.repo.name,
            plan.repo.path.display()
        )];
        lines.extend(self.problems.iter().map(|p| format!("problem: {p}")));
        lines
    }
}

/// Makes the changes [`plan_add_repo`] listed. Blocking.
pub fn apply_add_repo(paths: &Paths, plan: &AddRepoPlan) -> Result<AddRepoDone, ProjectOpError> {
    let id = plan.project.id.clone();
    refuse_open(paths, &[&id])?;
    let registry = Db::open(paths, None)?;
    let project = registry.add_repo(id.clone(), plan.repo.clone()).wait()?;
    drop(registry);
    let mut problems = Vec::new();
    if paths.state_db(&id).is_file() {
        match Db::open(paths, Some(&id)) {
            Ok(db) => {
                let held = format!(
                    "Dovetail: the repo `{}` at `{}` is now one of this project's repos. Slices \
                     you start in it get their own worktree in `{}/.worktrees/`.",
                    plan.repo.name,
                    plan.repo.path.display(),
                    plan.repo.path.display()
                );
                if let Err(e) = db.add_note(held).wait() {
                    problems.push(format!("the coordinator note: {e}"));
                }
                let text = format!(
                    "repo {} added at {}",
                    plan.repo.name,
                    plan.repo.path.display()
                );
                if let Err(e) = note(&db, text) {
                    problems.push(format!("the Activity note: {e}"));
                }
            }
            Err(e) => problems.push(format!("state.db: {e}")),
        }
    }
    Ok(AddRepoDone { project, problems })
}
