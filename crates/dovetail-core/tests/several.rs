//! Several jobs at once (ADR 0038 point 7, ADR 0040): who gets which code copy, large builds, and
//! the queue.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::areas::*;
use common::*;
use dovetail_api::agent::{AgentId, AgentKind};
use dovetail_api::area::{AreaCommand, JobId, JobSize, JobState, Stage, StageResult};
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::effort::{Build, BuildStage, EffortCommand};
use dovetail_api::inbox::PermissionAnswer;
use dovetail_api::task::{TaskChange, TaskCommand, TaskId, TaskStatus};
use dovetail_api::{Command, Snapshot};
use dovetail_core::config::Config;
use dovetail_driver::{DriverEvent, FakeDriver, ReplayOptions, TurnResult};
use dovetail_tools::Tool;
use dovetail_tools::area::{AreaTool, DecideJob, JobDecision};
use dovetail_tools::effort::{EffortTool, PlanJob, ProposePlan};

const SHORT: Duration = Duration::from_millis(300);

fn limits(builds: u32, areas_on: u32, copies: u32) -> Config {
    Config {
        max_builds: Some(builds),
        max_areas_on: Some(areas_on),
        code_copies: Some(copies),
        ..Config::default()
    }
}

/// A project on a real repo with areas `core`, `screens` and `docs`, and tasks #1 to #3.
fn world(driver: FakeDriver, skill: &str, config: Config) -> (tempfile::TempDir, Harness) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    install_skill(&paths, skill);
    write_recipe(&paths, &format!("skills = [\"{skill}\"]\n"));
    let mut h = Harness::start_with(driver, paths, Some(repo), config);
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);
    for title in ["one", "two", "three"] {
        make_task_named(&mut h, title);
    }
    for area in ["core", "screens", "docs"] {
        let (text, failed) = create(&h, area, "");
        assert!(!failed, "{text}");
    }
    h.wait_for("the areas", |s| s.areas.len() == 3);
    (dir, h)
}

/// The code copy `area` has.
fn has_copy(s: &Snapshot, area: &str) -> Option<PathBuf> {
    let id = s.areas.iter().find(|a| a.name == area)?.id;
    let id = dovetail_api::area::area_agent(id);
    let agent = s.agents.iter().find(|a| a.id == id)?;
    agent.worktree.as_ref().map(|w| w.path.clone())
}

/// The number, from 1, of the latest session whose name ends with `name`.
fn session_named(h: &Harness, name: &str) -> usize {
    let specs = h.fake.started_specs();
    let ends = |n: &Option<String>| n.as_deref().is_some_and(|n| n.ends_with(name));
    1 + specs
        .iter()
        .rposition(|s| ends(&s.name))
        .unwrap_or_else(|| {
            let names: Vec<_> = specs.iter().map(|s| s.name.clone()).collect();
            panic!("no session {name}: {names:?}")
        })
}

fn sessions(h: &Harness, name: &str) -> usize {
    let specs = h.fake.started_specs();
    let ends = |n: &Option<String>| n.as_deref().is_some_and(|n| n.ends_with(name));
    specs.iter().filter(|s| ends(&s.name)).count()
}

/// Ends the turn of the latest session of `name`.
fn end_turn(h: &Harness, name: &str) {
    let turn = DriverEvent::TurnResult(TurnResult {
        subtype: "success".into(),
        is_error: false,
        result: Some("done".into()),
        result_index: Some(1),
        terminal_reason: None,
        stop_reason: Some("end_turn".into()),
        num_turns: None,
        duration_ms: None,
        total_cost_usd: None,
        model_usage: vec![],
        turn_usage: Some(vec![]),
        permission_denials: vec![],
        queued_turn_count: None,
        raw: serde_json::Value::Null,
    });
    h.fake.send_event_to(session_named(h, name) - 1, turn);
}

fn end_of(h: &Harness, name: &str) {
    end_session(h, session_named(h, name));
}

fn small(h: &Harness, area: &str, task: i64) -> String {
    let (text, failed) = ask_for_job_on(h, area, task, JobSize::SMALL);
    assert!(!failed, "{text}");
    text
}

/// Job `id` is at `stage`, and what it was told has been sent.
fn wait_at(h: &mut Harness, id: i64, stage: Stage) {
    h.wait_for(&format!("job {id} at {stage:?}"), |s| {
        at(s, id, JobState::Running, Some(stage.clone()))
    });
}

fn wait_sessions(h: &Harness, name: &str, n: usize) {
    poll_until(
        &format!("session {n} of {name}"),
        Duration::from_secs(10),
        || sessions(h, name) >= n,
    );
}

fn pass(h: &Harness, agent: &AgentId, notes: &str) {
    let (text, failed) = finish(h, agent, StageResult::Pass, "", notes);
    assert!(!failed, "{text}");
}

/// The reviewer of job `id`.
fn reviewer_of(h: &mut Harness, id: i64) -> AgentId {
    let of = |s: &Snapshot| {
        let mut agents = s.agents.iter().filter(|a| a.kind == AgentKind::Reviewer);
        agents
            .find(|a| dovetail_api::area::reviewed_job(&a.id) == Some(JobId(id)))
            .map(|a| a.id.clone())
    };
    h.wait_for("the reviewer", |s| of(s).is_some());
    of(&h.snap).unwrap()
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

#[test]
fn two_areas_never_hold_the_same_copy_also_after_a_crash() {
    let (_dir, mut h) = world(open_sessions(), "land-on-main", limits(2, 3, 2));
    small(&h, "core", 1);
    small(&h, "screens", 2);
    let text = small(&h, "docs", 3);
    assert!(text.contains("a code copy is free"), "{text}");
    wait_at(&mut h, 1, Stage::Build);
    wait_at(&mut h, 2, Stage::Build);
    wait_sessions(&h, "core", 1);
    wait_sessions(&h, "screens", 1);
    let (one, two) = (has_copy(&h.snap, "core"), has_copy(&h.snap, "screens"));
    assert!(
        one.is_some() && two.is_some() && one != two,
        "{one:?} {two:?}"
    );
    h.wait_for("the queue", |s| at(s, 3, JobState::Queued, None));
    std::fs::write(one.clone().unwrap().join("half"), "work").unwrap();

    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();
    let mut h = Harness::start_with(open_sessions(), paths, Some(repo), limits(2, 3, 2));
    h.wait_for("the stopped jobs", |s| {
        [1, 2]
            .iter()
            .all(|id| at(s, *id, JobState::Waiting, Some(Stage::Build)))
    });
    assert_eq!(has_copy(&h.snap, "core"), one);
    // The third job needs a copy: only the one without unsaved work is given away.
    h.wait_for_note("another job needs your code copy");
    end_turn(&h, "core");
    h.wait_for("the third job", |s| {
        at(s, 3, JobState::Running, Some(Stage::Build))
    });
    assert_eq!(has_copy(&h.snap, "docs"), two);
    assert_eq!(has_copy(&h.snap, "screens"), None);
    assert!(one.unwrap().join("half").exists());
}

#[test]
fn a_waiting_area_gives_its_copy_and_goes_on_later_with_its_branch_and_chat() {
    // Sessions that say who they are: only those can be gone on with.
    let sessions_ = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![3],
        ..ReplayOptions::default()
    });
    let (_dir, mut h) = world(sessions_, "land-on-main", limits(2, 3, 1));
    small(&h, "core", 1);
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    let core = area_id(&h, "core");
    std::fs::write(copy.join("half"), "work").unwrap();
    let (text, failed) = finish(&h, &core, StageResult::Blocked, "", "");
    assert!(!failed, "{text}");
    end_turn(&h, "core");
    h.wait_for("the wait", |s| {
        at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    // Nobody needs the copy: it keeps it.
    h.drain(SHORT);
    assert!(has_copy(&h.snap, "core").is_some());

    small(&h, "screens", 2);
    h.wait_for_note("another job needs your code copy");
    assert!(at(&h.snap, 1, JobState::Waiting, Some(Stage::Build)));
    assert!(at(&h.snap, 2, JobState::Queued, None));
    commit(&copy, "more");
    end_turn(&h, "core");
    poll_until("the end", Duration::from_secs(5), || shutdowns(&h) == 1);
    h.drain(SHORT);
    assert!(
        at(&h.snap, 2, JobState::Queued, None),
        "its session still runs"
    );
    end_of(&h, "core");
    wait_at(&mut h, 2, Stage::Build);
    wait_sessions(&h, "screens", 1);
    assert_eq!(has_copy(&h.snap, "screens"), Some(copy.clone()));
    assert!(!copy.join("half").exists());

    // The answer comes while the copy is in use: it is kept.
    let (text, failed) = h.call(Tool::Area(AreaTool::DecideJob(DecideJob {
        job: JobId(1),
        decision: JobDecision::Continue,
        message: "Make it blue.".into(),
    })));
    assert!(!failed, "{text}");
    h.wait_for("the wait for a copy", |s| {
        job(s, 1).is_some_and(|j| j.summary.contains("free code copy"))
    });
    h.drain(SHORT);
    assert_eq!(sessions(&h, "core"), 1);

    let screens = area_id(&h, "screens");
    commit(&copy, "screens");
    pass(&h, &screens, "");
    wait_at(&mut h, 2, Stage::Land);
    pass(&h, &screens, "Notes.");
    end_of(&h, "screens");
    let told = h.wait_for_note("Make it blue.");
    assert!(told.contains("Another job got your code copy"), "{told}");
    wait_sessions(&h, "core", 2);
    let spec = h.fake.started_specs().pop().unwrap();
    assert!(spec.resume, "it goes on in its chat");
    assert_eq!(spec.cwd, copy);
    assert!(copy.join("half").exists() && !copy.join("screens").exists());
    let branch = job(&h.snap, 1).unwrap().branch.clone();
    assert_eq!(branch.as_deref(), Some("dovetail/core-1"));
}

#[test]
fn a_copy_with_unsaved_work_is_never_handed_on() {
    let (_dir, mut h) = world(open_sessions(), "land-on-main", limits(2, 3, 1));
    small(&h, "core", 1);
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    std::fs::write(copy.join("half"), "work").unwrap();
    finish(&h, &area_id(&h, "core"), StageResult::Blocked, "", "");
    end_turn(&h, "core");
    small(&h, "screens", 2);
    h.wait_for_note("another job needs your code copy");
    end_turn(&h, "core");
    h.wait_for_note("keeps its code copy");
    h.drain(SHORT);
    assert!(at(&h.snap, 2, JobState::Queued, None));
    assert!(copy.join("half").exists());
    let asked = |h: &Harness| {
        let sent = sent_users(&h.fake);
        sent.iter()
            .filter(|t| t.contains("needs your code copy"))
            .count()
    };
    assert_eq!(asked(&h), 1, "it is not told again and again");

    // The user's words go to it as ever.
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: area_id(&h, "core"),
        text: "Blue it is.".into(),
        attachments: Vec::new(),
        effort: None,
    }));
    h.wait_for_note("Blue it is.");
    wait_at(&mut h, 1, Stage::Build);
}

/// A build of the effort `name` on `jobs`, with the user's go. The third of each job: the tasks it
/// comes after.
fn planned(h: &mut Harness, name: &str, jobs: &[(i64, &str, &[i64])]) {
    let effort = create_effort(h, name, name);
    for (task, _, _) in jobs {
        h.send(Command::Task(TaskCommand::Move {
            id: TaskId(*task),
            effort,
            criterion: None,
        }));
    }
    let moved = |s: &Snapshot| s.tasks.iter().filter(|t| t.effort == effort).count();
    h.wait_for("the moves", |s| moved(s) == jobs.len());
    let plan = |after: &dyn Fn(&[i64]) -> Vec<TaskId>| {
        Tool::Effort(EffortTool::ProposePlan(ProposePlan {
            effort,
            jobs: jobs
                .iter()
                .map(|(task, area, needs)| PlanJob {
                    task: TaskId(*task),
                    area: (*area).into(),
                    after: after(needs),
                })
                .collect(),
            repo: None,
            size: None,
            plan: "Everything together.".into(),
        }))
    };
    let (text, failed) = h.call(plan(&|_| vec![TaskId(jobs[0].0)]));
    assert!(failed && text.contains("circle"), "{text}");
    let (text, failed) = h.call(plan(&|_| vec![TaskId(99)]));
    assert!(failed && text.contains("#99"), "{text}");
    let (text, failed) = h.call(plan(&|needs| needs.iter().map(|t| TaskId(*t)).collect()));
    assert!(!failed, "{text}");
    for (task, area, _) in jobs {
        let (text, failed) = ask_for_job_on(h, area, *task, JobSize::MEDIUM);
        assert!(failed && text.contains("no go"), "{text}");
    }
    answer_plan(h, PermissionAnswer::Allow);
    h.wait_for("the go", |s| of(s, name).stage == BuildStage::Build);
}

fn of<'a>(s: &'a Snapshot, name: &str) -> &'a Build {
    let effort = effort_named(s, name).expect("the effort");
    effort.build.as_ref().expect("its build")
}

/// Job `id` of `area` is built, and passed by its reviewer.
fn build_and_review(h: &mut Harness, id: i64, area: &str, session: usize) {
    wait_at(h, id, Stage::Build);
    wait_sessions(h, area, session);
    let copy = has_copy(&h.snap, area).unwrap();
    commit(&copy, &format!("work{id}"));
    pass(h, &area_id(h, area), "");
    end_of(h, area);
    let reviewer = reviewer_of(h, id);
    let review = format!("{area} review");
    pass(h, &reviewer, "");
    end_of(h, &review);
    wait_at(h, id, Stage::Land);
    wait_sessions(h, area, session + 1);
}

/// Job `id` of `area` lands on the build's branch `onto`.
fn land_on(h: &mut Harness, area: &str, onto: &str) {
    let copy = has_copy(&h.snap, area).unwrap();
    git(&copy, &["rebase", "-q", onto]);
    git(&copy, &["push", "-q", ".", &format!("HEAD:{onto}")]);
    pass(h, &area_id(h, area), "Notes.");
    end_of(h, area);
}

#[test]
fn a_large_build_is_reviewed_whole_tried_and_lands_as_one() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 3, 2));
    planned(
        &mut h,
        "big",
        &[(1, "core", &[]), (2, "screens", &[]), (3, "docs", &[1])],
    );
    let onto = of(&h.snap, "big").branch.clone().unwrap();
    assert_eq!(onto, "dovetail/build-1-big");
    let started = |h: &Harness, area: &str, task| {
        let (text, failed) = ask_for_job_on(h, area, task, JobSize::MEDIUM);
        assert!(!failed, "{text}");
        text
    };
    // Out of order: the one that depends on another waits for it.
    let text = started(&h, "docs", 3);
    assert!(text.contains("task #1"), "{text}");
    started(&h, "core", 1);
    started(&h, "screens", 2);
    wait_at(&mut h, 2, Stage::Build);
    wait_at(&mut h, 3, Stage::Build);
    assert!(at(&h.snap, 1, JobState::Queued, None));

    // Both land on the build's branch; the one that is late has to rebase.
    build_and_review(&mut h, 3, "screens", 1);
    build_and_review(&mut h, 2, "core", 1);
    let (text, failed) = finish(&h, &area_id(&h, "core"), StageResult::Pass, "", "Notes.");
    assert!(failed && text.contains(&onto), "{text}");
    land_on(&mut h, "screens", &onto);
    h.drain(SHORT);
    assert!(
        at(&h.snap, 1, JobState::Queued, None),
        "its task waits for task #1"
    );
    land_on(&mut h, "core", &onto);
    // It starts from what the others did.
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "docs", 1);
    let copy = has_copy(&h.snap, "docs").unwrap();
    assert!(copy.join("work2").exists() && copy.join("work3").exists());
    build_and_review(&mut h, 1, "docs", 1);
    land_on(&mut h, "docs", &onto);

    // A fresh reviewer gets the plan and everything; what it finds is one more job.
    let whole = reviewer_of(&mut h, 4);
    let told = h.wait_for_note("Review job 4: a whole build");
    assert!(told.contains("Everything together."), "{told}");
    for task in ["Task #1: one", "Task #2: two", "Task #3: three"] {
        assert!(told.contains(task), "{told}");
    }
    let main = git_out(&h, &["rev-parse", "main"]);
    assert!(told.contains(&format!("git log {main}..HEAD")), "{told}");
    // It cannot be left out.
    h.send(Command::Area(AreaCommand::StopJob { job: JobId(4) }));
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|f| f.contains("never left out"))
    });
    let (text, failed) = finish(&h, &whole, StageResult::Back, "They do not fit.", "");
    assert!(!failed, "{text}");
    end_of(&h, "docs review");
    h.wait_for_note("Fix what holds up");
    build_and_review(&mut h, 5, "docs", 3);
    land_on(&mut h, "docs", &onto);
    h.wait_for("the try", |s| of(s, "big").stage == BuildStage::Try);
    assert!(job(&h.snap, 6).is_none(), "the whole is reviewed once");
    let tip = git_out(&h, &["rev-parse", &onto]);
    let built = of(&h.snap, "big").built.clone().unwrap();
    assert_eq!(
        (built.branch, built.commit),
        (Some(onto.clone()), Some(tip))
    );
    for n in [1, 2, 3, 5] {
        assert!(branch_has(&h, &onto, &format!("work{n}")));
        assert!(
            !branch_has(&h, "main", &format!("work{n}")),
            "before the good"
        );
    }

    // A change is one job and one review.
    let build = of(&h.snap, "big").id;
    h.send(Command::Effort(EffortCommand::ChangeBuild {
        build,
        words: "Louder.".into(),
    }));
    build_and_review(&mut h, 6, "docs", 5);
    land_on(&mut h, "docs", &onto);
    h.wait_for("the second try", |s| of(s, "big").stage == BuildStage::Try);
    assert!(job(&h.snap, 7).is_none());

    // The good lands all of it from the build's branch.
    h.send(Command::Effort(EffortCommand::Good { build }));
    wait_at(&mut h, 7, Stage::Land);
    let last = job(&h.snap, 7).unwrap();
    assert_eq!(last.stages, [Stage::Land]);
    h.wait_for("the build's branch", |s| {
        job(s, 7).is_some_and(|j| j.branch.as_deref() == Some("dovetail/build-1-big"))
    });
    let told = h.wait_for_note("The user tried this work and it is good");
    assert!(told.contains("Everything together."), "{told}");
    wait_sessions(&h, "docs", 7);
    pass(&h, &area_id(&h, "docs"), "Notes.");
    end_of(&h, "docs");
    h.wait_for("the pull request", |s| {
        of(s, "big").stage == BuildStage::Land
    });
    // The user says it is merged.
    h.send(Command::Effort(EffortCommand::Good { build }));
    h.wait_for("the end", |s| {
        let done = |t| task_status(s, t) == Some(TaskStatus::Done);
        of(s, "big").stage == BuildStage::Done && done(1) && done(2) && done(3)
    });
}

fn git_out(h: &Harness, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&h.repo)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn builds_go_in_the_users_order_and_small_work_goes_next() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 1, 1));
    for (name, task, area) in [
        ("first", 1, "core"),
        ("second", 2, "screens"),
        ("third", 3, "docs"),
    ] {
        planned(&mut h, name, &[(task, area, &[])]);
        let (text, failed) = ask_for_job_on(&h, area, task, JobSize::MEDIUM);
        assert!(!failed, "{text}");
    }
    let queue = |s: &Snapshot| -> Vec<i64> { s.build_queue().iter().map(|b| b.id.0).collect() };
    h.wait_for("the queue", |s| queue(s) == [2, 3]);
    let third = of(&h.snap, "third").id;
    h.send(Command::Effort(EffortCommand::MoveBuild {
        build: third,
        up: true,
    }));
    h.wait_for("the new order", |s| queue(s) == [3, 2]);
    let first = of(&h.snap, "first").id;
    h.send(Command::Effort(EffortCommand::MoveBuild {
        build: first,
        up: false,
    }));
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|f| f.contains("not in the queue"))
    });

    // An urgent fix goes next, and does not cut into the job that runs.
    make_task_named(&mut h, "urgent");
    small(&h, "screens", 4);
    h.drain(SHORT);
    assert!(at(&h.snap, 4, JobState::Queued, None));
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    commit(&copy, "work");
    pass(&h, &area_id(&h, "core"), "");
    end_of(&h, "core");
    let reviewer = reviewer_of(&mut h, 1);
    pass(&h, &reviewer, "");
    end_of(&h, "core review");
    // The build waits for the user, and holds nothing.
    h.wait_for("the try", |s| of(s, "first").stage == BuildStage::Try);
    h.wait_for_note("Next in the queue is effort third; it starts by itself.");
    wait_at(&mut h, 4, Stage::Build);
    wait_sessions(&h, "screens", 1);
    h.send(Command::Area(AreaCommand::StopJob { job: JobId(4) }));
    h.wait_for("the drop", |s| at(s, 4, JobState::Dropped, None));
    end_of(&h, "screens");
    wait_at(&mut h, 3, Stage::Build);
    assert_eq!(queue(&h.snap), [2]);
    assert!(at(&h.snap, 2, JobState::Queued, None));
}

#[test]
fn archiving_a_task_takes_its_job_out_of_the_build() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 3, 2));
    planned(&mut h, "big", &[(1, "core", &[]), (2, "screens", &[])]);
    let onto = of(&h.snap, "big").branch.clone().unwrap();
    for (task, area) in [(1, "core"), (2, "screens")] {
        let (text, failed) = ask_for_job_on(&h, area, task, JobSize::MEDIUM);
        assert!(!failed, "{text}");
    }
    build_and_review(&mut h, 1, "core", 1);
    land_on(&mut h, "core", &onto);
    h.wait_for("the first part", |s| at(s, 1, JobState::Done, None));
    wait_sessions(&h, "screens", 1);
    h.send(Command::Task(TaskCommand::Archive { id: TaskId(2) }));
    h.wait_for("the try", |s| {
        let build = of(s, "big");
        build.stage == BuildStage::Try && build.jobs.len() == 1
    });
    assert!(at(&h.snap, 2, JobState::Dropped, None));
    end_of(&h, "screens");
    h.send(Command::Effort(EffortCommand::Good {
        build: of(&h.snap, "big").id,
    }));
    wait_at(&mut h, 3, Stage::Land);
    h.wait_for("what lands", |s| {
        job(s, 3).is_some_and(|j| j.branch.as_deref() == Some(onto.as_str()))
    });
}

/// A task can wait for a review of other work; that says nothing about the build's part of it.
#[test]
fn a_part_is_done_by_the_builds_own_job_and_nothing_else() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 3, 2));
    planned(&mut h, "big", &[(1, "core", &[]), (2, "screens", &[1])]);
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![TaskChange::Status(TaskStatus::Review)],
    }));
    h.wait_for("the status", |s| {
        task_status(s, 1) == Some(TaskStatus::Review)
    });
    for (task, area) in [(2, "screens"), (1, "core")] {
        let (text, failed) = ask_for_job_on(&h, area, task, JobSize::MEDIUM);
        assert!(!failed, "{text}");
    }
    wait_at(&mut h, 2, Stage::Build);
    h.drain(SHORT);
    assert!(at(&h.snap, 1, JobState::Queued, None));
}

fn stop(h: &Harness, job: i64) {
    h.send(Command::Area(AreaCommand::StopJob { job: JobId(job) }));
}

#[test]
fn a_job_given_up_while_it_hands_its_copy_over_frees_it() {
    let (_dir, mut h) = world(open_sessions(), "land-on-main", limits(2, 3, 1));
    small(&h, "core", 1);
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    std::fs::write(copy.join("half"), "work").unwrap();
    finish(&h, &area_id(&h, "core"), StageResult::Blocked, "", "");
    end_turn(&h, "core");
    small(&h, "screens", 2);
    h.wait_for_note("another job needs your code copy");
    commit(&copy, "more");
    stop(&h, 1);
    h.wait_for("the drop", |s| at(s, 1, JobState::Dropped, None));
    end_of(&h, "core");
    wait_at(&mut h, 2, Stage::Build);
    assert_eq!(has_copy(&h.snap, "core"), None);
}

#[test]
fn a_copy_with_left_over_work_is_passed_by_when_there_is_another() {
    let (_dir, mut h) = world(open_sessions(), "land-on-main", limits(2, 3, 2));
    small(&h, "core", 1);
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    std::fs::write(copy.join("half"), "work").unwrap();
    stop(&h, 1);
    h.wait_for("the drop", |s| at(s, 1, JobState::Dropped, None));
    end_of(&h, "core");
    h.wait_for("the area off", |s| has_copy(s, "core").is_none());
    small(&h, "screens", 2);
    wait_at(&mut h, 2, Stage::Build);
    wait_sessions(&h, "screens", 1);
    h.wait_for("the other copy", |s| {
        has_copy(s, "screens").is_some_and(|c| c != copy)
    });
    let other = has_copy(&h.snap, "screens").unwrap();
    let told = h.wait_for_note("Job 2 for you");
    assert!(told.contains(&other.display().to_string()), "{told}");
    assert!(copy.join("half").exists());
}

/// A review goes on in whatever copy the job gets, and its reviewer is told that one.
#[test]
fn a_new_reviewer_is_told_the_copy_the_work_is_in_now() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(2, 3, 1));
    planned(&mut h, "one", &[(1, "core", &[])]);
    let (text, failed) = ask_for_job_on(&h, "core", 1, JobSize::MEDIUM);
    assert!(!failed, "{text}");
    wait_at(&mut h, 1, Stage::Build);
    wait_sessions(&h, "core", 1);
    let copy = has_copy(&h.snap, "core").unwrap();
    commit(&copy, "work");
    pass(&h, &area_id(&h, "core"), "");
    end_of(&h, "core");
    let reviewer = reviewer_of(&mut h, 1);
    wait_sessions(&h, "core review", 1);
    finish(&h, &reviewer, StageResult::Blocked, "Which way?", "");
    end_of(&h, "core review");
    small(&h, "screens", 2);
    wait_at(&mut h, 2, Stage::Build);
    wait_sessions(&h, "screens", 1);
    assert_eq!(has_copy(&h.snap, "core"), None);
    let (text, failed) = h.call(Tool::Area(AreaTool::DecideJob(DecideJob {
        job: JobId(1),
        decision: JobDecision::Continue,
        message: "The left one.".into(),
    })));
    assert!(!failed, "{text}");
    stop(&h, 2);
    end_of(&h, "screens");
    let told = h.wait_for_note("The left one.");
    assert!(told.starts_with("Review job 1."), "{told}");
    let place = format!("The code is in `{}`", copy.display());
    assert!(told.contains(&place), "{told}");
}

/// A build with two finished parts on the way to its review as a whole, job 3.
fn reviewed_whole(h: &mut Harness) {
    planned(h, "big", &[(1, "core", &[]), (2, "screens", &[1])]);
    let onto = of(&h.snap, "big").branch.clone().unwrap();
    for (job, area) in [(1, "core"), (2, "screens")] {
        let (text, failed) = ask_for_job_on(h, area, job, JobSize::MEDIUM);
        assert!(!failed, "{text}");
        build_and_review(h, job, area, 1);
        land_on(h, area, &onto);
    }
    wait_at(h, 3, Stage::Review);
    wait_sessions(h, "screens review", 2);
}

#[test]
fn what_the_review_of_the_whole_found_is_said_when_nobody_fixes_it() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 3, 2));
    reviewed_whole(&mut h);
    let whole = reviewer_of(&mut h, 3);
    finish(&h, &whole, StageResult::Back, "It loses data.", "");
    end_of(&h, "screens review");
    wait_at(&mut h, 4, Stage::Build);
    wait_sessions(&h, "screens", 3);
    stop(&h, 4);
    h.wait_for("the try", |s| of(s, "big").stage == BuildStage::Try);
    let build = of(&h.snap, "big");
    assert!(build.to_try.starts_with("Not fixed"), "{}", build.to_try);
}

#[test]
fn a_build_whose_tasks_are_all_archived_leaves_nothing_running() {
    let (_dir, mut h) = world(open_sessions(), "open-pull-request", limits(1, 3, 2));
    reviewed_whole(&mut h);
    // The review is on task #2; without that it is given again, on what is left.
    h.send(Command::Task(TaskCommand::Archive { id: TaskId(2) }));
    h.wait_for("the drop", |s| at(s, 3, JobState::Dropped, None));
    h.send(Command::Task(TaskCommand::Archive { id: TaskId(1) }));
    h.wait_for("the end", |s| of(s, "big").stage == BuildStage::Done);
    end_of(&h, "screens review");
    h.wait_for("everything off", |s| {
        let open = |a: &dovetail_api::area::Area| a.jobs.iter().any(|j| j.state.is_open());
        !s.areas.iter().any(open) && has_copy(s, "screens").is_none()
    });
}
