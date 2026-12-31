//! Areas and their jobs (ADR 0038, 0040): records and notes, and a job through its stages on
//! fake sessions, in a real code copy.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use dovetail_api::agents::area::{
    AreaCommand, AreaPath, Job, JobId, JobSize, JobState, MAX_AREAS, NOTES_MAX, Stage, StageResult,
    area_agent,
};
use dovetail_api::{
    Command, Snapshot,
    agent::{AgentId, AgentKind},
    conversation::ConversationCommand,
    inbox::{InboxCommand, InboxId, InboxKind, PermissionAnswer, REMOVE_WORKTREE_PERMISSION},
    task::{TaskId, TaskStatus},
};
use dovetail_core::config::Config;
use dovetail_driver::{DriverEvent, ExitInfo, FakeDriver, ReplayOptions, Sent};
use dovetail_tools::Tool;
use dovetail_tools::area::{
    AreaTool, CloseArea, CreateArea, DecideJob, JobDecision, StartJob, UpdateArea,
};
use dovetail_tools::coordination::{CoordinationTool, FinishStage};

/// Sessions that stay open until the test ends them.
fn open_sessions() -> FakeDriver {
    fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![0],
        ..ReplayOptions::default()
    })
}

/// A project on a real repo, its coordinator running, with task #1.
fn start(driver: FakeDriver) -> (tempfile::TempDir, Harness) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    let mut h = Harness::start_in(driver, paths, Some(repo));
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);
    make_task(&mut h);
    (dir, h)
}

fn create(h: &Harness, name: &str, notes: &str) -> (String, bool) {
    h.call(Tool::Area(AreaTool::Create(CreateArea {
        name: name.into(),
        paths: vec![AreaPath {
            repo: None,
            path: format!("crates/{name}"),
        }],
        notes: notes.into(),
    })))
}

fn start_job(h: &Harness, area: &str, size: JobSize) {
    let (text, failed) = h.call(Tool::Area(AreaTool::StartJob(StartJob {
        area: area.into(),
        title: None,
        task: TaskId(1),
        brief: "Make the greeting friendly.".into(),
        size,
        repo: None,
        model: None,
        effort: None,
    })));
    assert!(!failed, "{text}");
}

fn finish(
    h: &Harness,
    agent: &AgentId,
    result: StageResult,
    page: &str,
    notes: &str,
) -> (String, bool) {
    let finish = FinishStage {
        result,
        why: "because".into(),
        page: page.into(),
        notes: notes.into(),
    };
    result_text(socket_call(
        &h.socket(),
        tool(
            &agent.0,
            Tool::Coordination(CoordinationTool::FinishStage(finish)),
        ),
    ))
}

fn job(s: &Snapshot, id: i64) -> Option<&Job> {
    s.areas
        .iter()
        .flat_map(|a| &a.jobs)
        .find(|j| j.id == JobId(id))
}

fn at(s: &Snapshot, id: i64, state: JobState, stage: Option<Stage>) -> bool {
    job(s, id).is_some_and(|j| (j.state, j.stage) == (state, stage))
}

/// The session started last ends, as one does whose input was closed.
fn end_latest(h: &Harness) {
    h.fake.send_event(DriverEvent::Exited(ExitInfo {
        code: Some(0),
        signal: None,
        success: true,
        stderr_tail: Vec::new(),
    }));
}

fn copy_of(h: &Harness) -> PathBuf {
    h.repo.join(".worktrees/copy-1")
}

fn commit(copy: &Path, file: &str) {
    std::fs::write(copy.join(file), "hello").unwrap();
    git(copy, &["add", "."]);
    git(copy, &["commit", "-qm", file]);
}

fn area_id(h: &Harness, name: &str) -> AgentId {
    let area = h.snap.areas.iter().find(|a| a.name == name);
    area_agent(area.expect("the area").id)
}

fn reviewer(s: &Snapshot) -> Option<AgentId> {
    let found = s.agents.iter().find(|a| a.kind == AgentKind::Reviewer);
    found.map(|a| a.id.clone())
}

fn shutdowns(h: &Harness) -> usize {
    let sent = h.fake.sent();
    sent.iter()
        .filter(|s| matches!(s, Sent::Shutdown(_)))
        .count()
}

/// The area `name` is at work on job 1: its session is session `n`.
fn wait_building(h: &mut Harness, n: usize) {
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, n);
    h.wait_for_note("Make the greeting friendly.");
}

#[test]
fn a_job_is_built_reviewed_sent_back_and_landed() {
    let (_dir, mut h) = start(open_sessions());
    let (text, failed) = create(&h, "core", "Mind the lock order.");
    assert!(!failed, "{text}");
    start_job(&h, "core", JobSize::Medium);
    wait_building(&mut h, 2);
    let area = area_id(&h, "core");
    let copy = copy_of(&h);

    // It works in the code copy, and knows its notes.
    let spec = h.fake.started_specs().pop().unwrap();
    assert_eq!(spec.cwd, copy);
    let told = read(&spec.append_system_prompt_file.unwrap());
    assert!(told.contains("Mind the lock order."), "{told}");

    // Nothing is taken over that is not committed, or that is not there.
    std::fs::write(copy.join("greeting"), "hello").unwrap();
    let (text, failed) = finish(&h, &area, StageResult::Pass, "", "");
    assert!(failed && text.contains("greeting"), "{text}");
    std::fs::remove_file(copy.join("greeting")).unwrap();
    let (text, failed) = finish(&h, &area, StageResult::Pass, "", "");
    assert!(failed && text.contains("no commits"), "{text}");

    commit(&copy, "greeting");
    let (text, failed) = finish(&h, &area, StageResult::Pass, "I am proud of it", "");
    assert!(!failed, "{text}");
    // The reviewer starts only once the area's session has ended.
    h.drain(std::time::Duration::from_millis(200));
    assert_eq!(h.fake.started_specs().len(), 2);
    end_latest(&h);
    wait_specs(&h.fake, 3);
    h.wait_for("a reviewer", |s| reviewer(s).is_some());
    let spec = h.fake.started_specs().pop().unwrap();
    assert_eq!(spec.cwd, copy);
    // It is not told what the area thinks of its own work, and it cannot change files.
    assert!(!sent_users(&h.fake).iter().any(|t| t.contains("proud")));
    assert!(format!("{spec:?}").contains("DontAsk"), "{spec:?}");

    // Sent back: the area goes on in its own chat, with the findings.
    let first = reviewer(&h.snap).unwrap();
    let (text, failed) = finish(&h, &first, StageResult::Back, "It greets nobody.", "");
    assert!(!failed, "{text}");
    end_latest(&h);
    h.wait_for_note("It greets nobody.");
    wait_specs(&h.fake, 4);
    h.wait_for("the fix", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build)) && reviewer(s).is_none()
    });

    commit(&copy, "greeting2");
    let (text, failed) = finish(&h, &area, StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    end_latest(&h);
    wait_specs(&h.fake, 5);
    h.wait_for("a second reviewer", |s| {
        reviewer(s).is_some_and(|r| r != first)
    });
    let second = reviewer(&h.snap).unwrap();
    let (text, failed) = finish(&h, &second, StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    end_latest(&h);
    wait_specs(&h.fake, 6);
    h.wait_for("landing", |s| {
        at(s, 1, JobState::Running, Some(Stage::Land))
    });

    // Landing needs the notes.
    let (text, failed) = finish(&h, &area, StageResult::Pass, "", "");
    assert!(failed && text.contains("notes"), "{text}");
    let long = "x".repeat(NOTES_MAX + 1);
    let (_, failed) = finish(&h, &area, StageResult::Pass, "", &long);
    assert!(failed);
    let (text, failed) = finish(
        &h,
        &area,
        StageResult::Pass,
        "",
        "Greetings live in greeting.",
    );
    assert!(!failed, "{text}");
    h.wait_for("the end", |s| {
        at(s, 1, JobState::Done, None) && task_status(s, 1) == Some(TaskStatus::Review)
    });
    end_latest(&h);
    h.wait_for("the area is off", |s| {
        s.agents
            .iter()
            .any(|a| a.id == area && a.worktree.is_none() && a.task.is_none())
    });
    h.wait_for_note("job 1 of area core on task #1 is finished");
    // The copy stays for the next job; the branch is free.
    assert!(copy.join(".git").exists());
    poll_until(
        "the copy to be handed back",
        std::time::Duration::from_secs(5),
        || {
            std::fs::read_to_string(h.repo.join(".git/worktrees/copy-1/HEAD"))
                .is_ok_and(|head| !head.starts_with("ref:"))
        },
    );

    // The notes outlive the app.
    let paths = h.paths.clone();
    let repo = h.repo.clone();
    let _dir2 = h.quit();
    let h = Harness::start_in(open_sessions(), paths, Some(repo));
    assert_eq!(h.snap.areas[0].notes, "Greetings live in greeting.");
    assert!(at(&h.snap, 1, JobState::Done, None));
}

#[test]
fn two_reviews_that_send_it_back_stop_the_job_until_somebody_decides() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    start_job(&h, "core", JobSize::Medium);
    wait_building(&mut h, 2);
    let area = area_id(&h, "core");
    commit(&copy_of(&h), "a");
    let mut last = None;
    for round in 0..2 {
        let (text, failed) = finish(&h, &area, StageResult::Pass, "", "");
        assert!(!failed, "{text}");
        end_latest(&h);
        wait_specs(&h.fake, 3 + 2 * round);
        h.wait_for("a reviewer", |s| {
            reviewer(s).is_some() && reviewer(s) != last
        });
        last = reviewer(&h.snap);
        let reviewer = last.clone().unwrap();
        let (text, failed) = finish(&h, &reviewer, StageResult::Back, "Still wrong.", "");
        assert!(!failed, "{text}");
        end_latest(&h);
        if round == 0 {
            wait_specs(&h.fake, 4);
        }
    }
    h.wait_for("the stop", |s| {
        at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    h.wait_for_note("has stopped in the stage build");
    h.drain(std::time::Duration::from_millis(200));
    assert_eq!(h.fake.started_specs().len(), 5);

    let (text, failed) = h.call(Tool::Area(AreaTool::DecideJob(DecideJob {
        job: JobId(1),
        decision: JobDecision::Continue,
        message: "Leave the colours alone.".into(),
    })));
    assert!(!failed, "{text}");
    let told = h.wait_for_note("Leave the colours alone.");
    assert!(told.contains("Still wrong."), "{told}");
    h.wait_for("it goes on", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
}

#[test]
fn a_small_job_lands_in_the_same_session_and_the_next_one_waits_for_it() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    create(&h, "screens", "");
    start_job(&h, "core", JobSize::Small);
    start_job(&h, "screens", JobSize::Small);
    wait_building(&mut h, 2);
    let core = area_id(&h, "core");
    h.wait_for("the queue", |s| at(s, 2, JobState::Queued, None));

    commit(&copy_of(&h), "a");
    let (text, failed) = finish(&h, &core, StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    h.wait_for("landing", |s| {
        at(s, 1, JobState::Running, Some(Stage::Land))
    });
    assert_eq!(shutdowns(&h), 0);
    let (text, failed) = finish(&h, &core, StageResult::Pass, "", "Notes.");
    assert!(!failed, "{text}");
    h.drain(std::time::Duration::from_millis(200));
    assert!(at(&h.snap, 2, JobState::Queued, None));
    end_latest(&h);
    wait_specs(&h.fake, 3);
    h.wait_for("the second job", |s| {
        at(s, 2, JobState::Running, Some(Stage::Build))
    });
    // Its branch starts from the default branch, not from the first job's.
    assert!(!copy_of(&h).join("a").exists());
}

#[test]
fn unsaved_work_in_the_code_copy_is_never_lost_without_a_yes() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    let copy = copy_of(&h);
    git(
        &h.repo,
        &["worktree", "add", "-q", "--detach", copy.to_str().unwrap()],
    );
    std::fs::write(copy.join("precious"), "mine").unwrap();
    start_job(&h, "core", JobSize::Small);
    h.wait_for("the question", |s| {
        copy_question(s).is_some() && at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    assert!(copy.join("precious").exists());
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: copy_question(&h.snap).unwrap(),
        answer: PermissionAnswer::Allow,
    }));
    wait_building(&mut h, 2);
    assert!(!copy.join("precious").exists());
}

/// The open question whether the unsaved work in the code copy may go.
fn copy_question(s: &Snapshot) -> Option<InboxId> {
    s.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Permission { tool, .. } if tool == REMOVE_WORKTREE_PERMISSION => Some(i.id),
        _ => None,
    })
}

#[test]
fn the_question_about_unsaved_work_outlives_a_restart_and_not_the_wait() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    let copy = copy_of(&h);
    git(
        &h.repo,
        &["worktree", "add", "-q", "--detach", copy.to_str().unwrap()],
    );
    std::fs::write(copy.join("precious"), "mine").unwrap();
    // Dovetail's own link is no unsaved work, whatever is recorded about it.
    std::fs::write(h.repo.join(".env"), "X=1").unwrap();
    std::os::unix::fs::symlink(h.repo.join(".env"), copy.join(".env")).unwrap();
    start_job(&h, "core", JobSize::Small);
    h.wait_for("the question", |s| {
        copy_question(s).is_some() && at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    let first = copy_question(&h.snap);
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();

    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    h.wait_for("the question again", |s| {
        copy_question(s).is_some_and(|q| Some(q) != first)
            && at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    let late = copy_question(&h.snap).unwrap();
    prompt(&h, "hi");
    // The user saves it by hand and the job goes on: a late yes must not remove the copy.
    std::fs::remove_file(copy.join("precious")).unwrap();
    let (text, failed) = h.call(Tool::Area(AreaTool::DecideJob(DecideJob {
        job: JobId(1),
        decision: JobDecision::Continue,
        message: "It is saved.".into(),
    })));
    assert!(!failed, "{text}");
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build)) && copy_question(s).is_none()
    });
    h.wait_for_note("It is saved.");
    std::fs::write(copy.join("new"), "work").unwrap();
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: late,
        answer: PermissionAnswer::Allow,
    }));
    h.drain(std::time::Duration::from_millis(300));
    assert!(copy.join("new").exists());
}

#[test]
fn a_job_never_goes_on_with_a_branch_that_was_there_before() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    git(&h.repo, &["branch", "dovetail/core-1"]);
    start_job(&h, "core", JobSize::Small);
    wait_building(&mut h, 2);
    h.wait_for("its own branch", |s| {
        job(s, 1).is_some_and(|j| j.branch.as_deref() == Some("dovetail/core-1-2"))
    });
    h.wait_for_note("on branch `dovetail/core-1-2`");
}

#[test]
fn notes_changed_during_a_job_reach_its_landing() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "Old.");
    create(&h, "other", "Theirs.");
    start_job(&h, "core", JobSize::Small);
    wait_building(&mut h, 2);
    let (text, failed) = h.call(Tool::Area(AreaTool::Close(CloseArea {
        area: "other".into(),
        into: Some("core".into()),
    })));
    assert!(failed && text.contains("core still has a job"), "{text}");
    let area = h.snap.areas.iter().find(|a| a.name == "core").unwrap().id;
    let set = |notes: &str, from: &str| {
        Command::Area(AreaCommand::SetNotes {
            area,
            notes: notes.into(),
            from: from.into(),
        })
    };
    h.send(set("From the user.", "Old."));
    h.wait_for("the notes", |s| {
        s.areas.iter().any(|a| a.notes == "From the user.")
    });
    // Written from notes that are not there any more.
    h.send(set("Stale.", "Old."));
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|f| f.contains("meanwhile"))
    });

    commit(&copy_of(&h), "a");
    let (text, failed) = finish(&h, &area_agent(area), StageResult::Pass, "", "");
    assert!(!failed && text.contains("From the user."), "{text}");
    h.wait_for("landing", |s| {
        at(s, 1, JobState::Running, Some(Stage::Land))
    });
    h.send(set("Even newer.", "From the user."));
    h.wait_for_note("Even newer.");
}

#[test]
fn a_restart_stops_the_job_and_a_message_from_the_user_goes_on_with_it() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    start_job(&h, "core", JobSize::Medium);
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "a");
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();

    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    h.wait_for("the stopped job", |s| {
        at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    assert!(copy_of(&h).join("a").exists());
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: area_id(&h, "core"),
        text: "go on".into(),
        attachments: Vec::new(),
        effort: None,
    }));
    h.wait_for("it goes on", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    h.wait_for_note("go on");
}

#[test]
fn a_dropped_job_keeps_its_work_and_frees_the_area() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    start_job(&h, "core", JobSize::Small);
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "a");
    h.send(Command::Area(AreaCommand::StopJob { job: JobId(1) }));
    h.wait_for("the drop", |s| at(s, 1, JobState::Dropped, None));
    end_latest(&h);
    let area = area_id(&h, "core");
    h.wait_for("the area is off", |s| {
        s.agents
            .iter()
            .any(|a| a.id == area && a.worktree.is_none())
    });
    git(&h.repo, &["rev-parse", "--verify", "dovetail/core-1"]);
    // Off, it takes no messages.
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: area,
        text: "hello?".into(),
        attachments: Vec::new(),
        effort: None,
    }));
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|f| f.contains("core is off"))
    });
}

#[test]
fn at_most_six_areas_and_a_merge_keeps_the_notes() {
    let mut h = Harness::start(open_sessions(), true, Config::default());
    for n in 0..MAX_AREAS {
        let (text, failed) = create(&h, &format!("a{n}"), &format!("note {n}"));
        assert!(!failed, "{text}");
    }
    h.wait_for("six areas", |s| s.areas.len() == MAX_AREAS);
    let (text, failed) = create(&h, "one-more", "");
    assert!(failed && text.contains("a0"), "{text}");

    let (text, failed) = h.call(Tool::Area(AreaTool::Close(CloseArea {
        area: "a1".into(),
        into: Some("a0".into()),
    })));
    assert!(!failed, "{text}");
    h.wait_for("the merge", |s| s.areas.len() == MAX_AREAS - 1);
    let into = &h.snap.areas[0];
    assert!(into.notes.contains("note 0") && into.notes.contains("note 1"));
    assert_eq!(into.paths.len(), 2);

    let (_, failed) = h.call(Tool::Area(AreaTool::Update(UpdateArea {
        area: "a2".into(),
        name: Some("a3".into()),
        paths: None,
        notes: None,
    })));
    assert!(failed, "two areas may not share a name");
}
