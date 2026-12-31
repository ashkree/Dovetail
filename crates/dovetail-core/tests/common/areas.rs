//! Areas, their jobs and builds, driven through a core on fake sessions and a real repo.

use std::path::{Path, PathBuf};

use super::*;
use dovetail_api::agents::area::{
    AreaPath, Job, JobId, JobSize, JobState, Stage, StageResult, area_agent,
};
use dovetail_api::effort::{Build, BuildStage};
use dovetail_api::inbox::{InboxCommand, PLAN_PERMISSION, PermissionAnswer};
use dovetail_driver::{DriverEvent, ExitInfo, ReplayOptions};
use dovetail_tools::area::{AreaTool, CreateArea, StartJob};
use dovetail_tools::coordination::FinishStage;
use dovetail_tools::effort::{EffortTool, PlanJob, ProposePlan};

/// Sessions that stay open until the test ends them.
pub fn open_sessions() -> FakeDriver {
    fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![0],
        ..ReplayOptions::default()
    })
}

/// A project on a real repo that lands on its default branch, its coordinator running, with
/// task #1.
pub fn start(driver: FakeDriver) -> (tempfile::TempDir, Harness) {
    start_landing(driver, "land-on-main", "")
}

/// [`start`] with another landing skill and more lines of recipe.
pub fn start_landing(
    driver: FakeDriver,
    skill: &str,
    recipe: &str,
) -> (tempfile::TempDir, Harness) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    install_skill(&paths, skill);
    write_recipe(&paths, &format!("skills = [\"{skill}\"]\n{recipe}"));
    let mut h = Harness::start_in(driver, paths, Some(repo));
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);
    make_task(&mut h);
    (dir, h)
}

pub fn create(h: &Harness, name: &str, notes: &str) -> (String, bool) {
    h.call(Tool::Area(AreaTool::Create(CreateArea {
        name: name.into(),
        paths: vec![AreaPath {
            repo: None,
            path: format!("crates/{name}"),
        }],
        notes: notes.into(),
    })))
}

/// Starts job 1 on task #1; planned work gets its effort, plan and go first.
pub fn start_job(h: &mut Harness, area: &str, size: JobSize) {
    if size == JobSize::MEDIUM {
        let (text, failed) = propose(h, area);
        assert!(!failed, "{text}");
        answer_plan(h, PermissionAnswer::Allow);
        h.wait_for("the go", |s| build(s).stage == BuildStage::Build);
    }
    let (text, failed) = ask_for_job(h, area, size);
    assert!(!failed, "{text}");
}

/// Shows a plan for task #1, in the effort `greeting`.
pub fn propose(h: &mut Harness, area: &str) -> (String, bool) {
    propose_sized(h, area, None)
}

/// [`propose`], for work of `size`.
pub fn propose_sized(h: &mut Harness, area: &str, size: Option<JobSize>) -> (String, bool) {
    if effort_named(&h.snap, "greeting").is_none() {
        let effort = create_effort(h, "greeting", "greeting");
        h.send(Command::Task(TaskCommand::Move {
            id: TaskId(1),
            effort,
            criterion: None,
        }));
        h.wait_for("the move", |s| s.tasks[0].effort == effort);
    }
    let effort = effort_named(&h.snap, "greeting").unwrap().id;
    h.call(Tool::Effort(EffortTool::ProposePlan(ProposePlan {
        effort,
        jobs: vec![PlanJob {
            task: TaskId(1),
            area: area.into(),
            after: Vec::new(),
        }],
        repo: None,
        size,
        plan: "A friendly greeting.".into(),
    })))
}

pub fn plan_question(s: &Snapshot) -> Option<InboxId> {
    s.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Permission { tool, .. } if tool == PLAN_PERMISSION => Some(i.id),
        _ => None,
    })
}

pub fn answer_plan(h: &mut Harness, answer: PermissionAnswer) {
    h.wait_for("the plan", |s| plan_question(s).is_some());
    let item = plan_question(&h.snap).unwrap();
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer,
    }));
    h.wait_for("the answer", |s| plan_question(s).is_none());
}

/// The build of the effort `greeting`.
pub fn build(s: &Snapshot) -> &Build {
    let effort = effort_named(s, "greeting").expect("the effort");
    effort.build.as_ref().expect("its build")
}

pub fn ask_for_job(h: &Harness, area: &str, size: JobSize) -> (String, bool) {
    ask_for_job_on(h, area, 1, size)
}

pub fn ask_for_job_on(h: &Harness, area: &str, task: i64, size: JobSize) -> (String, bool) {
    h.call(Tool::Area(AreaTool::StartJob(StartJob {
        area: area.into(),
        title: None,
        task: TaskId(task),
        brief: "Make the greeting friendly.".into(),
        size,
        repo: None,
        model: None,
        effort: None,
    })))
}

pub fn finish(
    h: &Harness,
    agent: &AgentId,
    result: StageResult,
    page: &str,
    notes: &str,
) -> (String, bool) {
    end_stage(h, agent, finished(result, page, notes))
}

/// [`finish`], with other words for the user who tries it.
pub fn finish_saying(
    h: &Harness,
    agent: &AgentId,
    result: StageResult,
    to_try: &str,
) -> (String, bool) {
    let finish = FinishStage {
        to_try: to_try.into(),
        ..finished(result, "", "")
    };
    end_stage(h, agent, finish)
}

fn finished(result: StageResult, page: &str, notes: &str) -> FinishStage {
    FinishStage {
        result,
        why: "because".into(),
        page: page.into(),
        notes: notes.into(),
        to_try: "Run greet and read what it says.".into(),
    }
}

fn end_stage(h: &Harness, agent: &AgentId, finish: FinishStage) -> (String, bool) {
    result_text(socket_call(
        &h.socket(),
        tool(
            &agent.0,
            Tool::Coordination(CoordinationTool::FinishStage(finish)),
        ),
    ))
}

pub fn job(s: &Snapshot, id: i64) -> Option<&Job> {
    s.areas
        .iter()
        .flat_map(|a| &a.jobs)
        .find(|j| j.id == JobId(id))
}

pub fn at(s: &Snapshot, id: i64, state: JobState, stage: Option<Stage>) -> bool {
    job(s, id).is_some_and(|j| j.state == state && j.stage == stage)
}

pub fn exited() -> DriverEvent {
    DriverEvent::Exited(ExitInfo {
        code: Some(0),
        signal: None,
        success: true,
        stderr_tail: Vec::new(),
    })
}

/// The session started last ends, as one does whose input was closed.
pub fn end_latest(h: &Harness) {
    h.fake.send_event(exited());
}

/// The same for session `n`, from 1.
pub fn end_session(h: &Harness, n: usize) {
    h.fake.send_event_to(n - 1, exited());
}

pub fn copy_of(h: &Harness) -> PathBuf {
    h.repo.join(".worktrees/copy-1")
}

pub fn commit(copy: &Path, file: &str) {
    std::fs::write(copy.join(file), "hello").unwrap();
    git(copy, &["add", "."]);
    git(copy, &["commit", "-qm", file]);
}

pub fn area_id(h: &Harness, name: &str) -> AgentId {
    let area = h.snap.areas.iter().find(|a| a.name == name);
    area_agent(area.expect("the area").id)
}

pub fn reviewer(s: &Snapshot) -> Option<AgentId> {
    let found = s.agents.iter().find(|a| a.kind == AgentKind::Reviewer);
    found.map(|a| a.id.clone())
}

pub fn shutdowns(h: &Harness) -> usize {
    let sent = h.fake.sent();
    sent.iter()
        .filter(|s| matches!(s, Sent::Shutdown(_)))
        .count()
}

/// The area `name` is at work on job 1: its session is session `n`.
pub fn wait_building(h: &mut Harness, n: usize) {
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, n);
    h.wait_for_note("Make the greeting friendly.");
}
