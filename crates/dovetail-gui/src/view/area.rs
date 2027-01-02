//! Areas (ADR 0038, 0040): their rows in the sidebar, and what their page has beyond a worker's.
//! A row is about the area's job, also while a reviewer works on it: the reviewer has no row.

use dovetail_api::Snapshot;
use dovetail_api::agent::{Agent, AgentId, AgentStatus};
use dovetail_api::area::{
    Area, Job, JobState, NOTES_MAX, Stage, StageResult, area_agent, reviewed_job,
};
use dovetail_api::task::TaskId;
use serde::Serialize;

use super::side::{self, Worker, WorkerState};
use super::{Tone, page};
use crate::format::{self, visible};

const TONES: [Tone; 6] = [
    Tone::Teal,
    Tone::Rose,
    Tone::Lime,
    Tone::Sand,
    Tone::Sky,
    Tone::Clay,
];

/// What an area's page has beyond a worker's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AreaPart {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// It is a helper: it goes when its job is over, and has no files and no notes.
    pub helper: bool,
    /// The files it looks after.
    pub paths: Vec<String>,
    /// Its notes, as they are written.
    pub notes: String,
    /// The most characters they may have.
    pub notes_max: u32,
    /// Its notes to read, as HTML.
    pub notes_html: String,
    /// The job it has, or had last.
    pub job: Option<JobPart>,
    /// The tasks of the jobs that wait for their turn after that one.
    pub next: Vec<String>,
}

/// An area's job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct JobPart {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its task.
    pub task: String,
    /// Where it stands, in a few words.
    pub state: String,
    /// It can be stopped.
    pub open: bool,
    /// Its stages, in order.
    pub stages: Vec<StagePart>,
    /// What each stage left that has ended, the newest first.
    pub passed: Vec<Passed>,
}

/// A stage of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct StagePart {
    /// Its name.
    pub name: String,
    /// Where it stands.
    pub step: side::Step,
}

/// A stage that ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Passed {
    /// The stage and how it ended.
    pub title: String,
    /// Why, in a line.
    pub why: String,
    /// The page it left, as HTML; empty when it left none.
    pub page: String,
}

/// The area whose session `agent` is.
pub fn of<'a>(snap: &'a Snapshot, agent: &AgentId) -> Option<&'a Area> {
    snap.areas.iter().find(|a| area_agent(a.id) == *agent)
}

/// The colour an area keeps for good; its reviewer has it too.
pub fn tone(snap: &Snapshot, agent: &AgentId) -> Option<Tone> {
    let area = of(snap, agent).or_else(|| {
        let job = reviewed_job(agent)?;
        let mut all = snap.areas.iter();
        all.find(|a| a.jobs.iter().any(|j| j.id == job))
    })?;
    TONES.get(usize::from(area.colour) % TONES.len()).copied()
}

/// The area that has an unfinished job on `task`, and that job.
pub fn on_task(snap: &Snapshot, task: TaskId) -> Option<(&Area, &Job)> {
    snap.areas.iter().find_map(|a| {
        let mut open = a.jobs.iter().filter(|j| j.state.is_open());
        Some((a, open.find(|j| j.task == task)?))
    })
}

fn doing(stage: Option<&Stage>) -> String {
    match stage {
        Some(Stage::Build) => "Building".into(),
        Some(Stage::Review) => "Being reviewed".into(),
        Some(Stage::Land) => "Landing".into(),
        Some(own @ Stage::Own(_)) => visible(&own.title()),
        None => "Getting ready".into(),
    }
}

/// Whether `area` has work to show. A build that is still in the queue shows there.
pub fn is_busy(snap: &Snapshot, area: &Area) -> bool {
    let queue = snap.build_queue();
    let mut open = area.jobs.iter().filter(|j| j.state.is_open());
    open.any(|j| !queue.iter().any(|b| j.build == Some(b.id)))
}

/// Who works on the job right now: the area's session, or its reviewer's.
fn at_it<'a>(snap: &'a Snapshot, area: &Area, job: &Job) -> Option<&'a Agent> {
    let id = area_agent(area.id);
    snap.agents.iter().find(|a| {
        if job.is_reviewed() {
            reviewed_job(&a.id) == Some(job.id) && a.status != AgentStatus::Done
        } else {
            a.id == id
        }
    })
}

/// The row of `area`.
pub fn row(snap: &Snapshot, area: &Area) -> Worker {
    let id = area_agent(area.id);
    let mut row = Worker {
        id: id.0.clone(),
        name: visible(&area.name),
        tone: TONES[usize::from(area.colour) % TONES.len()],
        state: WorkerState::Idle,
        now: "off".into(),
        job: String::new(),
        steps: Vec::new(),
        asks: page::asks(snap, &id),
    };
    let queued = || area.jobs.iter().find(|j| j.state == JobState::Queued);
    let Some(job) = area.active_job() else {
        if let Some(job) = queued() {
            row.now = "waits for its turn".into();
            row.job = side::title(snap, job.task).unwrap_or_default();
        }
        return row;
    };
    let task = side::title(snap, job.task).unwrap_or_default();
    row.job = format!("{}: {task}", doing(job.stage.as_ref()));
    // Its own question comes first: the job cannot go on without the answer.
    if let Some(asking) = snap.agents.iter().find(|a| a.id == id)
        && asking.status == AgentStatus::NeedsYou
        && let Some(asking) = side::worker(snap, asking)
    {
        return Worker {
            tone: row.tone,
            ..asking
        };
    }
    if job.state == JobState::Waiting {
        row.now = "stopped".into();
        row.job = visible(&job.summary);
        return row;
    }
    let Some(at_it) = at_it(snap, area, job).and_then(|a| side::worker(snap, a)) else {
        (row.state, row.now) = (WorkerState::Run, "Getting ready".into());
        return row;
    };
    row.state = at_it.state;
    row.now = at_it.now;
    row.steps = at_it.steps;
    row.asks = row.asks.or(at_it.asks);
    if at_it.state == WorkerState::Bad {
        row.job = at_it.job;
    }
    row
}

/// The part of the page that only areas have.
pub fn part(snap: &Snapshot, area: &Area) -> AreaPart {
    let task = |id: TaskId| {
        let title = side::title(snap, id).unwrap_or_default();
        format!("#{} {}", id.0, visible(&title))
    };
    let queued = |j: &&Job| j.state == JobState::Queued;
    let job = area
        .active_job()
        .or_else(|| area.jobs.iter().find(|j| !j.state.is_open()));
    AreaPart {
        id: area.id.0,
        helper: area.helper,
        paths: area
            .paths
            .iter()
            .map(|p| match &p.repo {
                Some(repo) => format!("{} in {}", visible(&p.path), visible(repo)),
                None => visible(&p.path),
            })
            .collect(),
        notes: area.notes.clone(),
        notes_max: NOTES_MAX.try_into().unwrap_or(u32::MAX),
        notes_html: format::markdown(&area.notes),
        job: job.map(|job| JobPart {
            id: job.id.0,
            task: task(job.task),
            state: match job.state {
                JobState::Queued => "Waits for its turn".into(),
                JobState::Running => doing(job.stage.as_ref()),
                JobState::Waiting => format!("Stopped: {}", visible(&job.summary)),
                JobState::Done => format!("Finished: {}", visible(&job.summary)),
                JobState::Dropped => format!("Given up: {}", visible(&job.summary)),
            },
            open: job.state.is_open(),
            stages: stages(job),
            passed: job
                .passed
                .iter()
                .rev()
                .map(|p| Passed {
                    title: ended(&p.stage, p.result),
                    why: visible(&p.why),
                    page: format::markdown(&p.page),
                })
                .collect(),
        }),
        next: area
            .jobs
            .iter()
            .filter(queued)
            .map(|j| task(j.task))
            .collect(),
    }
}

fn ended(stage: &Stage, result: StageResult) -> String {
    if let Stage::Own(_) = stage {
        let how = match result {
            StageResult::Pass => "done",
            StageResult::Back => "sent back",
            StageResult::Blocked => "stopped",
        };
        return format!("{}: {how}", visible(&stage.title()));
    }
    match (stage, result) {
        (Stage::Build, StageResult::Pass) => "Built",
        (Stage::Review, StageResult::Pass) => "Reviewed, and found good",
        (Stage::Land, StageResult::Pass) => "Landed",
        (Stage::Review, StageResult::Back) => "Reviewed, and sent back",
        (_, StageResult::Back) => "Sent back",
        (Stage::Build, StageResult::Blocked) => "Building stopped",
        (Stage::Review, StageResult::Blocked) => "The review stopped",
        (Stage::Land, StageResult::Blocked) => "Landing stopped",
        (Stage::Own(_), _) => "",
    }
    .into()
}

fn stages(job: &Job) -> Vec<StagePart> {
    let now = job
        .stage
        .as_ref()
        .and_then(|s| job.stages.iter().position(|x| x == s));
    let one = |(at, stage): (usize, &Stage)| StagePart {
        name: visible(&stage.title()),
        step: match now {
            Some(now) if at < now => side::Step::Done,
            Some(now) if at == now && job.state == JobState::Waiting => side::Step::Held,
            Some(now) if at == now => side::Step::Run,
            _ if job.state == JobState::Done => side::Step::Done,
            _ => side::Step::Next,
        },
    };
    job.stages.iter().enumerate().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::agent::AgentKind;
    use dovetail_api::area::reviewer_agent;

    /// The reviewer has no row of its own: its work shows on the area's, and a stopped job says
    /// why instead.
    #[test]
    fn a_row_is_about_the_job_whoever_works_on_it() {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let of = |snap: &Snapshot| row(snap, &snap.areas[0]);
        assert_eq!(of(&snap).state, WorkerState::Run);
        assert!(of(&snap).job.starts_with("Building: "));

        let id = area_agent(snap.areas[0].id);
        let mut reviewer = snap.agents.iter().find(|a| a.id == id).unwrap().clone();
        reviewer.id = reviewer_agent(snap.areas[0].jobs[0].id, 1);
        let reviewer_id = reviewer.id.clone();
        reviewer.kind = AgentKind::Reviewer;
        reviewer.status_line = "reading the change".into();
        for agent in &mut snap.agents {
            if agent.id == id {
                agent.status = AgentStatus::Idle;
            }
        }
        snap.agents.push(reviewer);
        snap.areas[0].jobs[0].stage = Some(Stage::Review);
        let shown = of(&snap);
        assert_eq!(
            (shown.state, shown.now.as_str()),
            (WorkerState::Run, "reading the change")
        );
        assert_eq!(tone(&snap, &reviewer_id), Some(shown.tone));

        snap.areas[0].jobs[0].state = JobState::Waiting;
        snap.areas[0].jobs[0].summary = "which colour?".into();
        let shown = of(&snap);
        assert_eq!(
            (shown.now, shown.job),
            ("stopped".into(), "which colour?".into())
        );
    }
}
