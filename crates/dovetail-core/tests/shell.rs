//! Integration tests for `!` local shell commands (task #44) and CWD resolution (Decision #82).

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{
    COORDINATOR, Harness, call_coordinator, committed_repo, finished_turns, fixture, fresh_fixture,
    journal, make_task, prompt, start_on, test_paths, wait_started,
};
use dovetail_api::{
    Command, Snapshot,
    agent::{AgentId, AgentKind},
    conversation::{ConversationCommand, EntryKind},
    journal::JournalCommand,
};
use dovetail_core::config::Config;
use dovetail_core::db::Db;
use dovetail_core::projects;
use dovetail_driver::Sent;

fn shell_entries(snap: &Snapshot, agent: &str) -> Vec<String> {
    snap.conversations
        .get(&AgentId(agent.into()))
        .map(|tail| {
            tail.entries
                .iter()
                .filter(|e| e.kind == EntryKind::Shell)
                .map(|e| e.text.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn finished_shell_output(snap: &Snapshot, agent: &str, count: usize) -> bool {
    let entries = shell_entries(snap, agent);
    entries.len() >= count && entries.iter().all(|t| !t.ends_with("(running…)"))
}

fn assistant_count(snap: &Snapshot, agent: &str) -> usize {
    snap.conversations
        .get(&AgentId(agent.into()))
        .map(|tail| {
            tail.entries
                .iter()
                .filter(|e| e.kind == EntryKind::Assistant)
                .count()
        })
        .unwrap_or(0)
}

fn run_shell(h: &Harness, agent: &str, command: &str) {
    h.send(Command::Conversation(ConversationCommand::RunShell {
        agent: AgentId(agent.into()),
        command: command.into(),
    }));
}

fn user_sent_texts(fake: &dovetail_driver::FakeDriver) -> Vec<String> {
    fake.sent()
        .into_iter()
        .filter_map(|s| match s {
            Sent::User(text) => Some(text),
            _ => None,
        })
        .collect()
}

// --- Decision #82: CWD resolution ---

#[test]
fn cwd_single_repo_coordinator_runs_in_repo_root() {
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    let expected = h.repo.canonicalize().expect("canonical repo");

    run_shell(&h, COORDINATOR, "pwd -P");
    h.wait_for("shell command finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });

    let entries = shell_entries(&h.snap, COORDINATOR);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], format!("$ pwd -P\n{}", expected.display()));
    assert!(
        fake.started_specs().is_empty(),
        "shell command must not wake the agent"
    );
    h.quit();
}

#[test]
fn cwd_multi_repo_coordinator_runs_in_home_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = test_paths(dir.path());
    let repo_a = committed_repo(dir.path(), "alpha");
    let repo_b = committed_repo(dir.path(), "beta");

    let db = Db::open(&paths, None).expect("registry");
    let _ = db
        .create_project("multi".into(), "Multi".into(), None, None, None)
        .wait()
        .expect("project");
    let _ = db
        .add_repo("multi".into(), projects::repo_at(&repo_a, None).expect("a"))
        .wait()
        .expect("add a");
    let project = db
        .add_repo("multi".into(), projects::repo_at(&repo_b, None).expect("b"))
        .wait()
        .expect("add b");
    drop(db);

    let fake = fixture("plain_turn");
    let mut h = Harness::start_project(fake, paths.clone(), project);
    let expected = paths.project_home("multi");

    run_shell(&h, COORDINATOR, "pwd -P");
    h.wait_for("shell command finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });

    let expected = expected.canonicalize().expect("canonical home");
    let entries = shell_entries(&h.snap, COORDINATOR);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], format!("$ pwd -P\n{}", expected.display()));
    h.quit();
}

#[test]
fn cwd_research_coordinator_runs_in_home_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = test_paths(dir.path());
    let db = Db::open(&paths, None).expect("registry");
    let made = db
        .register_research("notes".into(), "Notes".into())
        .wait()
        .expect("register")
        .expect("new");
    let project = projects::open(&db, &made.id).expect("open");
    drop(db);

    let fake = fixture("plain_turn");
    let mut h = Harness::start_project(fake, paths.clone(), project);
    let expected = paths.project_home("notes");

    run_shell(&h, COORDINATOR, "pwd -P");
    h.wait_for("shell command finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });

    let expected = expected.canonicalize().expect("canonical home");
    let entries = shell_entries(&h.snap, COORDINATOR);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], format!("$ pwd -P\n{}", expected.display()));
    h.quit();
}

#[test]
fn cwd_slice_runs_in_slice_worktree() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = test_paths(dir.path());
    let repo = committed_repo(dir.path(), "app");
    let db = Db::open(&paths, None).expect("registry");
    let _ = db
        .create_project("p".into(), "App".into(), None, None, None)
        .wait()
        .expect("project");
    let project = db
        .add_repo("p".into(), projects::repo_at(&repo, None).expect("repo"))
        .wait()
        .expect("add repo");
    drop(db);

    let fake = fixture("plain_turn");
    let mut h = Harness::start_project(fake, paths, project);
    make_task(&mut h);
    let (_, is_err) = call_coordinator(&h, start_on("worker", None, None));
    assert!(!is_err);
    h.wait_for("slice appears with worktree", |s| {
        s.agents
            .iter()
            .any(|a| a.kind == AgentKind::Slice && a.name == "worker" && a.worktree.is_some())
    });
    let slice = h
        .snap
        .agents
        .iter()
        .find(|a| a.kind == AgentKind::Slice && a.name == "worker")
        .expect("slice");
    let slice_id = slice.id.0.clone();
    let worktree: PathBuf = slice
        .worktree
        .as_ref()
        .map(|w| w.path.clone())
        .expect("slice worktree");
    // FakeDriver does not materialize the worktree directory on disk; create it so `sh` can chdir.
    std::fs::create_dir_all(&worktree).expect("worktree dir");
    let expected = worktree.canonicalize().expect("canonical worktree");

    run_shell(&h, &slice_id, "pwd -P");
    h.wait_for("slice shell finished", |s| {
        finished_shell_output(s, &slice_id, 1)
    });

    let entries = shell_entries(&h.snap, &slice_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], format!("$ pwd -P\n{}", expected.display()));
    h.quit();
}

// --- pending_shell injection & clearing ---

#[test]
fn pending_shell_injected_into_next_prompt_once_and_transcript_stays_raw() {
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());

    run_shell(&h, COORDINATOR, "echo hello-from-shell");
    h.wait_for("shell finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });
    assert!(
        fake.started_specs().is_empty(),
        "shell run does not start the agent"
    );

    prompt(&h, "what did I just run?");
    h.wait_for("first reply", |s| finished_turns(s) == 1);

    let sent = user_sent_texts(&fake);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].contains("<shell_command cwd="),
        "driver prompt should include shell XML: {}",
        sent[0]
    );
    assert!(
        sent[0].contains("$ echo hello-from-shell\nhello-from-shell\n</shell_command>"),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].ends_with("\n\nwhat did I just run?"),
        "raw user prompt follows the XML block: {}",
        sent[0]
    );

    // The conversation entry shown to the user keeps only their raw prompt text.
    let user_entries: Vec<&str> = h
        .snap
        .conversations
        .get(&AgentId(COORDINATOR.into()))
        .expect("conversation")
        .entries
        .iter()
        .filter(|e| e.kind == EntryKind::User)
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(user_entries, vec!["what did I just run?"]);

    // A second prompt does not re-inject the already-consumed shell output.
    prompt(&h, "follow up");
    h.wait_for("second reply", |s| assistant_count(s, COORDINATOR) == 2);
    let sent = user_sent_texts(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1], "follow up");
    h.quit();
}

#[test]
fn pending_shell_cleared_on_fresh_session() {
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());

    prompt(&h, "initial");
    h.wait_for("initial reply", |s| finished_turns(s) == 1);

    run_shell(&h, COORDINATOR, "echo stale-before-fresh");
    h.wait_for("shell finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });

    h.send(Command::Journal(JournalCommand::FreshSession));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().len() < 2 {
        assert!(Instant::now() < deadline, "fresh session never started");
        std::thread::sleep(Duration::from_millis(10));
    }

    prompt(&h, "after fresh");
    let deadline = Instant::now() + Duration::from_secs(5);
    while user_sent_texts(&fake).len() < 2 {
        assert!(Instant::now() < deadline, "after fresh prompt never sent");
        std::thread::sleep(Duration::from_millis(10));
    }

    let sent = user_sent_texts(&fake);
    let after = sent.last().expect("after fresh prompt");
    assert_eq!(after, "after fresh");
    assert!(!after.contains("stale-before-fresh"));
    assert!(!after.contains("<shell_command"));
    h.quit();
}

#[test]
fn pending_shell_cleared_on_handoff() {
    let fake = fresh_fixture(4);
    let mut h = Harness::start(fake.clone(), true, Config::default());

    prompt(&h, "initial");
    h.wait_for("initial reply", |s| finished_turns(s) == 1);

    run_shell(&h, COORDINATOR, "echo stale-before-handoff");
    h.wait_for("shell finished", |s| {
        finished_shell_output(s, COORDINATOR, 1)
    });

    h.send(Command::Journal(JournalCommand::Handoff));
    h.wait_for("handoff closing", |s| journal(s).closing);
    fake.resume();
    wait_started(&fake, 2);
    h.wait_for("handoff finished", |s| !journal(s).closing);

    let sent = user_sent_texts(&fake);
    assert!(
        sent.iter().all(|t| !t.contains("stale-before-handoff")),
        "handoff seed must not contain pre-handoff shell output: {sent:?}"
    );
    assert!(
        sent.iter().all(|t| !t.contains("<shell_command")),
        "handoff seed must not contain <shell_command>: {sent:?}"
    );

    // Also make sure a user prompt after handoff doesn't see the cleared shell result.
    prompt(&h, "after handoff");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !user_sent_texts(&fake).iter().any(|t| t == "after handoff") {
        assert!(Instant::now() < deadline, "post-handoff prompt never sent");
        std::thread::sleep(Duration::from_millis(10));
    }
    let sent = user_sent_texts(&fake);
    assert!(
        sent.iter().all(|t| !t.contains("stale-before-handoff")),
        "{sent:?}"
    );
    h.quit();
}
