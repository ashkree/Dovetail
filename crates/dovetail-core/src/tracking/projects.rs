//! Project identity and the registry (plan B9, ADR 0005, ADR 0021).
//!
//! A project is a name with zero or more repos and one account (ADR 0021). The GUI creates
//! projects and adds repos from Home; the frozen TUI still registers the folder it runs in
//! (`:project add`, or the coordinator's `project_add`) as a project with one repo. Which project
//! a folder belongs to ([`locate`]): inside a git repo, the project with that repo, identified by
//! `git rev-parse --path-format=absolute --git-common-dir` so that a worktree is the same project
//! as its main checkout; otherwise the project with the nearest folder repo; otherwise the folder
//! itself, as a [`Candidate`]. An id is the slug of the name, numbered (`name-2`) when another
//! project already took it.
//!
//! These functions block on the DB thread or run `git`, so call them before the tokio runtime
//! starts or from a blocking task, never from async code directly.

use crate::code::fingerprint::{Fingerprint, fingerprint};
use std::path::{Path, PathBuf};
use std::process::Command;

use dovetail_api::tracking::project::{
    ProjectId, ProjectKind, ProjectSummary, RepoId, RepoSummary,
};

use crate::paths::Paths;
use crate::relocate::{self, MovedMatch};
use crate::storage::{Db, DbError, NewRepo};

/// One repo of a project (ADR 0021): a git repository (ADR 0031), or for now a
/// [`Repo::folder`] stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// Registry id: what a slice stores.
    pub id: RepoId,
    /// Lower kebab case, unique in its project.
    pub name: String,
    /// The main checkout.
    pub path: PathBuf,
    /// The repo's git common dir, which identifies it; empty for a [`Repo::folder`].
    pub git_common_dir: PathBuf,
    /// Root commits and remotes (ADR 0033); `None` until first captured.
    pub fingerprint: Option<Fingerprint>,
}

impl Repo {
    /// Transitional (ADR 0031): a folder without git standing in for a repo, id 0 and never
    /// stored; slices in it run in the folder itself, without a worktree. See
    /// [`Project::folder_repo`].
    pub(crate) fn folder(name: String, path: PathBuf) -> Repo {
        Repo {
            id: RepoId(0),
            name,
            path,
            git_common_dir: PathBuf::new(),
            fingerprint: None,
        }
    }

    /// Whether this is a [`Repo::folder`] stand-in, which has no git dir.
    pub fn is_folder(&self) -> bool {
        self.git_common_dir.as_os_str().is_empty()
    }

    /// The repo as the UI sees it.
    pub fn summary(&self) -> RepoSummary {
        RepoSummary {
            id: self.id,
            name: self.name.clone(),
            path: self.path.clone(),
        }
    }
}

/// A registered project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// Slug of the name, numbered on collision. Names its state folder, socket and recipe.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The Claude profile its sessions run under; `None`: the recipe's `profile`, else the
    /// default Claude home.
    pub account: Option<String>,
    /// Optional custom local working directory (ADR 0031); `None` uses internal `home/`.
    pub working_dir: Option<PathBuf>,
    /// Its repos, in the order they were added. Empty: no git repos (research-only or standalone
    /// working directory).
    pub repos: Vec<Repo>,
    /// When it was last opened, in Unix milliseconds.
    pub last_opened_ms: Option<i64>,
}

impl Project {
    /// A project with one repo (id 1), as `:project add` registers a git folder; for callers
    /// that build one without the registry, such as tests.
    pub fn with_repo(
        id: impl Into<String>,
        name: impl Into<String>,
        path: PathBuf,
        git_common_dir: PathBuf,
    ) -> Project {
        let id = id.into();
        Project {
            repos: vec![Repo {
                id: RepoId(1),
                name: slug(&id),
                path,
                git_common_dir,
                fingerprint: None,
            }],
            id,
            name: name.into(),
            account: None,
            working_dir: None,
            last_opened_ms: None,
        }
    }

    /// A research-only project: no repos and no working directory, so no worktrees, no slices,
    /// no git (ADR 0021 point 2, ADR 0031).
    pub fn is_research(&self) -> bool {
        self.repos.is_empty() && self.working_dir.is_none()
    }

    /// Transitional (ADR 0031, decided 2026-11-29): a project with a working directory and no
    /// repos, such as an old folder project without git (ADR 0005), keeps worktree-less slices
    /// that run in that folder. This is its stand-in repo (id 0, never stored). Goes once such
    /// projects move to repos with worktrees.
    pub fn folder_repo(&self) -> Option<Repo> {
        let dir = self
            .working_dir
            .as_ref()
            .filter(|_| self.repos.is_empty())?;
        Some(Repo::folder(slug(&self.id), dir.clone()))
    }

    /// The kind the frozen TUI shows, computed from the repos.
    pub fn kind(&self) -> ProjectKind {
        if self.is_research() {
            ProjectKind::Research
        } else {
            ProjectKind::Code
        }
    }

    /// The first repo added: what single-repo paths (`:docs`, `:upgrade`, the research folder)
    /// use until a repo can be named there.
    pub fn first_repo(&self) -> Option<&Repo> {
        self.repos.first()
    }

    /// The repo with this id.
    pub fn repo(&self, id: RepoId) -> Option<&Repo> {
        self.repos.iter().find(|r| r.id == id)
    }

    /// The repo called `name`.
    pub fn repo_named(&self, name: &str) -> Option<&Repo> {
        self.repos.iter().find(|r| r.name == name)
    }

    /// The coordinator's working folder (ADR 0021 point 3, ADR 0031): custom `working_dir` when
    /// set, else Dovetail's internal `home/`.
    pub fn home(&self, paths: &Paths) -> PathBuf {
        self.working_dir
            .clone()
            .unwrap_or_else(|| paths.project_home(&self.id))
    }

    /// The project as the UI sees it, with zero counts ([`Db::project_counts`] fills them).
    pub fn summary(&self, paths: &Paths) -> ProjectSummary {
        ProjectSummary {
            id: ProjectId(self.id.clone()),
            name: self.name.clone(),
            repo_path: self
                .first_repo()
                .map(|r| r.path.clone())
                .or_else(|| self.working_dir.clone())
                .unwrap_or_else(|| paths.project_dir(&self.id)),
            kind: self.kind(),
            repos: self.repos.iter().map(Repo::summary).collect(),
            account: self.account.clone(),
            working_dir: self.working_dir.clone(),
            last_opened_ms: self.last_opened_ms,
            counts: Default::default(),
        }
    }
}

/// A folder that could become a project but is not registered yet (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Display name: the folder's name.
    pub name: String,
    /// The main checkout, or the folder itself.
    pub repo_path: PathBuf,
    /// The repo's git common dir, when the folder is in a git repo.
    pub git_common_dir: Option<PathBuf>,
}

impl Candidate {
    /// The id it would get if nothing else had taken it.
    pub fn slug(&self) -> String {
        slug(&self.name)
    }

    /// The candidate as the UI sees it, under its would-be id.
    pub fn summary(&self) -> ProjectSummary {
        ProjectSummary {
            id: ProjectId(self.slug()),
            name: self.name.clone(),
            repo_path: self.repo_path.clone(),
            kind: ProjectKind::Code,
            ..ProjectSummary::default()
        }
    }

    /// The one repo it would be registered with, named like the project, if it is inside git.
    pub fn new_repo(&self) -> Option<NewRepo> {
        self.git_common_dir.as_ref().map(|git_common_dir| NewRepo {
            name: self.slug(),
            path: self.repo_path.clone(),
            git_common_dir: git_common_dir.clone(),
            fingerprint: fingerprint(&self.repo_path).ok(),
        })
    }
}

/// What [`locate`] found for a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// The directory belongs to a registered project.
    Registered(Project),
    /// It does not; this is what `:project add` would register.
    Candidate(Candidate),
    /// It is not registered, but it looks like a registered repo that was moved here (ADR 0033
    /// point 2): the repo shares a root commit or remote and its stored path no longer holds it.
    /// The app runs as for a [`Resolution::Candidate`] and offers to re-point the repo.
    Moved {
        /// The project the repo belongs to.
        project: Box<Project>,
        /// The repo.
        repo: Box<Repo>,
        /// Where the registry has it.
        old_path: PathBuf,
        /// The folder, as it would be registered.
        candidate: Candidate,
    },
    /// It looks like a moved repo of several registered projects: no prompt, a warning names
    /// them and points to `dovetail project move`.
    AmbiguousMove {
        /// The folder, as it would be registered.
        candidate: Candidate,
        /// Every project and repo it looks like.
        matches: Vec<MovedMatch>,
    },
    /// Bare `dvtl` launch: Home mode, with no project open.
    Home,
}

impl Resolution {
    /// The folder as a candidate when it is not registered, whatever else was found.
    pub fn candidate(&self) -> Option<&Candidate> {
        match self {
            Resolution::Registered(_) | Resolution::Home => None,
            Resolution::Candidate(candidate)
            | Resolution::Moved { candidate, .. }
            | Resolution::AmbiguousMove { candidate, .. } => Some(candidate),
        }
    }
}

/// Errors from project lookup and registration.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// The directory is not inside a git repo.
    #[error("{0} is not inside a git repository")]
    NotARepo(PathBuf),
    /// `git` could not be run.
    #[error("running git: {0}")]
    Git(std::io::Error),
    /// The directory could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The directory.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The directory is not part of a registered project (`dovetail add`).
    #[error(
        "{0} is not a Dovetail project yet. Open `dovetail` there and run `:project add`, \
         or ask the coordinator to add it"
    )]
    NotRegistered(PathBuf),
    /// No registered project has this id (`dovetail --project <id>`).
    #[error("there is no project `{0}`; open dovetail and pick one with <leader>pp")]
    UnknownId(String),
    /// A research project needs a name.
    #[error("a research project needs a name: :project new <name> --research")]
    NoName,
    /// A research project of this name exists already.
    #[error("there is already a research project named `{0}`")]
    NameTaken(String),
    /// A research project's state folder could not be made.
    #[error("creating {path}: {source}")]
    Folder {
        /// The folder.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The account is no profile in `config.toml` (ADR 0009).
    #[error("config.toml lists no profile `{0}`: add it with `dovetail login {0}`")]
    UnknownAccount(String),
    /// A repo still has open slices (ADR 0021 point 4).
    #[error("the repo has open slices ({0}): archive them first")]
    RepoInUse(String),
    /// A project needs a name (ADR 0021: Home's new-project form).
    #[error("a project needs a name")]
    EmptyName,
    /// A repo name has nothing left once made kebab case.
    #[error("`{0}` is not a usable repo name: use letters, digits and dashes")]
    BadRepoName(String),
    /// A configured `working_dir` does not exist on disk (ADR 0031).
    #[error(
        "project working directory {} does not exist; recreate it or clear it",
        .0.display()
    )]
    MissingWorkingDir(PathBuf),
    /// An empty working directory path was given.
    #[error("working directory path cannot be empty")]
    EmptyWorkingDir,
    /// The registry failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Where a directory's repo lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The repo's git common dir.
    pub git_common_dir: PathBuf,
    /// The main checkout (the common dir's parent; a bare repo is its own checkout).
    pub repo_path: PathBuf,
}

/// Lower-case, `-`-separated form of a folder name; `project` if nothing is left.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "project".into()
    } else {
        trimmed.to_owned()
    }
}

/// Finds the repo that contains `dir`. The one place that knows how to find a main checkout:
/// worktree code calls this too.
pub fn identify(dir: &Path) -> Result<Identity, ProjectError> {
    let output = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(dir)
        .output()
        .map_err(ProjectError::Git)?;
    if !output.status.success() {
        return Err(ProjectError::NotARepo(dir.to_owned()));
    }
    let common = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let repo_path = if common.file_name().is_some_and(|n| n == ".git") {
        common
            .parent()
            .map_or_else(|| common.clone(), Path::to_path_buf)
    } else {
        common.clone()
    };
    Ok(Identity {
        git_common_dir: common,
        repo_path,
    })
}

/// Refuses a project whose custom working directory has gone from disk (ADR 0031 §5): it is
/// never silently recreated empty; the user recreates or clears it.
pub fn check_working_dir(project: &Project) -> Result<(), ProjectError> {
    match &project.working_dir {
        Some(wd) if !wd.is_dir() => Err(ProjectError::MissingWorkingDir(wd.clone())),
        _ => Ok(()),
    }
}

/// Whether `dir` is inside a git repo now.
pub fn has_git(dir: &Path) -> bool {
    identify(dir).is_ok()
}

/// The exclude entry for a working directory's `.dovetail/` folder (ADR 0031).
pub const DOVETAIL_EXCLUDE: &str = ".dovetail/";
/// The exclude entry for a repo's `.worktrees/` folder (ADR 0034).
pub const WORKTREES_EXCLUDE: &str = ".worktrees/";

/// If `dir` is inside a git repository, ensures `entry` (a folder, like [`DOVETAIL_EXCLUDE`]) is
/// listed in `<git_common_dir>/info/exclude`, idempotently and without modifying `.gitignore` or
/// any tracked file (ADR 0031, ADR 0034). The entry with or without its trailing `/` counts.
pub fn ensure_git_exclude(dir: &Path, entry: &str) -> Result<(), ProjectError> {
    let identity = match identify(dir) {
        Ok(id) => id,
        Err(ProjectError::NotARepo(_)) => return Ok(()),
        Err(other) => return Err(other),
    };
    let info_dir = identity.git_common_dir.join("info");
    let exclude = info_dir.join("exclude");
    let existing = match std::fs::read_to_string(&exclude) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(source) => {
            return Err(ProjectError::Io {
                path: exclude,
                source,
            });
        }
    };
    if existing
        .lines()
        .any(|line| line.trim() == entry || line.trim() == entry.trim_end_matches('/'))
    {
        return Ok(());
    }
    std::fs::create_dir_all(&info_dir).map_err(|source| ProjectError::Folder {
        path: info_dir,
        source,
    })?;
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(entry);
    updated.push('\n');
    std::fs::write(&exclude, updated).map_err(|source| ProjectError::Io {
        path: exclude,
        source,
    })?;
    Ok(())
}

pub(crate) fn git_toplevel(dir: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--show-toplevel"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let root = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    Some(root.canonicalize().unwrap_or(root))
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "project".into(), |n| n.to_string_lossy().into_owned())
}

/// Finds the project `dir` belongs to, registering nothing (ADR 0005), checking both `repos`
/// (ADR 0021 point 7) and `projects.working_dir` (ADR 0031). When paths nest, the most-specific
/// path (deepest component count) wins, breaking ties to the git repo match. A registered project
/// is marked as opened now.
pub fn locate(db: &Db, dir: &Path) -> Result<Resolution, ProjectError> {
    let dir = dir.canonicalize().map_err(|source| ProjectError::Io {
        path: dir.to_owned(),
        source,
    })?;
    let identity = match identify(&dir) {
        Ok(id) => Some(id),
        Err(ProjectError::NotARepo(_)) => None,
        Err(other) => return Err(other),
    };
    let git_match = if let Some(ref id) = identity {
        match db.find_project(id.git_common_dir.clone()).wait()? {
            Some(project) => {
                let repo_canon = project
                    .repos
                    .iter()
                    .find(|r| r.git_common_dir == id.git_common_dir)
                    .map_or_else(
                        || id.repo_path.clone(),
                        |r| r.path.canonicalize().unwrap_or_else(|_| r.path.clone()),
                    );
                let root = if dir.starts_with(&repo_canon) {
                    repo_canon
                } else {
                    git_toplevel(&dir).unwrap_or(repo_canon)
                };
                Some((root.components().count(), project))
            }
            None => None,
        }
    } else {
        None
    };
    let wd_match = db
        .list_projects()
        .wait()?
        .into_iter()
        .filter_map(|p| {
            let wd = p.working_dir.as_ref()?;
            let wd_canon = wd.canonicalize().unwrap_or_else(|_| wd.clone());
            dir.starts_with(&wd_canon)
                .then(|| (wd_canon.components().count(), p))
        })
        .max_by_key(|(depth, _)| *depth);

    let found = match (git_match, wd_match) {
        (Some((gd, gp)), Some((wd, wp))) => Some(if wd > gd { wp } else { gp }),
        (Some((_, gp)), None) => Some(gp),
        (None, Some((_, wp))) => Some(wp),
        (None, None) => None,
    };

    match found {
        Some(project) => {
            check_working_dir(&project)?;
            db.touch_project(project.id.clone()).wait()?;
            Ok(Resolution::Registered(project))
        }
        None => match identity {
            Some(id) => {
                let candidate = Candidate {
                    name: folder_name(&id.repo_path),
                    repo_path: id.repo_path,
                    git_common_dir: Some(id.git_common_dir),
                };
                let mut moved = looks_moved(db, &candidate)?;
                Ok(match moved.len() {
                    0 => Resolution::Candidate(candidate),
                    1 => {
                        let found = moved.remove(0);
                        Resolution::Moved {
                            project: Box::new(found.project),
                            repo: Box::new(found.repo),
                            old_path: found.old_path,
                            candidate,
                        }
                    }
                    _ => Resolution::AmbiguousMove {
                        candidate,
                        matches: moved,
                    },
                })
            }
            None => Ok(Resolution::Candidate(Candidate {
                name: folder_name(&dir),
                repo_path: dir,
                git_common_dir: None,
            })),
        },
    }
}

/// The registered repos the candidate looks like, moved there. Runs git (the fingerprint).
fn looks_moved(db: &Db, candidate: &Candidate) -> Result<Vec<MovedMatch>, ProjectError> {
    let Ok(print) = fingerprint(&candidate.repo_path) else {
        return Ok(Vec::new());
    };
    let to = candidate
        .repo_path
        .canonicalize()
        .unwrap_or_else(|_| candidate.repo_path.clone());
    Ok(relocate::find_moved(
        &db.list_projects().wait()?,
        &to,
        &print,
    ))
}

/// A repo name as typed, made kebab case ([`slug`]); refused when it has no letter or digit.
pub fn repo_name(given: &str) -> Result<String, ProjectError> {
    let trimmed = given.trim();
    if trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        Ok(slug(trimmed))
    } else {
        Err(ProjectError::BadRepoName(given.to_owned()))
    }
}

/// The repo at `path` (a folder inside a git repo) as it would be added, called `name` (made
/// kebab case) or after its folder. Blocks on `git`.
pub fn repo_at(path: &Path, name: Option<&str>) -> Result<NewRepo, ProjectError> {
    let dir = path.canonicalize().map_err(|source| ProjectError::Io {
        path: path.to_owned(),
        source,
    })?;
    let identity = identify(&dir)?;
    let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(given) => repo_name(given)?,
        None => slug(&folder_name(&identity.repo_path)),
    };
    Ok(NewRepo {
        name,
        fingerprint: fingerprint(&identity.repo_path).ok(),
        path: identity.repo_path,
        git_common_dir: identity.git_common_dir,
    })
}

/// The registered project for `dir`, or [`ProjectError::NotRegistered`].
pub fn require(db: &Db, dir: &Path) -> Result<Project, ProjectError> {
    match locate(db, dir)? {
        Resolution::Registered(project) => Ok(project),
        Resolution::Candidate(candidate)
        | Resolution::Moved { candidate, .. }
        | Resolution::AmbiguousMove { candidate, .. } => {
            Err(ProjectError::NotRegistered(candidate.repo_path))
        }
        Resolution::Home => Err(ProjectError::NotRegistered(dir.to_path_buf())),
    }
}

/// Registers a candidate, or returns the project already registered for its repo or folder.
pub fn register(db: &Db, candidate: &Candidate) -> Result<Project, ProjectError> {
    let working_dir = candidate
        .git_common_dir
        .is_none()
        .then(|| candidate.repo_path.clone());
    let project = db
        .register_project(
            candidate.slug(),
            candidate.name.clone(),
            working_dir,
            candidate.new_repo(),
        )
        .wait()?;
    if let Some(wd) = &project.working_dir {
        ensure_git_exclude(wd, DOVETAIL_EXCLUDE)?;
    }
    Ok(project)
}

/// The registered project `id`, marked as opened now (`dovetail --project <id>`, and the
/// project switcher, which starts the app again on it).
pub fn open(db: &Db, id: &str) -> Result<Project, ProjectError> {
    let project = db
        .get_project(id.to_owned())
        .wait()?
        .ok_or_else(|| ProjectError::UnknownId(id.to_owned()))?;
    check_working_dir(&project)?;
    db.touch_project(project.id.clone()).wait()?;
    Ok(project)
}

/// The registered project `id`, without marking it opened (`dovetail add --project <id>`).
pub fn find(db: &Db, id: &str) -> Result<Project, ProjectError> {
    db.get_project(id.to_owned())
        .wait()?
        .ok_or_else(|| ProjectError::UnknownId(id.to_owned()))
}

/// Every registered project, most recently opened first.
pub fn list(db: &Db) -> Result<Vec<Project>, ProjectError> {
    Ok(db.list_projects().wait()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_repo(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git init");
        dir.canonicalize().unwrap()
    }

    /// ADR 0021 point 7: `dovetail` run in a folder of any of a project's repos opens that
    /// project; a repo of no project is a candidate.
    #[test]
    fn a_folder_opens_the_project_of_its_repo() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let api = git_repo(&dir.path().join("shop-api"));
        let web = git_repo(&dir.path().join("shop-web"));
        let other = git_repo(&dir.path().join("other"));
        let db = Db::open(&paths, None).unwrap();
        let Resolution::Candidate(candidate) = locate(&db, &api).unwrap() else {
            panic!("not registered yet");
        };
        let shop = register(&db, &candidate).unwrap();
        assert_eq!(shop.repos.len(), 1);
        db.add_repo(shop.id.clone(), repo_at(&web, None).unwrap())
            .wait()
            .unwrap();

        for folder in [api.join("src"), web.join("src")] {
            match locate(&db, &folder).unwrap() {
                Resolution::Registered(p) => assert_eq!(p.id, shop.id),
                other => panic!("{} not found: {other:?}", folder.display()),
            }
        }
        assert!(matches!(
            locate(&db, &other).unwrap(),
            Resolution::Candidate(_)
        ));
        assert!(matches!(
            repo_at(&dir.path().join("data"), None),
            Err(ProjectError::NotARepo(_)) | Err(ProjectError::Io { .. })
        ));
    }

    #[test]
    fn ensure_git_exclude_is_idempotent_handles_worktrees_and_ignores_gitignore() {
        let dir = tempfile::tempdir().unwrap();

        // Non-git folder is a no-op.
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        ensure_git_exclude(&plain, DOVETAIL_EXCLUDE).unwrap();
        assert!(!plain.join(".git").exists());

        // Git repo with a commit (required for worktree).
        let repo = git_repo(&dir.path().join("repo"));
        let gitignore = repo.join(".gitignore");
        std::fs::write(&gitignore, "target/\n").unwrap();
        for args in [
            vec!["config", "user.email", "test@example.com"],
            vec!["config", "user.name", "Test"],
            vec!["add", "."],
            vec!["commit", "-qm", "init"],
        ] {
            let ok = Command::new("git")
                .args(&args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }

        // Remove `info/` to confirm ensure_git_exclude creates it when missing.
        let info_dir = repo.join(".git/info");
        if info_dir.exists() {
            std::fs::remove_dir_all(&info_dir).unwrap();
        }
        ensure_git_exclude(&repo, DOVETAIL_EXCLUDE).unwrap();
        let exclude = info_dir.join("exclude");
        let first = std::fs::read_to_string(&exclude).unwrap();
        assert_eq!(first, ".dovetail/\n");
        assert_eq!(std::fs::read_to_string(&gitignore).unwrap(), "target/\n");

        // Idempotent on repeat call.
        ensure_git_exclude(&repo, DOVETAIL_EXCLUDE).unwrap();
        assert_eq!(std::fs::read_to_string(&exclude).unwrap(), first);

        // Worktree writes to shared git_common_dir/info/exclude when cleared.
        let wt = dir.path().join("wt");
        let ok = Command::new("git")
            .args(["worktree", "add", "-q", "-b", "branch-1"])
            .arg(&wt)
            .current_dir(&repo)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git worktree add");
        std::fs::write(&exclude, "# existing\n").unwrap();
        ensure_git_exclude(&wt, DOVETAIL_EXCLUDE).unwrap();
        let after_wt = std::fs::read_to_string(&exclude).unwrap();
        assert_eq!(after_wt, "# existing\n.dovetail/\n");

        // Another entry goes beside it, once (ADR 0034).
        ensure_git_exclude(&wt, WORKTREES_EXCLUDE).unwrap();
        ensure_git_exclude(&repo, WORKTREES_EXCLUDE).unwrap();
        assert_eq!(
            std::fs::read_to_string(&exclude).unwrap(),
            "# existing\n.dovetail/\n.worktrees/\n"
        );
        assert_eq!(std::fs::read_to_string(&gitignore).unwrap(), "target/\n");
    }

    #[test]
    fn locate_matches_working_dir_nesting_symlinks_and_missing_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let db = Db::open(&paths, None).unwrap();

        let parent = dir.path().join("Work/SSGIT");
        let notes = parent.join("notes");
        let nested_unregistered_git = git_repo(&parent.join("scratch-git"));
        let nested_registered_git = git_repo(&parent.join("apps/landing"));
        std::fs::create_dir_all(&notes).unwrap();
        let parent_canon = parent.canonicalize().unwrap();

        let ssgit = db
            .create_project(
                "ssgit".into(),
                "SSGIT".into(),
                None,
                Some(parent_canon.clone()),
                None,
            )
            .wait()
            .unwrap();
        let landing = db
            .create_project(
                "landing".into(),
                "Landing".into(),
                None,
                None,
                Some(repo_at(&nested_registered_git, None).unwrap()),
            )
            .wait()
            .unwrap();

        // Exact working_dir and subfolder match `ssgit`.
        assert!(matches!(
            locate(&db, &parent_canon).unwrap(),
            Resolution::Registered(p) if p.id == ssgit.id
        ));
        assert!(matches!(
            locate(&db, &notes).unwrap(),
            Resolution::Registered(p) if p.id == ssgit.id
        ));
        // Unregistered git repo inside `working_dir` resolves to `ssgit`, NOT Candidate.
        assert!(matches!(
            locate(&db, &nested_unregistered_git).unwrap(),
            Resolution::Registered(p) if p.id == ssgit.id
        ));
        // Nested registered git repo of another project wins by specificity.
        assert!(matches!(
            locate(&db, &nested_registered_git.join("src")).unwrap(),
            Resolution::Registered(p) if p.id == landing.id
        ));

        // Symlinked path inside `working_dir` canonicalizes and matches `ssgit`.
        let link = dir.path().join("ssgit-link");
        std::os::unix::fs::symlink(&parent_canon, &link).unwrap();
        assert!(matches!(
            locate(&db, &link).unwrap(),
            Resolution::Registered(p) if p.id == ssgit.id
        ));

        // Setup 3: working_dir == repo root on `landing` still opens `landing`.
        let landing = db
            .set_working_dir(landing.id, Some(nested_registered_git.clone()))
            .wait()
            .unwrap();
        assert!(matches!(
            locate(&db, &nested_registered_git).unwrap(),
            Resolution::Registered(p) if p.id == landing.id
        ));

        // Missing working_dir fails on both `open` and `locate` (when reached via repo).
        let gone = dir.path().join("gone-work");
        std::fs::create_dir_all(&gone).unwrap();
        let gone_canon = gone.canonicalize().unwrap();
        db.set_working_dir(landing.id.clone(), Some(gone_canon.clone()))
            .wait()
            .unwrap();
        std::fs::remove_dir(&gone_canon).unwrap();

        assert!(matches!(
            open(&db, &landing.id),
            Err(ProjectError::MissingWorkingDir(p)) if p == gone_canon
        ));
        assert!(matches!(
            locate(&db, &nested_registered_git),
            Err(ProjectError::MissingWorkingDir(p)) if p == gone_canon
        ));
    }
}
