//! Moving a registered repo (ADR 0033 point 1): the user moves the folder, Dovetail re-points
//! the repo, repairs its worktrees and keeps the project and its history.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use dovetail_api::{
    Command, Event,
    agent::{AgentCommand, AgentKind},
    project::{ProjectCommand, ProjectEvent, ProjectId},
};
use dovetail_core::paths::Paths;
use dovetail_core::relocate::{self, OldPath, RelocateError};
use dovetail_core::session::launch::claude_project_folder;
use dovetail_driver::{ReplayOptions, Sent};

/// Registers project `p` (account `mine`, so sessions use a temp Claude home) with `repo`, and
/// optionally a working directory, for the next harness.
fn register(paths: &Paths, repo: &Path, working_dir: Option<PathBuf>) {
    let db = dovetail_core::db::Db::open(paths, None).expect("registry");
    let mut project = db
        .create_project(
            "p".into(),
            "shop".into(),
            Some("mine".into()),
            None,
            Some(dovetail_core::projects::repo_at(repo, None).expect("repo")),
        )
        .wait()
        .expect("project");
    if let Some(wd) = working_dir {
        project = db
            .set_working_dir("p".into(), Some(wd))
            .wait()
            .expect("working dir");
    }
    drop(db);
    PROJECT.with(|p| *p.borrow_mut() = Some(project));
}

fn moved_to(h: &dovetail_api::Snapshot, to: &Path) -> bool {
    h.project
        .as_ref()
        .is_some_and(|p| p.repos.first().is_some_and(|r| r.path == to))
}

fn move_command(to: &Path) -> Command {
    Command::Project(ProjectCommand::MoveRepo {
        project: ProjectId("p".into()),
        repo: None,
        to: to.to_owned(),
        force: false,
    })
}

/// Row counts of every table in the project's `state.db`.
fn table_counts(paths: &Paths) -> Vec<(String, i64)> {
    let conn = rusqlite::Connection::open(paths.state_db("p")).expect("state.db");
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .filter(|n| !n.starts_with("sqlite_") && !n.contains("fts"))
        .map(|n| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM \"{n}\""), [], |r| r.get(0))
                .unwrap();
            (n, count)
        })
        .collect()
}

/// Waits until the DB thread has written the conversation the first turn produced (the prompt and
/// the reply): the snapshot shows a reply before its row is stored, and a count taken sooner
/// would see the row appear later and mistake it for the move's doing.
fn wait_for_conversation_rows(paths: &Paths, rows: i64) {
    poll_until(
        "the conversation to be stored",
        Duration::from_secs(10),
        || {
            let counts = table_counts(paths);
            let (_, n) = counts
                .iter()
                .find(|(name, _)| name == "conversation_entries")
                .expect("state.db has a conversation_entries table");
            *n >= rows
        },
    );
}

fn git_status_ok(dir: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--short"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn wait_specs_while(h: &mut Harness, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.fake.started_specs().len() < n {
        assert!(Instant::now() < deadline, "session {n} never started");
        h.drain(Duration::from_millis(20));
    }
}

/// The main case: idle slices in a legacy worktree (data folder) and in `.worktrees/`, a
/// recorded symlink, a recipe path, and a coordinator with the repo attached.
#[test]
fn moving_a_repo_with_idle_slices_keeps_the_project_and_repairs_everything() {
    let (dir, repo, paths) = repo_with_slices(&["a"]);
    let repo = repo.canonicalize().unwrap();
    let home = dir.path().join("profiles/mine");
    // A slice in `.worktrees/` that has run: its Claude Code folder must follow it.
    let wt_c = repo.join(".worktrees/c");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "dovetail/c",
            wt_c.to_str().unwrap(),
        ],
    );
    let transcript = claude_project_folder(&home, &wt_c).join("slice-c-session.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}\n").unwrap();
    seed(
        &paths,
        session_row(
            "slice-c",
            AgentKind::Slice,
            Some(wt_c.clone()),
            &home,
            transcript,
            None,
        ),
    );
    // A recorded symlink into the main checkout, in both worktrees.
    std::fs::write(repo.join(".env"), "X=1").unwrap();
    let wt_a = paths.worktrees("p").join("a");
    for (name, wt) in [("a", &wt_a), ("c", &wt_c)] {
        std::os::unix::fs::symlink(repo.join(".env"), wt.join(".env")).unwrap();
        let state = paths.setup_state("p", name);
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("links"), ".env\n").unwrap();
    }
    write_recipe(
        &paths,
        &format!(
            "# keep me\n[env]\nDATA = \"{}/data\" # mine\nOTHER = \"/elsewhere\"\n",
            repo.display()
        ),
    );
    register(&paths, &repo, None);

    let fake = fixture("plain_turn");
    let mut h = Harness::start_with(
        fake.clone(),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    prompt(&h, "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| finished_turns(s) > 0);
    assert_eq!(fake.started_specs()[0].add_dirs, vec![repo.clone()]);
    wait_for_conversation_rows(&paths, 2);
    let before = table_counts(&paths);

    let new = dir.path().canonicalize().unwrap().join("moved/shop");
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&repo, &new).unwrap();
    h.send(move_command(&new));
    h.wait_for("the repo at its new path", |s| moved_to(s, &new));
    let note = format!("moved repo from {} to {}", repo.display(), new.display());
    h.wait_for("the activity note", |s| {
        s.activity.iter().any(|a| a.text.starts_with(&note))
    });

    // The project and its history stay; only the move's note was added (and the coordinator's
    // note waiting for its next start).
    assert_eq!(h.snap.project.as_ref().map(|p| p.id.0.as_str()), Some("p"));
    let after = table_counts(&paths);
    for ((name, was), (_, now)) in before.iter().zip(&after) {
        if name == "activity" {
            assert!(now > was, "no activity note");
        } else if name != "coordinator_notes" {
            assert_eq!(was, now, "{name} changed");
        }
    }
    // Both kinds of worktree work again, and their links point at the new checkout.
    let new_c = new.join(".worktrees/c");
    assert!(git_status_ok(&wt_a), "legacy worktree");
    assert!(git_status_ok(&new_c), ".worktrees/ worktree");
    assert_eq!(
        std::fs::read_link(wt_a.join(".env")).unwrap(),
        new.join(".env")
    );
    assert_eq!(
        std::fs::read_link(new_c.join(".env")).unwrap(),
        new.join(".env")
    );
    // The recipe names the new path; comments and other values stay.
    let recipe = read(&paths.recipe("p"));
    assert_eq!(
        recipe,
        format!(
            "# keep me\n[env]\nDATA = \"{}/data\" # mine\nOTHER = \"/elsewhere\"\n",
            new.display()
        )
    );
    // The `.worktrees/` slice's worktree and Claude Code state followed it.
    let c = h
        .snap
        .agents
        .iter()
        .find(|a| a.id.0 == "slice-c")
        .expect("slice c");
    assert_eq!(
        c.worktree.as_ref().map(|w| w.path.clone()),
        Some(new_c.clone())
    );
    assert!(
        claude_project_folder(&home, &new_c)
            .join("slice-c-session.jsonl")
            .exists()
    );

    // The coordinator resumes with the new `--add-dir`.
    prompt(&h, "again");
    wait_specs_while(&mut h, 2);
    let again = fake.started_specs()[1].clone();
    assert!(again.resume, "the coordinator resumes");
    assert_eq!(again.add_dirs, vec![new.clone()]);
    wait_sent_containing(&fake, "moved from");

    // A new slice starts in the new checkout.
    h.send(Command::Agent(AgentCommand::NewSlice {
        task: None,
        name: "ui".into(),
        brief: "go".into(),
        repo: None,
    }));
    wait_specs_while(&mut h, 3);
    assert_eq!(fake.started_specs()[2].cwd, new);
    h.quit();
}

/// ADR 0033: a turn running in the coordinator stops the move, which names it.
#[test]
fn a_move_is_refused_while_a_turn_runs_naming_the_agents() {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    register(&paths, &repo, None);
    let fake = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![4],
        ..ReplayOptions::default()
    });
    let mut h = Harness::start_with(
        fake.clone(),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    prompt(&h, "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| {
        s.conversations.values().any(|t| {
            t.entries
                .iter()
                .any(|e| e.kind == dovetail_api::conversation::EntryKind::Assistant)
        })
    });
    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    h.send(move_command(&new));
    h.wait_until("the refusal", |h| !h.failures.is_empty());
    assert!(
        h.failures[0].contains("a turn is running (coordinator)"),
        "{:?}",
        h.failures
    );
    assert!(moved_to(&h.snap, &repo) || !moved_to(&h.snap, &new));
    fake.resume();
    h.quit();
}

/// The symlink left at the old path is offered for removal and removed on request; a real
/// folder is never removed.
#[test]
fn a_symlink_at_the_old_path_is_offered_and_removed_but_never_a_folder() {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    register(&paths, &repo, None);
    let mut h = Harness::start_with(
        fixture("plain_turn"),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    std::os::unix::fs::symlink(&new, &repo).unwrap();
    h.send(move_command(&new));
    h.wait_until("the moved event", |h| {
        h.events.iter().any(|e| {
            matches!(e, Event::Project(ProjectEvent::Moved { old_link: Some(l), .. }) if *l == repo)
        })
    });
    // A symlink to another registered repo is not the move's: refused, left in place.
    let other = dir.path().canonicalize().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&other)
            .status()
            .unwrap()
            .success()
    );
    let registry = dovetail_core::db::Db::open(&paths, None).expect("registry");
    registry
        .create_project(
            "q".into(),
            "other".into(),
            None,
            None,
            Some(dovetail_core::projects::repo_at(&other, None).expect("repo")),
        )
        .wait()
        .expect("project q");
    drop(registry);
    let to_other = dir.path().join("to-other");
    std::os::unix::fs::symlink(&other, &to_other).unwrap();
    h.send(Command::Project(ProjectCommand::RemoveOldLink {
        path: to_other.clone(),
        to: new.clone(),
    }));
    h.wait_until("the refusal", |h| !h.failures.is_empty());
    assert!(
        h.failures[0].contains("is not a symlink to"),
        "{:?}",
        h.failures
    );
    assert!(std::fs::symlink_metadata(&to_other).is_ok());
    h.failures.clear();

    h.send(Command::Project(ProjectCommand::RemoveOldLink {
        path: repo.clone(),
        to: new.clone(),
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::fs::symlink_metadata(&repo).is_ok() {
        assert!(Instant::now() < deadline, "the symlink is still there");
        h.drain(Duration::from_millis(20));
    }
    assert!(new.join(".git").exists());

    let folder = dir.path().join("real");
    std::fs::create_dir_all(&folder).unwrap();
    h.send(Command::Project(ProjectCommand::RemoveOldLink {
        path: folder.clone(),
        to: new.clone(),
    }));
    h.wait_until("the refusal", |h| !h.failures.is_empty());
    assert!(h.failures[0].contains("not a symlink"), "{:?}", h.failures);
    assert!(folder.is_dir());
    h.quit();
}

/// A working directory inside the repo moves with it: the coordinator's Claude Code folder is
/// carried and it resumes in the new place rather than starting fresh.
#[test]
fn a_working_dir_inside_the_repo_follows_it_and_the_coordinator_resumes() {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    let notes = repo.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    register(&paths, &repo, Some(notes.clone()));
    let home = dir.path().join("profiles/mine");
    let fake = fixture("plain_turn");
    let mut h = Harness::start_with(
        fake.clone(),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    prompt(&h, "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| finished_turns(s) > 0);
    assert_eq!(fake.started_specs()[0].cwd, notes);
    // What Claude Code would have filed for the session.
    let folder = claude_project_folder(&home, &notes);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("memory.md"), "kept").unwrap();

    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    h.send(move_command(&new));
    let new_notes = new.join("notes");
    h.wait_for("the new working directory", |s| {
        s.project
            .as_ref()
            .is_some_and(|p| p.working_dir.as_ref() == Some(&new_notes))
    });
    assert_eq!(
        read(&claude_project_folder(&home, &new_notes).join("memory.md")),
        "kept"
    );
    prompt(&h, "again");
    wait_specs_while(&mut h, 2);
    let again = fake.started_specs()[1].clone();
    assert_eq!(again.cwd, new_notes);
    assert!(again.resume, "resumed, not fresh");
    h.quit();
}

/// `:project dir` in the app (ADR 0031 §5): the coordinator restarts fresh in the new folder, and
/// its Claude Code memory is copied there; the old session keeps its own.
#[test]
fn a_working_dir_set_in_the_app_copies_the_coordinators_memory() {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    register(&paths, &repo, None);
    let home = dir.path().join("profiles/mine");
    let fake = fixture("plain_turn");
    let mut h = Harness::start_with(
        fake.clone(),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    prompt(&h, "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| finished_turns(s) > 0);
    let old = fake.started_specs()[0].cwd.clone();
    let memory = |cwd: &Path| claude_project_folder(&home, cwd).join("memory");
    std::fs::create_dir_all(memory(&old)).unwrap();
    std::fs::write(memory(&old).join("hosting.md"), "Cloudflare").unwrap();
    let company = dir.path().canonicalize().unwrap().join("company");
    std::fs::create_dir_all(&company).unwrap();

    h.send(Command::Project(ProjectCommand::SetWorkingDir {
        id: ProjectId("p".into()),
        path: Some(company.clone()),
    }));
    h.wait_for("the new working directory", |s| {
        s.project
            .as_ref()
            .is_some_and(|p| p.working_dir.as_ref() == Some(&company))
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !memory(&company).join("hosting.md").exists() {
        assert!(Instant::now() < deadline, "the memory was not copied");
        h.drain(Duration::from_millis(20));
    }
    assert_eq!(read(&memory(&company).join("hosting.md")), "Cloudflare");
    assert_eq!(read(&memory(&old).join("hosting.md")), "Cloudflare");
    h.quit();
}

// --- the checks, on `plan_move` directly ---

struct Scratch {
    dir: tempfile::TempDir,
    paths: Paths,
    repo: PathBuf,
}

/// Project `p` with one committed repo, registered (fingerprint captured).
fn scratch() -> Scratch {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = committed_repo(dir.path(), "repo");
    let paths = test_paths(dir.path());
    register(&paths, &repo, None);
    Scratch { dir, paths, repo }
}

fn plan(s: &Scratch, to: &Path, force: bool) -> Result<relocate::MovePlan, RelocateError> {
    let db = dovetail_core::db::Db::open(&s.paths, Some("p")).expect("db");
    let project = dovetail_core::projects::find(&db, "p").expect("project");
    relocate::plan_move(&db, &s.paths, &project, &[], None, to, force)
}

fn clone_of(repo: &Path, to: &Path) {
    let ok = std::process::Command::new("git")
        .args(["clone", "-q"])
        .arg(repo)
        .arg(to)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git clone");
}

#[test]
fn a_repo_still_at_its_old_path_has_not_moved() {
    let s = scratch();
    let copy = s.dir.path().canonicalize().unwrap().join("copy");
    clone_of(&s.repo, &copy);
    let err = plan(&s, &copy, false).unwrap_err();
    assert!(matches!(err, RelocateError::NotMoved { .. }), "{err}");
    assert!(err.to_string().contains("hasn't moved"));
    // The same folder typed again is no move either.
    assert!(matches!(
        plan(&s, &s.repo, false),
        Err(RelocateError::NotMoved { .. })
    ));
}

#[test]
fn the_new_path_must_be_the_same_repo_at_its_root() {
    let s = scratch();
    let new = s.dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&s.repo, &new).unwrap();
    std::fs::create_dir_all(new.join("src")).unwrap();
    assert!(matches!(
        plan(&s, &new.join("src"), false),
        Err(RelocateError::NotARepoRoot { root: Some(r), .. }) if r == new
    ));
    let other = committed_repo(s.dir.path(), "other");
    assert!(matches!(
        plan(&s, &other, false),
        Err(RelocateError::NotTheSameRepo { .. })
    ));
    let ok = plan(&s, &new, false).expect("a real move");
    assert_eq!(ok.to, new);
    assert_eq!(ok.old_path, OldPath::Gone);
}

#[test]
fn a_repo_another_project_has_is_refused() {
    let s = scratch();
    let theirs = s.dir.path().canonicalize().unwrap().join("theirs");
    clone_of(&s.repo, &theirs);
    let db = dovetail_core::db::Db::open(&s.paths, None).expect("registry");
    db.create_project(
        "q".into(),
        "other".into(),
        None,
        None,
        Some(dovetail_core::projects::repo_at(&theirs, None).unwrap()),
    )
    .wait()
    .unwrap();
    drop(db);
    std::fs::remove_dir_all(&s.repo).unwrap();
    let err = plan(&s, &theirs, false).unwrap_err();
    assert!(
        matches!(&err, RelocateError::Owned { project, .. } if project == "q"),
        "{err}"
    );
}

#[test]
fn an_empty_repo_moves_only_with_force() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("empty");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let repo = repo.canonicalize().unwrap();
    let paths = test_paths(dir.path());
    register(&paths, &repo, None);
    let s = Scratch { dir, paths, repo };
    let new = s.dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&s.repo, &new).unwrap();
    let err = plan(&s, &new, false).unwrap_err();
    assert!(
        matches!(err, RelocateError::NothingToCompare { .. }),
        "{err}"
    );
    assert!(err.to_string().contains("--force"));
    assert!(plan(&s, &new, true).is_ok());
}

/// The CLI path: plan and apply without an app, then the dry-run description.
#[test]
fn apply_move_updates_the_registry_and_rewrites_the_recipe() {
    let s = scratch();
    std::fs::create_dir_all(s.paths.recipe("p").parent().unwrap()).unwrap();
    std::fs::write(
        s.paths.recipe("p"),
        format!("research_dir = \"{}/docs\" # here\n", s.repo.display()),
    )
    .unwrap();
    let new = s.dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&s.repo, &new).unwrap();
    let planned = plan(&s, &new, false).unwrap();
    assert!(
        planned
            .describe()
            .iter()
            .any(|l| l.starts_with("rewrite research_dir")),
        "{:?}",
        planned.describe()
    );
    let db = dovetail_core::db::Db::open(&s.paths, Some("p")).expect("db");
    let report = relocate::apply_move(&db, &s.paths, &planned, &Default::default()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.project.repos[0].path, new);
    assert_eq!(report.project.repos[0].git_common_dir, new.join(".git"));
    assert_eq!(
        read(&s.paths.recipe("p")),
        format!("research_dir = \"{}/docs\" # here\n", new.display())
    );
    assert!(
        report.summary().starts_with("moved repo from "),
        "{}",
        report.summary()
    );
}

/// A coordinator still running (idle, between turns) when its working directory moves with the
/// repo: the move stops it, and carries its Claude Code folder once it has exited.
fn live_coordinator_in_the_repo() -> (tempfile::TempDir, Harness, PathBuf, PathBuf, PathBuf) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    let notes = repo.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    register(&paths, &repo, Some(notes.clone()));
    let home = dir.path().join("profiles/mine");
    // Paused after the first turn's `result`: idle, but its process has not exited.
    let fake = fresh_fixture(4);
    let mut h = Harness::start_with(fake, paths, None, profiles_config(dir.path()));
    prompt(&h, "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| finished_turns(s) > 0);
    let folder = claude_project_folder(&home, &notes);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("memory.md"), "kept").unwrap();
    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    h.send(move_command(&new));
    (dir, h, home, notes, new)
}

fn move_note(s: &dovetail_api::Snapshot) -> Option<String> {
    s.activity
        .iter()
        .find(|a| a.text.starts_with("moved repo from"))
        .map(|a| a.text.clone())
}

#[test]
fn a_stopped_session_is_carried_once_it_has_exited() {
    let (_dir, mut h, home, notes, new) = live_coordinator_in_the_repo();
    wait_sent_shutdown(&h.fake);
    // Not carried while it still runs.
    h.drain(Duration::from_millis(200));
    assert!(move_note(&h.snap).is_none(), "applied before the exit");
    assert!(
        claude_project_folder(&home, &notes)
            .join("memory.md")
            .exists()
    );
    h.fake.resume();
    h.wait_for("the move", |s| move_note(s).is_some());
    let note = move_note(&h.snap).unwrap();
    assert!(!note.contains("not done"), "{note}");
    assert_eq!(
        read(&claude_project_folder(&home, &new.join("notes")).join("memory.md")),
        "kept"
    );
    h.quit();
}

#[test]
fn a_session_that_does_not_exit_in_time_is_not_carried_and_is_named() {
    let (_dir, mut h, home, notes, new) = live_coordinator_in_the_repo();
    wait_sent_shutdown(&h.fake);
    h.wait_for("the move after the wait", |s| move_note(s).is_some());
    let note = move_note(&h.snap).unwrap();
    assert!(
        note.contains("coordinator was still running, so its Claude Code state stays filed under"),
        "{note}"
    );
    // Never renamed under a live writer.
    assert!(
        claude_project_folder(&home, &notes)
            .join("memory.md")
            .exists()
    );
    assert!(!claude_project_folder(&home, &new.join("notes")).exists());
    // The rest of the move happened.
    h.wait_for("the repo at its new path", |s| moved_to(s, &new));
    h.fake.resume();
    h.quit();
}

/// A slice in `.worktrees/c` that has run, with its transcript filed under its folder; returns
/// the temp dir, repo, paths, Claude home, worktree and transcript.
fn slice_that_has_run() -> (tempfile::TempDir, PathBuf, Paths, PathBuf, PathBuf, PathBuf) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let repo = repo.canonicalize().unwrap();
    let home = dir.path().join("profiles/mine");
    let wt = repo.join(".worktrees/c");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "dovetail/c",
            wt.to_str().unwrap(),
        ],
    );
    let transcript = claude_project_folder(&home, &wt).join("slice-c-session.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}\n").unwrap();
    seed(
        &paths,
        session_row(
            "slice-c",
            AgentKind::Slice,
            Some(wt.clone()),
            &home,
            transcript.clone(),
            None,
        ),
    );
    register(&paths, &repo, None);
    (dir, repo, paths, home, wt, transcript)
}

fn prompt_agent(h: &Harness, agent: &str, text: &str) {
    h.send(Command::Conversation(
        dovetail_api::conversation::ConversationCommand::Prompt {
            agent: dovetail_api::agent::AgentId(agent.into()),
            text: text.into(),
            attachments: Vec::new(),
            effort: None,
        },
    ));
}

/// ADR 0033: "Idle slices keep their sessions". A slice idle between turns keeps running
/// through the move; its Claude Code files are not touched under it.
#[test]
fn an_idle_slice_keeps_running_through_a_move() {
    let (dir, repo, paths, _home, _wt, transcript) = slice_that_has_run();
    // Paused after the first turn's `result`: idle, its process still running.
    let fake = fresh_fixture(4);
    let mut h = Harness::start_with(
        fake.clone(),
        paths.clone(),
        None,
        profiles_config(dir.path()),
    );
    prompt_agent(&h, "slice-c", "hello");
    wait_specs_while(&mut h, 1);
    h.wait_for("the reply", |s| finished_turns(s) > 0);

    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    h.send(move_command(&new));
    h.wait_for("the move", |s| move_note(s).is_some());
    let note = move_note(&h.snap).unwrap();
    assert!(note.contains("c kept running"), "{note}");
    assert!(!note.contains("not done"), "{note}");
    assert!(
        !fake.sent().iter().any(|s| matches!(s, Sent::Shutdown(_))),
        "the idle slice was stopped"
    );
    assert_eq!(fake.started_specs().len(), 1, "nothing restarted");
    // Still filed where its running process writes it.
    assert!(transcript.exists());
    // Its worktree path follows the move.
    let c = h.snap.agents.iter().find(|a| a.id.0 == "slice-c").unwrap();
    assert_eq!(
        c.worktree.as_ref().map(|w| w.path.clone()),
        Some(new.join(".worktrees/c"))
    );
    fake.resume();
    h.quit();
}

/// A slice that kept running through a move resumes in its new folder at its next start: its
/// transcript moves to the new folder's Claude Code project folder first, and only its own.
#[test]
fn a_slice_moved_while_running_resumes_in_its_new_folder() {
    let (dir, repo, paths, home, _wt, transcript) = slice_that_has_run();
    let other = transcript.with_file_name("someone-else.jsonl");
    std::fs::write(&other, "{}\n").unwrap();
    // What the move left: the repo and worktree moved, the transcript still filed under the old
    // folder (as a running session left it).
    let new = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&repo, &new).unwrap();
    git(
        &new,
        &[
            "worktree",
            "repair",
            new.join(".worktrees/c").to_str().unwrap(),
        ],
    );
    let db = dovetail_core::db::Db::open(&paths, Some("p")).expect("db");
    db.rewrite_agent_paths(repo.clone(), new.clone(), Vec::new())
        .wait()
        .expect("paths");
    drop(db);
    let reg = dovetail_core::db::Db::open(&paths, None).expect("registry");
    let project = reg.list_projects().wait().unwrap().remove(0);
    let identity = dovetail_core::projects::identify(&new).unwrap();
    reg.move_repo(
        "p".into(),
        project.repos[0].id,
        dovetail_core::db::NewRepo {
            name: project.repos[0].name.clone(),
            path: new.clone(),
            git_common_dir: identity.git_common_dir,
            fingerprint: None,
        },
        None,
    )
    .wait()
    .expect("registry move");
    drop(reg);

    let fake = fixture("plain_turn");
    let mut h = Harness::start_with(fake.clone(), paths, None, profiles_config(dir.path()));
    prompt_agent(&h, "slice-c", "again");
    wait_specs_while(&mut h, 1);
    let spec = fake.started_specs()[0].clone();
    let new_wt = new.join(".worktrees/c");
    assert_eq!(spec.cwd, new_wt);
    assert!(spec.resume, "it resumes rather than starting fresh");
    let carried = claude_project_folder(&home, &new_wt).join("slice-c-session.jsonl");
    assert!(carried.exists(), "its transcript followed it");
    assert!(!transcript.exists());
    assert!(other.exists(), "another session's file stays");
    h.quit();
}

/// Files under `dir`, relative, sorted.
fn files_under(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    if dir.is_dir() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

/// The real case: the repo's Claude Code folder holds its memory and four sessions from before
/// coordinators had their own folder, and no agent is recorded working in the repo. Claude has
/// already made the new folder with an empty `memory/`, or one with its own `MEMORY.md`
/// (`clash`). Returns the scratch, the Claude home, the new path and the move's report.
fn move_with_an_old_repo_folder(
    clash: bool,
) -> (Scratch, PathBuf, PathBuf, Vec<String>, relocate::MoveReport) {
    let s = scratch();
    let home = s.dir.path().join("claude");
    // A coordinator that ran in Dovetail's own folder: it is not in the repo, so it doesn't move.
    let coordinator_cwd = s.dir.path().join("coordinator-home");
    seed(
        &s.paths,
        session_row(
            "coordinator",
            AgentKind::Coordinator,
            None,
            &home,
            claude_project_folder(&home, &coordinator_cwd).join("c.jsonl"),
            None,
        ),
    );
    let old = claude_project_folder(&home, &s.repo);
    let put = |rel: &str, text: &str| {
        let path = old.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    put("memory/MEMORY.md", "old index");
    put("memory/no-scroll-animations.md", "a note");
    for n in 1..=4 {
        put(&format!("session-{n}.jsonl"), "{}");
        put(&format!("session-{n}/subagents/a.jsonl"), "{}");
    }
    let before = files_under(&old);
    let new = s.dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&s.repo, &new).unwrap();
    let new_memory = claude_project_folder(&home, &new).join("memory");
    std::fs::create_dir_all(&new_memory).unwrap();
    if clash {
        std::fs::write(new_memory.join("MEMORY.md"), "new index").unwrap();
    }

    let db = dovetail_core::db::Db::open(&s.paths, Some("p")).expect("db");
    let project = dovetail_core::projects::find(&db, "p").expect("project");
    let agents = db.load_agents().wait().expect("agents");
    let planned = relocate::plan_move(&db, &s.paths, &project, &agents, None, &new, false).unwrap();
    assert!(planned.agents.is_empty(), "{:?}", planned.agents);
    let line = format!(
        "carry Claude Code folder {} -> {} (10 file(s); memory: 2 note(s))",
        old.display(),
        claude_project_folder(&home, &new).display()
    );
    assert!(
        planned.describe().iter().any(|l| l.starts_with(&line)),
        "{:?}",
        planned.describe()
    );
    let report = relocate::apply_move(&db, &s.paths, &planned, &Default::default()).unwrap();
    (s, home, new, before, report)
}

#[test]
fn the_repo_folders_own_claude_state_follows_a_move_with_no_agent_in_it() {
    let (s, home, new, before, report) = move_with_an_old_repo_folder(false);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.folders, 1);
    assert!(report.summary().contains("1 Claude Code folder carried"));
    // Everything is in the new folder, nothing is lost, and the old folder is gone.
    assert_eq!(files_under(&claude_project_folder(&home, &new)), before);
    assert!(!claude_project_folder(&home, &s.repo).exists());
}

#[test]
fn a_memory_file_the_new_repo_folder_has_is_kept_and_named() {
    let (s, home, new, _, report) = move_with_an_old_repo_folder(true);
    let new_folder = claude_project_folder(&home, &new);
    assert_eq!(read(&new_folder.join("memory/MEMORY.md")), "new index");
    assert_eq!(
        read(&new_folder.join("memory/no-scroll-animations.md")),
        "a note"
    );
    assert!(new_folder.join("session-4.jsonl").exists());
    // The old index stays where it was, and the problem says so.
    let old = claude_project_folder(&home, &s.repo);
    assert_eq!(files_under(&old), ["memory/MEMORY.md"]);
    assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
    assert!(
        report.problems[0].contains("memory/MEMORY.md"),
        "{:?}",
        report.problems
    );
}
