//! Builds (ADR 0040) in the sample world: a plan that waits for the go, work to try, and work
//! whose pull request is not merged. Only with [`MockConfig::builds`](crate::MockConfig).

use dovetail_api::area::{
    AreaEvent, AreaId, Job, JobId, JobSize, JobState, PassedStage, Stage, StageResult,
};
use dovetail_api::effort::{
    Build, BuildId, BuildStage, Built, Effort, EffortCommand, EffortEvent, EffortId, PlannedJob,
    TryState, Trying,
};
use dovetail_api::inbox::{InboxId, InboxItem, InboxKind, PLAN_PERMISSION, PermissionAnswer};
use dovetail_api::task::{TaskEvent, TaskId, TaskStatus};
use dovetail_api::{Event, Snapshot};
use serde_json::json;

use crate::world::{COORDINATOR, agent_id};
use crate::{MockCore, world};

const PLAN: &str = "Medium: it touches the parser and the screen, and you will want to see it.\n\n\
## What you get\n\nTyping `!2 Fix the login` anywhere writes down a P2 task, without a form.\n\n\
## How\n\n1. A parser for one line: priority, bucket, title.\n2. The capture box uses it, and shows \
what it understood below the line.\n\n## Not in it\n\nDates and repeating tasks.";

fn build(id: i64, jobs: &[(i64, i64)], stage: BuildStage) -> Build {
    Build {
        id: BuildId(id),
        jobs: jobs
            .iter()
            .map(|(task, area)| PlannedJob {
                task: TaskId(*task),
                area: AreaId(*area),
            })
            .collect(),
        branch: None,
        // The mock's builds got their go in the order they are numbered.
        place: if stage == BuildStage::Shape { 0 } else { id },
        started: !matches!(stage, BuildStage::Shape | BuildStage::Build),
        repo: None,
        size: if jobs.len() > 1 {
            JobSize::LARGE
        } else {
            JobSize::MEDIUM
        },
        stages: vec![Stage::Build, Stage::Review, Stage::Land],
        tried: true,
        plan: PLAN.into(),
        stage,
        try_first: false,
        to_try: String::new(),
        built: None,
        asked: None,
    }
}

/// Adds the builds to the starting world.
pub(crate) fn seed(state: &mut Snapshot) {
    let now_ms = state.now_ms;
    let mut to_try = build(1, &[(11, 2)], BuildStage::Try);
    to_try.try_first = true;
    to_try.to_try = "Not installed yet. Open the task list: each area's rows have its colour, \
                     also after you sort them.\n\n“Try it” runs it on sample data."
        .into();
    let mut landing = build(3, &[(12, 2)], BuildStage::Land);
    landing.try_first = true;
    landing.to_try = "Start a sixth session: it waits for memory instead of failing.".into();
    for (build, page, branch) in [
        (
            &mut to_try,
            "Each area's rows have its colour.",
            "dovetail/screens-12",
        ),
        (
            &mut landing,
            "A start waits for memory.",
            "dovetail/screens-10",
        ),
    ] {
        build.built = Some(Built {
            page: format!("{page}\n\n- Rows without an area stay grey."),
            branch: Some(branch.into()),
            commit: Some("3f9c2d1".into()),
        });
    }
    let builds = [
        (EffortId(2), to_try),
        (EffortId(3), build(2, &[(5, 1)], BuildStage::Shape)),
        (EffortId(4), landing),
    ];
    for (id, title, effort) in [
        (11, "Colour the rows of each area", 2),
        (12, "Wait for free memory before a start", 4),
    ] {
        let mut task = world::task(id, title, TaskStatus::Review, None, None, 0);
        task.effort = EffortId(effort);
        state.tasks.push(task);
    }
    let large = build(4, &[(13, 1), (14, 2), (15, 2)], BuildStage::Build);
    for (name, build, titles) in [
        (
            "tags",
            large,
            &[(13, "Keep tags"), (14, "Show tags"), (15, "Filter by tag")][..],
        ),
        (
            "quick-start",
            build(5, &[(16, 2)], BuildStage::Build),
            &[(16, "Start without a project")][..],
        ),
    ] {
        let id = EffortId(build.id.0 + 4);
        for (task, title) in titles {
            let mut task = world::task(*task, title, TaskStatus::Todo, None, None, 0);
            task.effort = id;
            state.tasks.push(task);
        }
        state.efforts.push(Effort {
            id,
            name: name.into(),
            build: Some(build),
            criteria: Vec::new(),
            ..state.efforts[1].clone()
        });
    }
    let done = |id: i64, build: i64, task: i64, branch: &str, why: &str| Job {
        id: JobId(id),
        area: AreaId(2),
        task: TaskId(task),
        build: Some(BuildId(build)),
        brief: PLAN.into(),
        state: JobState::Done,
        stages: vec![Stage::Build, Stage::Review],
        stage: None,
        branch: Some(branch.into()),
        summary: why.into(),
        passed: vec![PassedStage {
            stage: Stage::Build,
            result: StageResult::Pass,
            why: why.into(),
            page: "- Every row takes the colour of its area.\n- Rows without an area stay grey."
                .into(),
            commit: Some("3f9c2d1".into()),
            at_ms: now_ms - 30 * 60_000,
        }],
        created_ms: now_ms - 90 * 60_000,
        finished_ms: Some(now_ms - 20 * 60_000),
    };
    if let Some(screens) = state.areas.iter_mut().find(|a| a.id == AreaId(2)) {
        screens.jobs = vec![
            done(
                12,
                1,
                11,
                "dovetail/screens-12",
                "Each area's rows have its colour.",
            ),
            done(
                10,
                3,
                12,
                "dovetail/screens-10",
                "A start waits for memory.",
            ),
        ];
    }
    for (effort, build) in builds {
        if let Some(effort) = state.efforts.iter_mut().find(|e| e.id == effort) {
            if build.stage == BuildStage::Shape {
                state.inbox.push(InboxItem {
                    options: Vec::new(),
                    round: None,
                    title: None,
                    id: InboxId(4),
                    agent: agent_id(COORDINATOR),
                    at_ms: now_ms - 30_000,
                    kind: InboxKind::Permission {
                        tool: PLAN_PERMISSION.into(),
                        input: json!({
                            "build": build.id.0,
                            "effort": effort.id.0,
                            "name": effort.name,
                            "plan": build.plan,
                        }),
                        reason: None,
                        suggestions: Vec::new(),
                    },
                });
            }
            effort.build = Some(build);
        }
    }
    state.can_try = true;
}

impl MockCore {
    /// The answer to a plan.
    pub(crate) fn answer_plan(&mut self, id: BuildId, answer: &PermissionAnswer) {
        let builds = self.state.efforts.iter().filter_map(|e| e.build.as_ref());
        let last = builds.map(|b| b.place).max().unwrap_or(0);
        self.change_build(id, |build| match answer {
            PermissionAnswer::Deny { message } => {
                build.asked = Some(message.clone().unwrap_or_default());
            }
            _ => {
                build.stage = BuildStage::Build;
                build.place = last + 1;
            }
        });
    }

    /// What the user does with a build.
    pub(crate) fn handle_build(&mut self, command: EffortCommand) {
        match command {
            EffortCommand::SetBuildSize { build, size } => {
                let mut sizes = self.state.sizes.iter();
                if let Some(size) = sizes.find(|s| s.size == size).cloned() {
                    self.change_build(build, |b| b.set_size(&size, false));
                }
            }
            EffortCommand::MoveBuild { build, up } => self.move_build(build, up),
            EffortCommand::Good { build } => {
                self.stop_trying();
                for task in self.change_build(build, |b| b.stage = BuildStage::Done) {
                    let mut tasks = self.state.tasks.iter();
                    if let Some(mut task) = tasks.find(|t| t.id == task).cloned() {
                        task.status = TaskStatus::Done;
                        self.emit(Event::Task(TaskEvent::Upserted(task)));
                    }
                }
            }
            EffortCommand::ChangeBuild { build, words } => {
                self.stop_trying();
                self.change_build(build, |b| b.stage = BuildStage::Build);
                self.start_change(build, &words);
            }
            EffortCommand::TryBuild { build } => {
                self.set_trying(Some(Trying {
                    build,
                    state: TryState::Preparing,
                }));
                self.after(1_500, move |core| {
                    if core.state.trying.as_ref().is_some_and(|t| t.build == build) {
                        core.set_trying(Some(Trying {
                            build,
                            state: TryState::Running,
                        }));
                    }
                });
            }
            EffortCommand::StopTrying => self.stop_trying(),
            _ => {}
        }
    }

    fn move_build(&mut self, id: BuildId, up: bool) {
        let queue: Vec<(BuildId, i64)> = self
            .state
            .build_queue()
            .iter()
            .map(|b| (b.id, b.place))
            .collect();
        let Some(at) = queue.iter().position(|(b, _)| *b == id) else {
            return self.fail("that build is not in the queue any more".into());
        };
        let other = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some((other, place)) = other.and_then(|i| queue.get(i)).copied() {
            let mine = queue[at].1;
            self.change_build(id, |b| b.place = place);
            self.change_build(other, |b| b.place = mine);
        }
    }

    fn stop_trying(&mut self) {
        if self.state.trying.is_some() {
            self.set_trying(None);
        }
    }

    fn set_trying(&mut self, now: Option<Trying>) {
        let can = self.state.can_try;
        self.emit(Event::Effort(EffortEvent::Trying { now, can }));
    }

    /// The build's tasks; none when there is no such build.
    fn change_build(&mut self, id: BuildId, change: impl FnOnce(&mut Build)) -> Vec<TaskId> {
        let of = |b: &Build| b.id == id;
        let mut efforts = self.state.efforts.iter();
        let found = efforts.find(|e| e.build.as_ref().is_some_and(of)).cloned();
        let Some(mut effort) = found else {
            self.fail("this work is finished".into());
            return Vec::new();
        };
        let mut tasks = Vec::new();
        if let Some(build) = &mut effort.build {
            change(build);
            tasks = build.jobs.iter().map(|j| j.task).collect();
        }
        self.emit(Event::Effort(EffortEvent::Upserted(effort)));
        tasks
    }

    fn start_change(&mut self, id: BuildId, words: &str) {
        let of = |j: &Job| j.build == Some(id);
        let mut areas = self.state.areas.iter();
        let Some(mut area) = areas.find(|a| a.jobs.iter().any(of)).cloned() else {
            return;
        };
        let Some(mut job) = area.jobs.iter().find(|j| of(j)).cloned() else {
            return;
        };
        job.id = JobId(area.jobs.iter().map(|j| j.id.0).max().unwrap_or(0) + 1);
        (job.state, job.stage) = (JobState::Queued, None);
        (job.brief, job.summary) = (words.to_owned(), String::new());
        (job.passed, job.finished_ms) = (Vec::new(), None);
        area.jobs.insert(0, job);
        self.emit(Event::Area(AreaEvent::Upserted(area)));
    }
}

/// The build a permission item is about, when it asks for a go.
pub(crate) fn asked_for(kind: &InboxKind) -> Option<BuildId> {
    match kind {
        InboxKind::Permission { tool, input, .. } if tool == PLAN_PERMISSION => {
            input.get("build")?.as_i64().map(BuildId)
        }
        _ => None,
    }
}
