//! Builds (ADR 0040): nothing starts without the user's go, nothing lands before their "good"
//! where trying comes first, and trying shares the code copy with the jobs.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use common::areas::*;
use common::*;
use dovetail_api::agent::{AgentCommand, AgentId, PermissionMode};
use dovetail_api::area::{JobId, JobSize, JobState, Stage, StageResult};
use dovetail_api::code::worktree::WorktreeCommand;
use dovetail_api::effort::{
    BuildId, BuildStage, EffortChange, EffortCommand, EffortStatus, TryState, UNSORTED_EFFORT,
};
use dovetail_api::inbox::{
    InboxCommand, InboxId, InboxKind, PermissionAnswer, START_JOB_PERMISSION,
};
use dovetail_api::task::{TaskChange, TaskCommand, TaskId, TaskStatus};
use dovetail_api::{Command, Snapshot};
use dovetail_driver::ReplayOptions;
use dovetail_tools::Tool;
use dovetail_tools::area::{AreaTool, CloseArea};

const BUILD: BuildId = BuildId(1);

fn at_stage(s: &Snapshot, stage: BuildStage) -> bool {
    build(s).stage == stage
}

/// Job `n` is built and committed by the area and passed by a new reviewer. `specs`: the
/// sessions that have started so far, its own among them.
fn build_and_review(h: &mut Harness, n: i64, specs: usize) {
    h.wait_for("the build", |s| {
        at(s, n, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, specs);
    let core = area_id(h, "core");
    commit(&copy_of(h), &format!("work{n}"));
    let (text, failed) = finish(h, &core, StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    end_latest(h);
    wait_specs(&h.fake, specs + 1);
    h.wait_for("a reviewer", |s| reviewer(s).is_some());
    let first = reviewer(&h.snap).unwrap();
    let (text, failed) = finish(h, &first, StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    end_latest(h);
    h.wait_for("the reviewer to go", |s| reviewer(s).is_none());
}

/// The area lands job `n` and its session ends.
fn land(h: &mut Harness, n: i64, specs: usize) {
    h.wait_for("landing", |s| {
        at(s, n, JobState::Running, Some(Stage::Land))
    });
    wait_specs(&h.fake, specs);
    let (text, failed) = finish(h, &area_id(h, "core"), StageResult::Pass, "", "Notes.");
    assert!(!failed, "{text}");
    end_latest(h);
}

fn branch_has(h: &Harness, branch: &str, file: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(&h.repo)
        .args(["cat-file", "-e", &format!("{branch}:{file}")])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// The core refused the last command, with these words.
fn refused(h: &mut Harness, words: &str) {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !h.failures.iter().any(|f| f.contains(words)) {
        assert!(
            std::time::Instant::now() < until,
            "{words}: {:?}",
            h.failures
        );
        h.drain(Duration::from_millis(20));
    }
}

fn job_question(s: &Snapshot) -> Option<InboxId> {
    s.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Permission { tool, .. } if tool == START_JOB_PERMISSION => Some(i.id),
        _ => None,
    })
}

fn allow_job(h: &mut Harness) {
    h.wait_for("the job's question", |s| job_question(s).is_some());
    let item = job_question(&h.snap).unwrap();
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("the answer", |s| job_question(s) != Some(item));
}

fn try_state(s: &Snapshot) -> Option<TryState> {
    s.trying.as_ref().map(|t| t.state.clone())
}

#[test]
fn nothing_starts_before_the_go() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    let (text, failed) = ask_for_job(&h, "core", JobSize::MEDIUM);
    assert!(failed && text.contains("efforts_propose_plan"), "{text}");
    let (text, failed) = propose(&mut h, "core");
    assert!(!failed, "{text}");
    h.wait_for("the plan", |s| plan_question(s).is_some());
    for size in [JobSize::MEDIUM, JobSize::SMALL] {
        let (text, failed) = ask_for_job(&h, "core", size);
        assert!(failed && text.contains("no go"), "{text}");
    }

    // A change is asked for in the user's words, and a new plan is a new question.
    let deny = PermissionAnswer::Deny {
        message: Some("Shorter, please.".into()),
    };
    answer_plan(&mut h, deny);
    h.wait_for_note("Shorter, please.");
    assert!(ask_for_job(&h, "core", JobSize::MEDIUM).1);
    propose(&mut h, "core");
    h.wait_for("the new plan", |s| plan_question(s).is_some());

    // The question outlives a restart, and the user may make the work small.
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();
    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    prompt(&h, "hi");
    h.wait_for("the plan again", |s| plan_question(s).is_some());
    h.send(Command::Effort(EffortCommand::SetBuildSize {
        build: BUILD,
        size: JobSize::SMALL,
    }));
    h.wait_for("the size", |s| build(s).size == JobSize::SMALL);
    answer_plan(&mut h, PermissionAnswer::Allow);
    h.wait_for_note("the user gave the go");

    // The area it is planned for, once, and without a second approval.
    create(&h, "other", "");
    let (text, failed) = ask_for_job(&h, "other", JobSize::MEDIUM);
    assert!(failed && text.contains("core"), "{text}");
    let (text, failed) = ask_for_job(&h, "core", JobSize::MEDIUM);
    assert!(!failed && text.contains("started"), "{text}");
    h.wait_for("the job", |s| job(s, 1).is_some());
    let stages = job(&h.snap, 1).unwrap().stages.clone();
    assert_eq!(stages, [Stage::Build, Stage::Land]);
    assert!(ask_for_job(&h, "core", JobSize::SMALL).1);
    let (text, failed) = h.call(Tool::Area(AreaTool::Close(CloseArea {
        area: "core".into(),
        into: None,
    })));
    assert!(failed, "{text}");
}

#[test]
fn a_plan_that_did_not_fit_is_made_again_and_ends_with_its_task() {
    let (_dir, mut h) = start(open_sessions());
    create(&h, "core", "");
    h.send(Command::Agent(AgentCommand::SetPermissionMode {
        agent: AgentId("coordinator".into()),
        mode: PermissionMode::Manual,
    }));
    h.wait_for("the mode", |s| {
        let mut agents = s.agents.iter();
        agents.any(|a| a.id.0 == "coordinator" && a.permission_mode == PermissionMode::Manual)
    });
    // Small jobs were asked for before there was a plan: approved later, they do not start.
    for _ in 0..2 {
        let (text, failed) = ask_for_job(&h, "core", JobSize::SMALL);
        assert!(!failed && text.contains("pending"), "{text}");
    }
    propose(&mut h, "core");
    allow_job(&mut h);
    h.wait_for_note("it could not start: its plan has no go");
    assert!(job(&h.snap, 1).is_none());

    answer_plan(&mut h, PermissionAnswer::Allow);
    h.wait_for("the go", |s| at_stage(s, BuildStage::Build));
    allow_job(&mut h);
    h.wait_for_note("a plan with the user's go by now");
    assert!(job(&h.snap, 1).is_none());
    let (text, failed) = ask_for_job(&h, "core", JobSize::MEDIUM);
    assert!(!failed, "{text}");
    wait_building(&mut h, 2);
    let (text, failed) = propose(&mut h, "core");
    assert!(failed, "{text}");
    h.send(Command::Area(dovetail_api::area::AreaCommand::StopJob {
        job: JobId(1),
    }));
    end_latest(&h);
    h.wait_for("the job to go", |s| at(s, 1, JobState::Dropped, None));
    let (text, failed) = propose(&mut h, "core");
    assert!(!failed, "{text}");
    h.wait_for("the new plan", |s| plan_question(s).is_some());

    // The user did it themselves.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![TaskChange::Status(TaskStatus::Done)],
    }));
    h.wait_for("the end", |s| {
        at_stage(s, BuildStage::Done)
            && plan_question(s).is_none()
            && task_status(s, 1) == Some(TaskStatus::Done)
    });
}

#[test]
fn a_build_that_landed_is_tried_changed_and_found_good() {
    // Sessions that get as far as telling who they are: only those can be gone on with.
    let sessions = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![3],
        ..ReplayOptions::default()
    });
    let (_dir, mut h) = start(sessions);
    create(&h, "core", "");
    start_job(&mut h, "core", JobSize::MEDIUM);
    build_and_review(&mut h, 1, 2);
    land(&mut h, 1, 4);
    h.wait_for("the try", |s| at_stage(s, BuildStage::Try));
    assert_eq!(build(&h.snap).to_try, "Run greet and read what it says.");
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::Review));
    let core = area_id(&h, "core");
    h.wait_for("the area is off", |s| {
        s.agents.iter().any(|a| a.id == core && a.task.is_none())
    });

    // A change is one job with one review, in the chat of the build.
    h.send(Command::Effort(EffortCommand::ChangeBuild {
        build: BUILD,
        words: "Say it louder.".into(),
    }));
    h.wait_for_note("The user tried what was built and wants a change");
    assert!(at_stage(&h.snap, BuildStage::Build));
    wait_specs(&h.fake, 5);
    let resumed = |h: &Harness| h.fake.started_specs().pop().unwrap().resume;
    assert!(resumed(&h), "the change is in the chat of the build");
    build_and_review(&mut h, 2, 5);
    land(&mut h, 2, 7);
    h.wait_for("the second try", |s| at_stage(s, BuildStage::Try));

    h.send(Command::Effort(EffortCommand::Good { build: BUILD }));
    h.wait_for("the end", |s| {
        at_stage(s, BuildStage::Done)
            && task_status(s, 1) == Some(TaskStatus::Done)
            && effort_named(s, "greeting").unwrap().status == EffortStatus::Closed
    });
    assert!(job(&h.snap, 3).is_none());

    // The next work of the area starts a chat of its own.
    make_task_named(&mut h, "small");
    let (text, failed) = ask_for_job_on(&h, "core", 2, JobSize::SMALL);
    assert!(!failed, "{text}");
    wait_specs(&h.fake, 8);
    assert!(!resumed(&h));
}

#[test]
fn where_a_pull_request_comes_nothing_lands_before_the_good() {
    let dir = real_tempdir();
    let state = dir.path().join("pr");
    let gh = dir.path().join("gh");
    std::fs::write(&gh, format!("#!/bin/sh\ncat {}\n", state.display())).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pr = |state_word: &str| {
        let text = format!(r#"[{{"number":7,"state":"{state_word}","url":"https://x/7"}}]"#);
        std::fs::write(&state, text).unwrap();
    };
    pr("OPEN");
    GH.with(|g| *g.borrow_mut() = Some(gh));
    let (_dir, mut h) = start_landing(open_sessions(), "open-pull-request", "");
    create(&h, "core", "");
    start_job(&mut h, "core", JobSize::MEDIUM);
    build_and_review(&mut h, 1, 2);
    h.wait_for("the try", |s| at_stage(s, BuildStage::Try));
    // Reviewed, and nobody was told to land it.
    assert!(at(&h.snap, 1, JobState::Done, None));
    assert!(
        !sent_users(&h.fake)
            .iter()
            .any(|t| t.contains("stage: land"))
    );

    // A change goes on with the same branch.
    h.send(Command::Effort(EffortCommand::ChangeBuild {
        build: BUILD,
        words: "Say it louder.".into(),
    }));
    h.wait_for_note("Say it louder.");
    build_and_review(&mut h, 2, 4);
    h.wait_for("the second try", |s| at_stage(s, BuildStage::Try));
    assert!(branch_has(&h, "dovetail/core-1", "work1"));
    assert!(branch_has(&h, "dovetail/core-1", "work2"));

    // A change that is given up leaves nothing behind in the work, nor in what is said about it.
    h.send(Command::Effort(EffortCommand::ChangeBuild {
        build: BUILD,
        words: "Whisper it.".into(),
    }));
    h.wait_for_note("Whisper it.");
    h.wait_for("the build", |s| {
        at(s, 3, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, 6);
    commit(&copy_of(&h), "given-up");
    let core = area_id(&h, "core");
    let (text, failed) = finish_saying(&h, &core, StageResult::Pass, "Listen closely.");
    assert!(!failed, "{text}");
    end_latest(&h);
    wait_specs(&h.fake, 7);
    h.wait_for("a reviewer", |s| reviewer(s).is_some());
    h.send(Command::Area(dovetail_api::area::AreaCommand::StopJob {
        job: JobId(3),
    }));
    end_latest(&h);
    h.wait_for("the try again", |s| {
        at_stage(s, BuildStage::Try) && reviewer(s).is_none()
    });
    assert_eq!(build(&h.snap).to_try, "Run greet and read what it says.");
    let built = build(&h.snap).built.clone().unwrap();
    assert_eq!(built.branch.as_deref(), Some("dovetail/core-1"));

    // It is not lost by closing its effort, or by finishing or moving its task.
    let effort = effort_named(&h.snap, "greeting").unwrap().id;
    h.send(Command::Effort(EffortCommand::Update {
        id: effort,
        patch: vec![EffortChange::Status(EffortStatus::Closed)],
    }));
    refused(&mut h, "not finished");
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![TaskChange::Status(TaskStatus::Done)],
    }));
    refused(&mut h, "say \"Good\"");
    h.send(Command::Task(TaskCommand::Move {
        id: TaskId(1),
        effort: UNSORTED_EFFORT,
        criterion: None,
    }));
    refused(&mut h, "stays there");
    assert!(at_stage(&h.snap, BuildStage::Try));

    // A landing that is given up brings it back to the user.
    h.send(Command::Effort(EffortCommand::Good { build: BUILD }));
    h.wait_for_note("The user tried this work and it is good");
    h.send(Command::Area(dovetail_api::area::AreaCommand::StopJob {
        job: JobId(4),
    }));
    h.wait_for("the try again", |s| at_stage(s, BuildStage::Try));
    end_latest(&h);

    h.send(Command::Effort(EffortCommand::Good { build: BUILD }));
    h.wait_for_note("An earlier landing of this work was stopped");
    land(&mut h, 5, 9);
    h.wait_for("the landing", |s| {
        at(s, 5, JobState::Done, None) && at_stage(s, BuildStage::Land)
    });
    // Only what was tried is on the branch that lands; the rest is kept elsewhere.
    let lands = "dovetail/core-1-2";
    h.wait_for("the branch that lands", |s| {
        build(s).built.as_ref().unwrap().branch.as_deref() == Some(lands)
    });
    assert!(branch_has(&h, "dovetail/core-1", "given-up"));
    assert!(branch_has(&h, lands, "work2"));
    assert!(!branch_has(&h, lands, "given-up"));
    h.drain(Duration::from_millis(200));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::Review));

    // Closed without a merge, it is the user's again, and another "good" lands it again.
    pr("CLOSED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("the try after the closing", |s| {
        at_stage(s, BuildStage::Try)
    });
    pr("OPEN");
    h.send(Command::Effort(EffortCommand::Good { build: BUILD }));
    land(&mut h, 6, 10);
    h.wait_for("the second landing", |s| {
        at(s, 6, JobState::Done, None) && at_stage(s, BuildStage::Land)
    });

    // It is finished once somebody merged it, also when Dovetail was closed meanwhile.
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();
    pr("MERGED");
    GH.with(|g| *g.borrow_mut() = Some(dir.path().join("gh")));
    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    h.wait_for("the merge", |s| {
        at_stage(s, BuildStage::Done) && task_status(s, 1) == Some(TaskStatus::Done)
    });
}

#[test]
fn trying_borrows_the_code_copy_and_gives_it_back() {
    let recipe = "try = \"cp work1 shown; echo $WHERE; sleep $(cat {worktree}/wait)\"\n\
                  [env]\nWHERE = \"{worktree}\"\n";
    let (_dir, mut h) = start_landing(open_sessions(), "open-pull-request", recipe);
    // The files the commands use are not work.
    std::fs::write(
        h.repo.join(".git/info/exclude"),
        "shown\nwait\n.worktrees/\n",
    )
    .unwrap();
    create(&h, "core", "");
    create(&h, "other", "");
    start_job(&mut h, "core", JobSize::MEDIUM);
    build_and_review(&mut h, 1, 2);
    h.wait_for("the try", |s| at_stage(s, BuildStage::Try));
    assert!(h.snap.can_try);
    // The recipe is looked at while work waits.
    let file = h.paths.recipe("p");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "").unwrap();
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("no way to try it", |s| !s.can_try);
    std::fs::write(&file, text).unwrap();
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("a way to try it", |s| s.can_try);
    let copy = copy_of(&h);
    let go = Command::Effort(EffortCommand::TryBuild { build: BUILD });

    // It ends with an error, and says what it printed.
    std::fs::write(copy.join("wait"), "nonsense").unwrap();
    h.send(go.clone());
    h.wait_for("the failure", |s| {
        matches!(try_state(s), Some(TryState::Failed { output })
            if output.contains(copy.to_str().unwrap()))
    });

    // While it runs, a job waits for the copy.
    std::fs::remove_file(copy.join("shown")).unwrap();
    std::fs::write(copy.join("wait"), "60").unwrap();
    h.send(go.clone());
    poll_until("the command", Duration::from_secs(5), || {
        copy.join("shown").exists()
    });
    h.wait_for("the running state", |s| {
        try_state(s) == Some(TryState::Running)
    });
    make_task_named(&mut h, "small");
    let (text, failed) = ask_for_job_on(&h, "other", 2, JobSize::SMALL);
    assert!(!failed && text.contains("finished trying"), "{text}");
    h.drain(Duration::from_millis(200));
    assert!(at(&h.snap, 2, JobState::Queued, None));

    // Stopped, the copy is the job's; and trying now waits for it.
    h.send(Command::Effort(EffortCommand::StopTrying));
    h.wait_for("the job", |s| {
        at(s, 2, JobState::Running, Some(Stage::Build)) && s.trying.is_none()
    });
    h.wait_for_note("on branch `dovetail/other-2`");
    h.send(go);
    h.wait_for(
        "the wait",
        |s| matches!(try_state(s), Some(TryState::Waiting { on }) if on.contains("other")),
    );
    std::fs::write(copy.join("wait"), "0").unwrap();
    h.send(Command::Area(dovetail_api::area::AreaCommand::StopJob {
        job: JobId(2),
    }));
    end_latest(&h);
    // It ends by itself, and nothing is being tried any more.
    h.wait_for("the end", |s| s.trying.is_none());
    assert!(copy.join("work1").exists(), "the build was shown");
}
