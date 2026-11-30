//! `dovetail project add-repo` (`dovetail_core::add_repo`): a repo nested in a non-git working
//! directory (helix's case), the refusals, and a dry run that writes nothing.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{git, session_row, test_paths};
use dovetail_api::agent::AgentKind;
use dovetail_core::add_repo;
use dovetail_core::db::Db;
use dovetail_core::paths::Paths;
use dovetail_core::project_ops::ProjectOpError;
use dovetail_core::projects::ProjectError;

struct Setup {
    _dir: tempfile::TempDir,
    paths: Paths,
    /// helix's working directory: a plain folder, not a repo.
    company: PathBuf,
    /// The repo inside it.
    repo: PathBuf,
}

/// helix: a working directory with no repos and an open worktree-less slice; the committed repo
/// `projects/helix-v2` (with a remote) inside the folder; and project `other` with its own repo.
fn setup() -> Setup {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().unwrap();
    let paths = test_paths(&root);
    let company = root.join("helix");
    let repo = company.join("projects/helix-v2");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("README.md"), "helix").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/helix.git",
        ],
    );
    let other = common::committed_repo(&root, "other");

    let registry = Db::open(&paths, None).expect("registry");
    registry
        .create_project(
            "helix".into(),
            "helix".into(),
            None,
            Some(company.clone()),
            None,
        )
        .wait()
        .expect("helix");
    registry
        .create_project(
            "other".into(),
            "other".into(),
            None,
            None,
            Some(dovetail_core::projects::repo_at(&other, None).expect("other repo")),
        )
        .wait()
        .expect("other");
    drop(registry);
    let db = Db::open(&paths, Some("helix")).expect("state.db");
    let mut slice = session_row(
        "slice-journey-lab-2",
        AgentKind::Slice,
        None,
        &root.join("claude"),
        root.join("claude/t.jsonl"),
        None,
    );
    // A repo id from before (no longer registered), as helix's slices have.
    slice.repo = Some(dovetail_api::tracking::project::RepoId(5));
    db.upsert_agent(slice).wait().expect("slice");
    drop(db);
    Setup {
        _dir: dir,
        paths,
        company,
        repo,
    }
}

fn registry_bytes(paths: &Paths) -> Vec<u8> {
    fs::read(paths.data.join("registry.db")).expect("registry.db")
}

fn repos_of(paths: &Paths, id: &str) -> Vec<(String, PathBuf)> {
    let db = Db::open(paths, None).expect("registry");
    let project = dovetail_core::projects::find(&db, id).expect("project");
    project
        .repos
        .iter()
        .map(|r| (r.name.clone(), r.path.clone()))
        .collect()
}

#[test]
fn a_repo_nested_in_a_plain_working_dir_is_added_by_itself() {
    let s = setup();
    // A folder deep inside the repo names the repo at its top level.
    let deep = s.repo.join("docs");
    fs::create_dir_all(&deep).unwrap();
    let before = registry_bytes(&s.paths);
    let plan = add_repo::plan_add_repo(&s.paths, "helix", &deep, None).expect("plan");
    assert_eq!(
        registry_bytes(&s.paths),
        before,
        "planning wrote the registry"
    );
    assert_eq!(plan.repo.name, "helix-v2");
    assert_eq!(plan.repo.path, s.repo);
    assert!(plan.had_folder_slices);
    assert!(!plan.add_dir, "the repo is inside the coordinator's folder");
    // The open slice keeps the folder it runs in.
    assert_eq!(plan.slices.len(), 1);
    assert_eq!(plan.slices[0].before, s.company);
    assert_eq!(plan.slices[0].after, s.company);

    let text = plan.describe().join("\n");
    for wanted in [
        "1. registry: add repo helix-v2 to project helix",
        "fingerprint: 1 root commit(s), 1 remote(s)",
        "nothing is written into the repo now",
        "the coordinator sees it from its next start: it is inside",
        "new slices get a worktree in",
        "open slice journey-lab-2 keeps running in",
        "2. a note for the coordinator and an Activity note",
    ] {
        assert!(text.contains(wanted), "missing {wanted:?} in:\n{text}");
    }

    let done = add_repo::apply_add_repo(&s.paths, &plan).expect("apply");
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert_eq!(
        repos_of(&s.paths, "helix"),
        vec![("helix-v2".to_owned(), s.repo.clone())]
    );
    // Nothing was written into the repo or the folder.
    assert!(
        !s.repo.join(".git/info/exclude").exists() || {
            let ex = fs::read_to_string(s.repo.join(".git/info/exclude")).unwrap();
            !ex.contains(".worktrees")
        }
    );
    assert!(!s.company.join(".dovetail").exists());
    let db = Db::open(&s.paths, Some("helix")).expect("state.db");
    let notes = db.load_notes().wait().expect("notes");
    assert!(notes.iter().any(|n| n.contains("`helix-v2`")), "{notes:?}");
}

#[test]
fn add_repo_refuses_what_it_cannot_do() {
    let s = setup();
    let other = s.paths.data.parent().unwrap().join("other");
    // A repo another project has.
    let err = add_repo::plan_add_repo(&s.paths, "helix", &other, None).unwrap_err();
    assert!(err.to_string().contains("project other"), "{err}");
    // An unknown project.
    let err = add_repo::plan_add_repo(&s.paths, "nope", &s.repo, None).unwrap_err();
    assert!(
        matches!(err, ProjectOpError::Project(ProjectError::UnknownId(_))),
        "{err:?}"
    );
    // A folder that is not in a repo.
    let plain = s.company.join("resources");
    fs::create_dir_all(&plain).unwrap();
    let err = add_repo::plan_add_repo(&s.paths, "helix", &plain, None).unwrap_err();
    assert!(
        matches!(err, ProjectOpError::Project(ProjectError::NotARepo(_))),
        "{err:?}"
    );
    // A name the project has: add once, then a second repo by the same name.
    let plan = add_repo::plan_add_repo(&s.paths, "helix", &s.repo, None).unwrap();
    add_repo::apply_add_repo(&s.paths, &plan).unwrap();
    let second = s.company.join("second");
    fs::create_dir_all(&second).unwrap();
    git(&second, &["init", "-q"]);
    let err = add_repo::plan_add_repo(&s.paths, "helix", &second, Some("helix-v2")).unwrap_err();
    assert!(
        err.to_string()
            .contains("already has a repo named helix-v2"),
        "{err}"
    );
    // The same repo again.
    let err = add_repo::plan_add_repo(&s.paths, "helix", &s.repo, None).unwrap_err();
    assert!(
        err.to_string().contains("already a repo of project helix"),
        "{err}"
    );
}

#[test]
fn a_dry_run_leaves_the_registry_and_the_project_as_they_were() {
    let s = setup();
    let registry = registry_bytes(&s.paths);
    let db = Db::open(&s.paths, Some("helix")).expect("state.db");
    let before = (
        db.load_notes().wait().unwrap(),
        db.max_ids().wait().unwrap().activity,
    );
    drop(db);
    let plan = add_repo::plan_add_repo(&s.paths, "helix", &s.repo, Some("Helix V2")).expect("plan");
    assert_eq!(plan.repo.name, "helix-v2");
    assert_eq!(registry_bytes(&s.paths), registry, "the registry changed");
    assert!(repos_of(&s.paths, "helix").is_empty());
    let db = Db::open(&s.paths, Some("helix")).expect("state.db");
    let after = (
        db.load_notes().wait().unwrap(),
        db.max_ids().wait().unwrap().activity,
    );
    assert_eq!(after, before, "the project's state changed");
    assert!(!s.paths.recipe("helix").exists(), "a recipe was written");
}
