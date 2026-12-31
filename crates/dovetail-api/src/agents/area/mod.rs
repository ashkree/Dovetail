//! The `area` feature: the project's lasting workers and the jobs they do (ADR 0038, ADR 0040).
//!
//! An area is a stored record. Its session runs only while it has a job; what lasts is its page
//! of notes.

mod apply;
mod command;
mod event;
pub(crate) use apply::apply;
pub use command::AreaCommand;
pub use event::AreaEvent;

use crate::agent::AgentId;
use crate::effort::BuildId;
use crate::task::TaskId;
use serde::{Deserialize, Serialize};

/// Most open areas in a project.
pub const MAX_AREAS: usize = 6;
/// Most characters of an area's notes: one page.
pub const NOTES_MAX: usize = 6_000;
/// How often a review may send work back before the job stops for the coordinator.
pub const MAX_SENT_BACK: u32 = 2;

/// An area's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AreaId(pub i64);

/// A job's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JobId(pub i64);

/// A part of the project that keeps one worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    /// Its id.
    pub id: AreaId,
    /// Its name, unique among the project's open areas.
    pub name: String,
    /// The files it looks after.
    pub paths: Vec<AreaPath>,
    /// What it knows, one page of at most [`NOTES_MAX`] characters.
    pub notes: String,
    /// Its colour, 0 to 5: it keeps it for good.
    pub colour: u8,
    /// When it last had a job, in Unix milliseconds.
    pub last_on_ms: Option<i64>,
    /// Its latest finished job, if any, then the open ones in the order they run.
    pub jobs: Vec<Job>,
}

impl Job {
    /// It only reviews: it checks a whole build once its jobs are done.
    pub fn reviews_the_whole(&self) -> bool {
        self.stages == [Stage::Review]
    }
}

impl Area {
    /// The job it does now, or stopped in.
    pub fn active_job(&self) -> Option<&Job> {
        self.jobs.iter().find(|j| j.state.is_active())
    }

    /// Whether it has a job that is not finished.
    pub fn has_open_job(&self) -> bool {
        self.jobs.iter().any(|j| j.state.is_open())
    }
}

/// Files an area looks after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaPath {
    /// The repo, by name; `None` in a project with one repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// A folder or a glob, relative to the repo.
    pub path: String,
}

/// One piece of work an area does, from its brief to its landing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// Its id.
    pub id: JobId,
    /// The area that does it.
    pub area: AreaId,
    /// The task it works on.
    pub task: TaskId,
    /// The build it is part of; `None` for small work nobody planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildId>,
    /// What the area was asked, as the coordinator wrote it.
    pub brief: String,
    /// Where it stands.
    pub state: JobState,
    /// The stages it goes through, fixed when it was given.
    pub stages: Vec<Stage>,
    /// The stage it is in; `None` before it starts and once it is finished.
    pub stage: Option<Stage>,
    /// Its branch, once its code copy is ready.
    pub branch: Option<String>,
    /// Why it waits, also while it runs, or what came of it.
    pub summary: String,
    /// The stages that ended, oldest first.
    pub passed: Vec<PassedStage>,
    /// When it was given, in Unix milliseconds.
    pub created_ms: i64,
    /// When it ended.
    pub finished_ms: Option<i64>,
}

/// Where a [`Job`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// It waits for its turn.
    Queued,
    /// It is being worked on.
    Running,
    /// It stopped and needs an answer.
    Waiting,
    /// It went through all its stages.
    Done,
    /// It was given up.
    Dropped,
}

impl JobState {
    /// Not finished.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Waiting)
    }

    /// Started and not finished.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }
}

/// A stage of a job (ADR 0040).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The area does the work.
    Build,
    /// A fresh session that cannot change files checks it.
    Review,
    /// The area lands it and writes its notes.
    Land,
}

impl Stage {
    /// Its name, also the name of its prompt file.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Build => "build",
            Stage::Review => "review",
            Stage::Land => "land",
        }
    }
}

/// How big a job is, which decides its stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobSize {
    /// A clear job with no open choices: no review.
    Small,
    /// Everything else.
    #[default]
    Medium,
}

impl JobSize {
    /// The stages a job of this size goes through. `try_first`: the user tries it before it
    /// lands, so landing is a job of its own, after their "good".
    pub fn stages(self, try_first: bool) -> Vec<Stage> {
        match self {
            JobSize::Small => vec![Stage::Build, Stage::Land],
            JobSize::Medium if try_first => vec![Stage::Build, Stage::Review],
            JobSize::Medium => vec![Stage::Build, Stage::Review, Stage::Land],
        }
    }
}

/// How a stage ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageResult {
    /// It is done; the job goes on.
    Pass,
    /// The review found something; the area fixes it.
    Back,
    /// It cannot go on without an answer.
    Blocked,
}

/// A stage that ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassedStage {
    /// The stage.
    pub stage: Stage,
    /// How it ended.
    pub result: StageResult,
    /// The line of why.
    pub why: String,
    /// The page it left: what was built, what the review found, where it landed.
    pub page: String,
    /// The commit the work was at.
    pub commit: Option<String>,
    /// When, in Unix milliseconds.
    pub at_ms: i64,
}

/// The agent id of the reviewer that starts at `now_ms` for `job`.
pub fn reviewer_agent(job: JobId, now_ms: i64) -> AgentId {
    AgentId(format!("reviewer-{}-{now_ms}", job.0))
}

/// The job that the reviewer `agent` checks; `None` when it is no reviewer.
pub fn reviewed_job(agent: &AgentId) -> Option<JobId> {
    let (job, _) = agent.0.strip_prefix("reviewer-")?.split_once('-')?;
    job.parse().ok().map(JobId)
}

/// The agent id of area `id`'s session.
pub fn area_agent(id: AreaId) -> AgentId {
    AgentId(format!("area-{}", id.0))
}
