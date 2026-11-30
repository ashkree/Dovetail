//! Recognising a moved repo at startup (ADR 0033 point 2): `locate` on a folder that shares a
//! root commit with a registered repo whose old path is gone, the prompt event, and accepting it.

mod common;

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use dovetail_api::{
    Command, Event,
    project::{ProjectCommand, ProjectEvent, ProjectId},
};
use dovetail_core::paths::Paths;
use dovetail_core::projects::{self, Resolution};

fn scratch() -> (tempfile::TempDir, Paths, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().canonicalize().unwrap();
    let paths = Paths {
        data: base.join("data"),
        config: base.join("config"),
        state: base.join("state"),
        runtime: base.join("run"),
    };
    let repo = base.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README"), "hi").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    (dir, paths, repo)
}

/// Registers `repo` as project `id` and returns its registry.
fn register(paths: &Paths, id: &str, repo: &Path) -> dovetail_core::db::Db {
    let db = dovetail_core::db::Db::open(paths, None).expect("registry");
    db.create_project(
        id.into(),
        id.into(),
        None,
        None,
        Some(projects::repo_at(repo, None).expect("repo")),
    )
    .wait()
    .expect("project");
    db
}

#[test]
fn a_moved_folder_is_recognised_and_a_clone_is_not() {
    let (dir, paths, repo) = scratch();
    let db = register(&paths, "shop", &repo);
    let base = dir.path().canonicalize().unwrap();

    // A clone while the original is in place: not a move.
    let clone = base.join("clone");
    git(&base, &["clone", "-q", repo.to_str().unwrap(), "clone"]);
    assert!(matches!(
        projects::locate(&db, &clone).unwrap(),
        Resolution::Candidate(_)
    ));

    // The folder moved: the old path is gone.
    let new = base.join("renamed");
    std::fs::rename(&repo, &new).unwrap();
    match projects::locate(&db, &new).unwrap() {
        Resolution::Moved {
            project,
            repo: found,
            old_path,
            candidate,
        } => {
            assert_eq!(project.id, "shop");
            assert_eq!(found.name, "shop");
            assert_eq!(old_path, repo);
            assert_eq!(candidate.repo_path, new);
        }
        other => panic!("not recognised: {other:?}"),
    }
    // With the original gone, the clone looks like its moved copy too.
    assert!(matches!(
        projects::locate(&db, &clone).unwrap(),
        Resolution::Moved { .. }
    ));
}

#[test]
fn a_symlink_at_the_old_path_still_counts_as_moved() {
    let (dir, paths, repo) = scratch();
    let db = register(&paths, "shop", &repo);
    let new = dir.path().canonicalize().unwrap().join("renamed");
    std::fs::rename(&repo, &new).unwrap();
    std::os::unix::fs::symlink(&new, &repo).unwrap();
    assert!(matches!(
        projects::locate(&db, &new).unwrap(),
        Resolution::Moved { .. }
    ));
}

#[test]
fn two_projects_matching_make_a_warning_not_a_prompt() {
    let (dir, paths, repo) = scratch();
    let base = dir.path().canonicalize().unwrap();
    for name in ["second", "third"] {
        git(&base, &["clone", "-q", repo.to_str().unwrap(), name]);
    }
    let second = base.join("second");
    let third = base.join("third");
    let db = register(&paths, "shop", &repo);
    register(&paths, "other", &second);
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::remove_dir_all(&second).unwrap();

    let resolution = projects::locate(&db, &third).unwrap();
    let Resolution::AmbiguousMove { matches, .. } = &resolution else {
        panic!("not ambiguous: {resolution:?}");
    };
    let mut ids: Vec<_> = matches.iter().map(|m| m.project.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["other", "shop"]);
    drop(db);

    RESOLUTION.with(|r| *r.borrow_mut() = Some(resolution));
    let mut h = Harness::start_with(
        fixture("plain_turn"),
        paths,
        Some(third.clone()),
        Default::default(),
    );
    let warning = h
        .snap
        .warnings
        .iter()
        .find(|w| w.id.0 == "moved-ambiguous")
        .expect("a warning")
        .text
        .clone();
    assert!(
        warning.contains("shop") && warning.contains("other"),
        "{warning}"
    );
    assert!(warning.contains("dovetail project move"), "{warning}");
    h.drain(Duration::from_millis(100));
    assert!(
        !h.events
            .iter()
            .any(|e| matches!(e, Event::Project(ProjectEvent::LooksMoved { .. })))
    );
    h.quit();
}

#[test]
fn accepting_re_points_the_registry_and_opens_the_project() {
    let (dir, paths, repo) = scratch();
    let db = register(&paths, "shop", &repo);
    // State the move must keep.
    let state = dovetail_core::db::Db::open(&paths, Some("shop")).unwrap();
    drop(state);
    drop(db);
    let base = dir.path().canonicalize().unwrap();
    let new = base.join("renamed");
    std::fs::rename(&repo, &new).unwrap();
    let db = dovetail_core::db::Db::open(&paths, None).unwrap();
    let resolution = projects::locate(&db, &new).unwrap();
    drop(db);
    assert!(matches!(resolution, Resolution::Moved { .. }));
    RESOLUTION.with(|r| *r.borrow_mut() = Some(resolution));

    let mut h = Harness::start_with(
        fixture("plain_turn"),
        paths.clone(),
        Some(new.clone()),
        Default::default(),
    );
    h.wait_until("the prompt", |h| {
        h.events.iter().any(|e| {
            matches!(e, Event::Project(ProjectEvent::LooksMoved { project, repo, old_path, path, .. })
                if project.0 == "shop" && repo == "shop" && *old_path == base.join("shop") && *path == new)
        })
    });
    h.send(Command::Project(ProjectCommand::AdoptMoved {
        project: ProjectId("shop".into()),
        repo: "shop".into(),
        to: new.clone(),
    }));
    h.wait_until("opening", |h| {
        h.events
            .iter()
            .any(|e| matches!(e, Event::Project(ProjectEvent::Opening { id }) if id.0 == "shop"))
    });
    // The move's one Activity note is the project's own (below): the folder's core posts none.
    assert!(
        !h.events.iter().any(|e| matches!(
            e,
            Event::Activity(dovetail_api::feed::ActivityEvent::Added(item))
                if item.text.starts_with("moved shop from")
        )),
        "the unregistered core posted the move's note too"
    );
    let core = h.core.take().unwrap();
    assert_eq!(core.switch_requested().as_deref(), Some("shop"));
    assert!(core.wait(Duration::from_secs(10)));

    let db = dovetail_core::db::Db::open(&paths, None).unwrap();
    let project = projects::find(&db, "shop").unwrap();
    assert_eq!(project.repos[0].path, new);
    let conn = rusqlite::Connection::open(paths.state_db("shop")).unwrap();
    let notes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM activity WHERE text LIKE 'moved shop from %'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(notes, 1);
}

#[test]
fn accepting_is_refused_while_another_dovetail_has_the_project_open() {
    let (dir, paths, repo) = scratch();
    drop(register(&paths, "shop", &repo));
    let base = dir.path().canonicalize().unwrap();
    let new = base.join("renamed");
    std::fs::rename(&repo, &new).unwrap();
    let db = dovetail_core::db::Db::open(&paths, None).unwrap();
    RESOLUTION.with(|r| *r.borrow_mut() = Some(projects::locate(&db, &new).unwrap()));
    drop(db);
    let mut h = Harness::start_with(
        fixture("plain_turn"),
        paths,
        Some(new.clone()),
        Default::default(),
    );
    // Something answers on the project's socket: another app holds it.
    let _other = UnixListener::bind(h.paths.socket("shop")).expect("socket");
    h.send(Command::Project(ProjectCommand::AdoptMoved {
        project: ProjectId("shop".into()),
        repo: "shop".into(),
        to: new,
    }));
    h.wait_until("the refusal", |h| !h.failures.is_empty());
    assert!(
        h.failures[0].contains("close Dovetail first: it is open on project shop"),
        "{:?}",
        h.failures
    );
    h.quit();
}
