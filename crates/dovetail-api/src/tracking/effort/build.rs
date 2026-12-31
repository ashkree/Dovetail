//! Builds (ADR 0040): an effort's way from its plan to "good". Its work is done by an area, in
//! jobs ([`crate::area::Job`]).

use crate::area::{AreaId, JobSize, SizeStages, Stage, stage_names};
use crate::project::RepoId;
use crate::task::TaskId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Most characters of a plan: one page.
pub const PLAN_MAX: usize = 6_000;
/// Most jobs a plan can have.
pub const MAX_PLANNED_JOBS: usize = 12;

/// A build's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BuildId(pub i64);

/// One piece of planned work of an effort. An effort has one at a time; the next one can be
/// planned once it is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    /// Its id.
    pub id: BuildId,
    /// Its planned jobs, one for each of its tasks. Several make it large: Dovetail has the whole
    /// reviewed once more when they are done.
    pub jobs: Vec<PlannedJob>,
    /// The repo it is done in; `None` in a folder that is not a stored repo.
    pub repo: Option<RepoId>,
    /// How big it is; the user can change it before the go.
    pub size: JobSize,
    /// The stages of each of its jobs, fixed with the plan.
    pub stages: Vec<Stage>,
    /// The user tries it before it is finished.
    pub tried: bool,
    /// The plan, one page of at most [`PLAN_MAX`] characters.
    pub plan: String,
    /// Where it stands.
    pub stage: BuildStage,
    /// The user tries it before it lands, not after. It follows how the project lands its work,
    /// unless the project's pipeline file says it, and is fixed with the plan.
    pub try_first: bool,
    /// The branch its jobs land on when there are several and the user tries it first. The whole
    /// lands from there.
    pub branch: Option<String>,
    /// Its place in the queue, lowest first, from the user's go on; 0 before that.
    pub place: i64,
    /// A job of it has begun.
    pub started: bool,
    /// What the user opens to try it, and what to look for. Empty until it is built.
    pub to_try: String,
    /// What was built; `None` until a job of it is done.
    pub built: Option<Built>,
    /// The user wants the plan changed, in these words (which may be empty); `None` once there is
    /// a new plan.
    pub asked: Option<String>,
}

/// One job of a [`Build`]'s plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedJob {
    /// The task it does. A job waits for the build's jobs on the tasks its task waits for.
    pub task: TaskId,
    /// The area that does it.
    pub area: AreaId,
}

/// What the last finished job of a [`Build`] left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    /// The words of the area that built it.
    pub page: String,
    /// Its branch; `None` without git.
    pub branch: Option<String>,
    /// The last commit; `None` without git.
    pub commit: Option<String>,
}

impl Build {
    /// Whether more is to come of it.
    pub fn is_open(&self) -> bool {
        self.stage != BuildStage::Done
    }

    /// Gives it the stages of `size`. `try_first`: where the project's way of landing puts "try".
    pub fn set_size(&mut self, size: &SizeStages, try_first: bool) {
        self.size = size.size.clone();
        self.stages = size.stages.clone();
        self.tried = size.tried;
        self.try_first = size.tried && size.try_first.unwrap_or(try_first);
    }

    /// It has several jobs.
    pub fn is_large(&self) -> bool {
        self.jobs.len() > 1
    }

    /// Whether `task` is one of its tasks.
    pub fn does(&self, task: TaskId) -> bool {
        self.jobs.iter().any(|j| j.task == task)
    }

    /// The areas its plan needs.
    pub fn areas(&self) -> BTreeSet<AreaId> {
        self.jobs.iter().map(|j| j.area).collect()
    }

    /// A fresh reviewer looks at all of it once its jobs are done.
    pub fn reviews_the_whole(&self) -> bool {
        self.is_large() && self.stages.contains(&Stage::Review)
    }

    /// How many reviews its plan comes to: those of each job, and one of the whole when there are
    /// several. What a review finds can add to it.
    pub fn reviews(&self) -> usize {
        let each = self.stages.iter().filter(|s| s.is_review()).count();
        self.jobs.len() * each + usize::from(self.reviews_the_whole())
    }

    /// The stages a job of it goes through. When the user tries it before it lands, landing is a
    /// job of its own, after their "good".
    pub fn job_stages(&self) -> Vec<Stage> {
        let mut stages = self.stages.clone();
        // On a branch of the build's own, a job lands there and the user still tries it first.
        if self.try_first && self.branch.is_none() {
            stages.retain(|s| *s != Stage::Land);
        }
        stages
    }

    /// What it goes through after the go, by name, "try" included.
    pub fn stage_names(&self) -> Vec<String> {
        stage_names(&self.stages, self.tried, self.try_first)
    }

    /// Whether it has the user's go and nothing of it has begun: it is in the queue.
    pub fn is_queued(&self) -> bool {
        self.stage == BuildStage::Build && !self.started
    }

    /// Whether it waits for the user's go.
    pub fn waits_for_go(&self) -> bool {
        self.stage == BuildStage::Shape && self.asked.is_none()
    }
}

/// Where a [`Build`] stands. Its review is a stage of its job, not of the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildStage {
    /// It is planned; nothing starts before the user's go.
    Shape,
    /// An area works on it.
    Build,
    /// It waits for the user to try it.
    Try,
    /// The user said "good" (or it is small), and it is on its way to the default branch.
    Land,
    /// It is finished.
    Done,
}

/// A build that is being tried on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trying {
    /// The build.
    pub build: BuildId,
    /// How far that is.
    pub state: TryState,
}

/// Where a [`Trying`] stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TryState {
    /// The code copy is in use; it starts by itself after that.
    Waiting {
        /// The job that has the copy, in words.
        on: String,
    },
    /// The code copy is being made ready.
    Preparing,
    /// The recipe's `try` command runs.
    Running,
    /// It could not start, or ended with an error.
    Failed {
        /// Why, and the last lines it printed.
        output: String,
    },
}
