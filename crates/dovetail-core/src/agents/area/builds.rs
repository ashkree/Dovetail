//! Builds (ADR 0040): an effort's planned work, from the plan over the user's go to their "good".
//!
//! Only the user moves a build out of [`BuildStage::Shape`] and [`BuildStage::Try`]. The rest
//! follows from its jobs, read back from the database by [`Core::settle_build`]: after a job ends,
//! after one is given up, and at the start, so a build cut off between two steps comes right.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::{InboxKind, PLAN_PERMISSION, PermissionAnswer};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::area::{
    Area, AreaId, Job, JobId, JobSize, JobState, PassedStage, SizeStages, Stage, StageResult,
    area_agent,
};
use dovetail_api::code::worktree::{PrLookup, PrState};
use dovetail_api::effort::{
    Build, BuildId, BuildStage, Built, CriterionState, EffortChange, EffortCommand, EffortId,
    EffortStatus, MAX_PLANNED_JOBS, PLAN_MAX, PlannedJob, UNSORTED_EFFORT,
};
use dovetail_api::project::RepoId;
use dovetail_api::task::{Task, TaskChange, TaskId, TaskStatus};
use dovetail_tools::Role;
use dovetail_tools::SocketResponseBody;
use dovetail_tools::effort::ProposePlan;
use serde_json::json;

use super::trying::last_commit;
use super::{AreaError, JobRequest, JobRun, Merge, prompts};
use crate::activity::inbox::Waiter;
use crate::code::worktree_info::Context;
use crate::engine::{COORDINATOR, Core, Input};
use crate::mcp::tools::{error, ok};
use crate::projects::{self, Repo};
use crate::worktree;

/// How long after one look at the pull requests a turn's end asks for the next.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// How a project's finished work lands: the landing skill an area gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    /// On the default branch.
    Main,
    /// In a pull request somebody merges.
    PullRequest,
    /// It stays on its branch.
    Branch,
}

/// A finished job whose pull request is not merged yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unmerged {
    pub(super) job: JobId,
    pub(super) build: Option<BuildId>,
    pub(super) task: TaskId,
    pub(super) branch: String,
    pub(super) repo: Option<RepoId>,
}

/// A plan's jobs once they are checked.
struct Planned {
    jobs: Vec<PlannedJob>,
    /// The repo they work in.
    repo: Repo,
    /// The tasks that now wait for others, with all they wait for.
    deps: Vec<(TaskId, Vec<TaskId>)>,
}

impl Unmerged {
    pub(super) fn new(job: &Job, run: &JobRun) -> Option<Self> {
        Some(Self {
            job: job.id,
            build: job.build,
            task: job.task,
            branch: job.branch.clone()?,
            repo: run.repo,
        })
    }
}

/// Whether the work of a finished job of `build` is where the project's work belongs. On a
/// build's own branch it is not: only the job that lands the whole brings it there.
fn has_landed(build: &Build, job: &Job, run: &JobRun) -> bool {
    let lands = match build.branch {
        Some(_) => job.stages == [Stage::Land],
        None => job.stages.contains(&Stage::Land),
    };
    lands && run.merge.is_none()
}

/// The finished jobs of a build that did work, in the order they finished: jobs that run side by
/// side do not land in the order of their numbers.
fn done_work(jobs: &[(Job, JobRun)]) -> Vec<&(Job, JobRun)> {
    let done = |j: &Job| j.state == JobState::Done && !j.reviews_the_whole();
    let mut work: Vec<_> = jobs.iter().filter(|(j, _)| done(j)).collect();
    work.sort_by_key(|(j, _)| (j.finished_ms, j.id));
    work
}

fn is_open(task: &Task) -> bool {
    !matches!(task.status, TaskStatus::Done | TaskStatus::Archived)
}

impl Core {
    pub(crate) async fn handle_build_command(&mut self, command: EffortCommand) {
        let done = match command {
            EffortCommand::SetBuildSize { build, size } => self.set_build_size(build, size).await,
            EffortCommand::MoveBuild { build, up } => self.move_build(build, up).await,
            EffortCommand::Good { build } => self.good(build).await,
            EffortCommand::ChangeBuild { build, words } => self.change_build(build, &words).await,
            EffortCommand::TryBuild { build } => self.try_build(build).await,
            EffortCommand::StopTrying => {
                self.stop_trying();
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = done {
            self.fail(e);
        }
    }

    // --- finding things ---

    pub(super) fn build(&self, id: BuildId) -> Result<(EffortId, Build), AreaError> {
        self.tracking
            .efforts
            .values()
            .find_map(|e| Some((e.id, e.build.clone().filter(|b| b.id == id)?)))
            .ok_or(AreaError::NoBuild)
    }

    pub(super) fn effort_name(&self, id: EffortId) -> String {
        let effort = self.tracking.efforts.get(&id);
        effort.map_or_else(|| id.0.to_string(), |e| e.name.clone())
    }

    /// The effort whose unfinished build counts on `area`.
    pub(super) fn builds_on(&self, area: AreaId) -> Option<String> {
        self.tracking
            .efforts
            .values()
            .find(|e| {
                let build = e.build.as_ref();
                build.is_some_and(|b| b.is_open() && b.areas().contains(&area))
            })
            .map(|e| e.name.clone())
    }

    /// The last finished job of a build that did work.
    pub(super) async fn last_done_job(&self, id: BuildId) -> Result<(Job, JobRun), AreaError> {
        let jobs = self.db.jobs_of(id).await?;
        done_work(&jobs).pop().cloned().ok_or(AreaError::NoWork)
    }

    /// How work in `repo` lands, by the skills an area gets there.
    pub(super) fn landing(&self, repo: &Repo) -> Landing {
        if repo.is_folder() || !projects::has_git(&repo.path) {
            // The work is where it belongs already.
            return Landing::Main;
        }
        let skills = crate::portable::resolve_portable(
            Role::Area,
            &self.config,
            &self.recipe_for(&repo.name),
            &self.paths,
            &repo.path,
        )
        .skills;
        let has = |name: &str| skills.iter().any(|s| s.name == name);
        // In the order the stage prompt `land.md` gives them.
        if has("open-pull-request") {
            Landing::PullRequest
        } else if has("land-on-main") {
            Landing::Main
        } else {
            Landing::Branch
        }
    }

    async fn put_build(&mut self, build: Build) -> Result<(), AreaError> {
        let effort = self.db.save_build(build).await?;
        self.effort_upserted(effort);
        Ok(())
    }

    fn build_activity(&mut self, effort: EffortId, what: &str) {
        let text = format!("effort {}: {what}", self.effort_name(effort));
        self.activity(ActivityKind::Task, None, text);
    }

    // --- the plan and the go ---

    pub(crate) async fn propose_plan_tool(
        &mut self,
        agent: &AgentId,
        plan: ProposePlan,
    ) -> SocketResponseBody {
        let done = if agent.0 == COORDINATOR {
            self.propose_plan(plan).await
        } else {
            Err(AreaError::NotYourPlan)
        };
        match done {
            Ok(text) => ok(text),
            Err(e) => error(format!("denied: {e}")),
        }
    }

    async fn propose_plan(&mut self, propose: ProposePlan) -> Result<String, AreaError> {
        let id = propose.effort;
        let Some(effort) = self
            .tracking
            .efforts
            .get(&id)
            .filter(|_| id != UNSORTED_EFFORT)
        else {
            return Err(AreaError::NoEffort);
        };
        let name = effort.name.clone();
        if effort.status == EffortStatus::Closed {
            return Err(AreaError::ClosedEffort(name));
        }
        let before = effort.build.clone().filter(Build::is_open);
        // Work that turned out other than planned is planned again, once its job is given up.
        let mut again = false;
        if let Some(before) = before.as_ref().filter(|b| b.stage != BuildStage::Shape) {
            again = before.stage == BuildStage::Build
                && self.open_job_of(before.id).is_none()
                && propose.jobs.iter().any(|j| before.does(j.task));
            if !again {
                return Err(AreaError::BuildUnderWay(name));
            }
        }
        let Planned { jobs, repo, deps } = self.planned_jobs(id, &name, &propose).await?;
        let text = propose.plan.trim().to_owned();
        let length = text.chars().count();
        if length > PLAN_MAX {
            return Err(AreaError::LongPlan(length));
        }
        let mut build = Build {
            id: before.as_ref().map_or(BuildId(0), |b| b.id),
            jobs,
            // What an earlier plan of it landed there stays part of it.
            branch: before.as_ref().and_then(|b| b.branch.clone()),
            place: 0,
            started: false,
            // The user's choice outlives a new plan, unless the work turned out bigger.
            size: JobSize::MEDIUM,
            stages: Vec::new(),
            tried: true,
            try_first: false,
            repo: Some(repo.id).filter(|r| r.0 > 0),
            plan: text,
            stage: BuildStage::Shape,
            to_try: String::new(),
            built: None,
            asked: None,
        };
        let kept = before.as_ref().filter(|b| {
            // A size that is gone from the file, or `large` for what shrank to one job, is not.
            !again && !b.is_large() && b.size != JobSize::LARGE && self.size(&b.size).is_ok()
        });
        let size = match propose.size {
            Some(size) => size,
            None if build.is_large() => JobSize::LARGE,
            None => kept.map_or(JobSize::MEDIUM, |b| b.size.clone()),
        };
        self.give_size(&mut build, &size)?;
        let effort = match before {
            Some(_) => self.db.save_build(build).await?,
            None => self.db.insert_build(id, build).await?,
        };
        self.effort_upserted(effort);
        for (task, deps) in deps {
            self.update_task(task, vec![TaskChange::Deps(deps)]).await;
        }
        self.build_activity(id, "a plan waits for your go");
        Ok(format!(
            "The plan for effort {name} waits for the user's go; the answer arrives as a message."
        ))
    }

    /// The jobs of a plan for effort `id`, checked.
    async fn planned_jobs(
        &self,
        id: EffortId,
        name: &str,
        propose: &ProposePlan,
    ) -> Result<Planned, AreaError> {
        if propose.jobs.len() > MAX_PLANNED_JOBS {
            return Err(AreaError::ManyJobs(propose.jobs.len()));
        }
        let mut jobs: Vec<PlannedJob> = Vec::new();
        let mut repo: Option<Repo> = None;
        let mut deps = Vec::new();
        for planned in &propose.jobs {
            let task = self.task(planned.task).await;
            let Some(task) = task.filter(|t| t.effort == id && is_open(t)) else {
                return Err(AreaError::NotItsTask(planned.task.0, name.to_owned()));
            };
            if jobs.iter().any(|j| j.task == task.id) {
                return Err(AreaError::TaskTwice(task.id.0));
            }
            if let Some(job) = self.open_job_on(task.id) {
                return Err(AreaError::SmallJobOpen(job.0, task.id.0));
            }
            let area = self.agents.areas.named(&planned.area)?;
            let its = self.job_repo(area, propose.repo.as_deref())?;
            if repo.as_ref().is_some_and(|r| r.path != its.path) {
                return Err(AreaError::TwoRepos);
            }
            repo = Some(its);
            let in_plan = |t: &TaskId| propose.jobs.iter().any(|j| j.task == *t);
            if let Some(other) = planned.after.iter().find(|t| !in_plan(t)) {
                return Err(AreaError::AfterOther(task.id.0, other.0));
            }
            // What it waits for outside the plan stays.
            let mut wants: Vec<TaskId> = task.deps.clone();
            wants.retain(|t| !in_plan(t));
            wants.extend(&planned.after);
            wants.sort_unstable();
            wants.dedup();
            let mut has = task.deps.clone();
            has.sort_unstable();
            if wants != has {
                deps.push((task.id, wants));
            }
            jobs.push(PlannedJob {
                task: task.id,
                area: area.id,
            });
        }
        // Whatever can start is taken out until nothing is left, or a circle.
        let mut left: Vec<_> = propose.jobs.iter().collect();
        while !left.is_empty() {
            let waiting: BTreeSet<TaskId> = left.iter().map(|j| j.task).collect();
            left.retain(|j| j.after.iter().any(|t| waiting.contains(t)));
            if left.len() == waiting.len() {
                return Err(AreaError::Circle);
            }
        }
        Ok(Planned {
            jobs,
            repo: repo.ok_or(AreaError::NoWork)?,
            deps,
        })
    }

    /// The unfinished job of a build, if it has one.
    fn open_job_of(&self, build: BuildId) -> Option<JobId> {
        let mut jobs = self.agents.areas.all.values().flat_map(|a| &a.jobs);
        jobs.find(|j| j.state.is_open() && j.build == Some(build))
            .map(|j| j.id)
    }

    pub(super) fn open_job_on(&self, task: TaskId) -> Option<JobId> {
        let mut jobs = self.agents.areas.all.values().flat_map(|a| &a.jobs);
        jobs.find(|j| j.state.is_open() && j.task == task)
            .map(|j| j.id)
    }

    /// Keeps the question for a go in step with the effort's build: there is one exactly while an
    /// open effort's plan waits for it, and it shows the plan as it is.
    pub(crate) fn sync_plan_question(&mut self, id: EffortId) {
        let Some(effort) = self.tracking.efforts.get(&id) else {
            return;
        };
        let wanted = effort
            .build
            .as_ref()
            .filter(|b| b.waits_for_go() && effort.status == EffortStatus::Open)
            .map(|b| {
                let input = json!({
                    "build": b.id.0,
                    "effort": id.0,
                    "name": effort.name,
                    "plan": b.plan,
                });
                (b.id, input)
            });
        let mut there = false;
        let mut stale = Vec::new();
        for entry in self.activity.inbox.values() {
            let InboxKind::Permission { input, .. } = &entry.item.kind else {
                continue;
            };
            if !matches!(entry.waiter, Waiter::Plan { effort, .. } if effort == id) {
                continue;
            }
            if wanted.as_ref().is_some_and(|(_, w)| w == input) {
                there = true;
            } else {
                stale.push(entry.item.id);
            }
        }
        for item in stale {
            self.resolve(item, Some("changed".into()));
        }
        if let Some((build, input)) = wanted.filter(|_| !there) {
            let kind = InboxKind::Permission {
                tool: PLAN_PERMISSION.into(),
                input,
                reason: None,
                suggestions: Vec::new(),
            };
            let waiter = Waiter::Plan { effort: id, build };
            self.raise(&AgentId(COORDINATOR.into()), kind, waiter);
        }
    }

    /// The user answered a plan: their go, or what they want changed.
    pub(crate) async fn answer_plan(&mut self, id: BuildId, answer: PermissionAnswer) {
        let Ok((effort, mut build)) = self.build(id) else {
            return self.fail(AreaError::NoBuild);
        };
        if build.stage != BuildStage::Shape {
            return self.fail("this plan has its go already");
        }
        let name = self.effort_name(effort);
        let text = match answer {
            PermissionAnswer::Deny { message } => {
                let words = message.unwrap_or_default().trim().to_owned();
                build.asked = Some(words.clone());
                format!(
                    "the user wants the plan for effort {name} changed{}. Settle it with them, \
                     then show the new plan with `efforts_propose_plan`. Nothing starts before \
                     their go.",
                    if words.is_empty() {
                        String::new()
                    } else {
                        format!(": {words}")
                    }
                )
            }
            _ => {
                build.stage = BuildStage::Build;
                build.place = 1 + self.last_place();
                if build.is_large() && build.try_first && build.branch.is_none() {
                    let slug = projects::slug(&name);
                    build.branch = Some(worktree::branch_name(&format!("build-{}-{slug}", id.0)));
                }
                format!(
                    "the user gave the go for the plan of effort {name}{}. {}{}",
                    if build.size == JobSize::MEDIUM || build.is_large() {
                        String::new()
                    } else {
                        let stages = build.stage_names().join(", ");
                        format!(", as {} work: {stages}", build.size)
                    },
                    how_to_start(&build),
                    if self.agents.areas.active().next().is_some() {
                        " Do that now, also while other work runs: Dovetail starts each job when \
                         its turn comes."
                    } else {
                        ""
                    }
                )
            }
        };
        let go = build.stage == BuildStage::Build;
        if let Err(e) = self.put_build(build).await {
            return self.fail(e);
        }
        self.build_activity(
            effort,
            if go {
                "you gave the go"
            } else {
                "you asked for another plan"
            },
        );
        self.tell_coordinator(text);
    }

    pub(super) async fn set_build_size(
        &mut self,
        id: BuildId,
        size: JobSize,
    ) -> Result<(), AreaError> {
        let (_, mut build) = self.build(id)?;
        if build.stage != BuildStage::Shape {
            return Err(AreaError::HasGo);
        }
        self.give_size(&mut build, &size)?;
        self.put_build(build).await
    }

    /// Gives a plan the stages `size` has now. They stay with it, whatever the pipeline file says
    /// later.
    fn give_size(&self, build: &mut Build, size: &JobSize) -> Result<(), AreaError> {
        if build.is_large() != (*size == JobSize::LARGE) {
            return Err(AreaError::LargeOnly);
        }
        let lands = self
            .tracking
            .project
            .repo(build.repo)
            .map_or(Landing::Main, |repo| self.landing(&repo));
        let size = self.size(size)?;
        // Each job would stay on a branch of its own, where the next one does not have it.
        if build.is_large() && lands != Landing::Main && size.try_first == Some(false) {
            return Err(AreaError::LargeApart);
        }
        build.set_size(size, lands != Landing::Main);
        Ok(())
    }

    fn size(&self, size: &JobSize) -> Result<&SizeStages, AreaError> {
        let pipeline = &self.pipeline;
        pipeline
            .size(size)
            .ok_or_else(|| AreaError::NoSize(size.to_string(), pipeline.names()))
    }

    /// The stages of work of `size` that starts without a plan.
    pub(super) fn unplanned(&self, size: &JobSize) -> Result<Vec<Stage>, AreaError> {
        let found = self.size(size)?;
        if found.planned {
            return Err(AreaError::NoPlan(size.clone()));
        }
        Ok(found.stages.clone())
    }

    // --- the queue ---

    fn last_place(&self) -> i64 {
        let efforts = self.tracking.efforts.values();
        let builds = efforts.filter_map(|e| e.build.as_ref());
        builds.map(|b| b.place).max().unwrap_or(0)
    }

    /// The builds of which nothing has begun, the next one first.
    fn build_queue(&self) -> Vec<Build> {
        let efforts = self.tracking.efforts.values();
        let mut queue: Vec<Build> = efforts
            .filter(|e| e.status == EffortStatus::Open)
            .filter_map(|e| e.build.clone())
            .filter(Build::is_queued)
            .collect();
        queue.sort_by_key(|b| (b.place, b.id));
        queue
    }

    /// The user moves a build one place in the queue.
    async fn move_build(&mut self, id: BuildId, up: bool) -> Result<(), AreaError> {
        let queue = self.build_queue();
        let at = queue.iter().position(|b| b.id == id);
        let at = at.ok_or(AreaError::NotInQueue)?;
        let other = if up { at.checked_sub(1) } else { Some(at + 1) };
        let Some(other) = other.and_then(|i| queue.get(i)) else {
            return Ok(());
        };
        let (mut moved, mut other) = (queue[at].clone(), other.clone());
        std::mem::swap(&mut moved.place, &mut other.place);
        if moved.place == other.place {
            // Builds of two projects that were merged.
            moved.place += if up { -1 } else { 1 };
        }
        self.put_build(other).await?;
        self.put_build(moved).await
    }

    /// What the coordinator is told about the build that is next.
    fn next_build(&self) -> String {
        let queue = self.build_queue();
        let Some(next) = queue.first() else {
            return String::new();
        };
        let effort = self.build(next.id).map(|(id, _)| self.effort_name(id));
        let effort = effort.unwrap_or_default();
        if self.open_job_of(next.id).is_some() {
            format!(" Next in the queue is effort {effort}; it starts by itself.")
        } else {
            format!(
                " Next in the queue is effort {effort}, which has no jobs yet. {}",
                how_to_start(next)
            )
        }
    }

    /// The first job of a build begins: it leaves the queue.
    pub(super) async fn build_starts(&mut self, job: &Job) -> Result<(), AreaError> {
        let Some((_, mut build)) = job.build.and_then(|id| self.build(id).ok()) else {
            return Ok(());
        };
        if build.started {
            return Ok(());
        }
        build.started = true;
        self.put_build(build).await
    }

    /// The build for which `area` (`None`: a helper) may start a job on `task` now, which needs the user's go;
    /// `None` when nothing is planned for the task.
    pub(super) async fn plan_for(
        &self,
        task: &Task,
        area: Option<&Area>,
    ) -> Result<Option<Build>, AreaError> {
        let effort = self.tracking.efforts.get(&task.effort);
        let build = effort
            .and_then(|e| e.build.clone())
            .filter(|b| b.does(task.id) && b.is_open());
        match build {
            None => Ok(None),
            Some(build) => match build.stage {
                BuildStage::Shape => Err(AreaError::NoGo),
                BuildStage::Build => {
                    let planned = build.jobs.iter().find(|j| j.task == task.id);
                    let planned = planned.map(|j| j.area);
                    if area.is_none() || planned != area.map(|a| a.id) {
                        let other = planned.and_then(|a| self.agents.areas.all.get(&a));
                        return Err(AreaError::OtherArea(
                            other.map_or_else(|| "another".into(), |a| a.name.clone()),
                        ));
                    }
                    match self.open_job_on(task.id) {
                        Some(job) => Err(AreaError::JobOpen(job.0, task.id.0)),
                        // Its part is done; what is left is Dovetail's to give.
                        None if build.is_large()
                            && self.part_is_done(build.id, task.id).await? =>
                        {
                            Err(AreaError::PartDone(task.id.0))
                        }
                        None => Ok(Some(build)),
                    }
                }
                _ => Err(AreaError::WithTheUser),
            },
        }
    }

    /// Whether the build's own job on `task` is done. The task's status may be from other work.
    pub(super) async fn part_is_done(
        &self,
        build: BuildId,
        task: TaskId,
    ) -> Result<bool, AreaError> {
        let jobs = self.db.jobs_of(build).await?;
        Ok(done_work(&jobs).iter().any(|(j, _)| j.task == task))
    }

    // --- where a build stands ---

    /// Puts a build where its jobs have brought it.
    pub(crate) async fn settle_build(&mut self, id: BuildId) {
        if let Err(e) = self.try_settle(id).await {
            self.fail(e);
        }
    }

    async fn try_settle(&mut self, id: BuildId) -> Result<(), AreaError> {
        let (effort, mut build) = self.build(id)?;
        if !matches!(build.stage, BuildStage::Build | BuildStage::Land) {
            return Ok(());
        }
        let jobs = self.db.jobs_of(id).await?;
        if jobs.iter().any(|(j, _)| j.state.is_open()) {
            return Ok(());
        }
        let mut done = jobs.iter().filter(|(j, _)| j.state == JobState::Done);
        let work = done_work(&jobs);
        let Some((last, run)) = work.last().copied() else {
            // Nothing is there yet: the coordinator starts it, again if need be.
            return Ok(());
        };
        let building = build.stage == BuildStage::Build;
        let is_done = |p: &PlannedJob| done.clone().any(|(j, _)| j.task == p.task);
        if building && !build.jobs.iter().all(is_done) {
            // Parts of it are missing: the coordinator starts them.
            return Ok(());
        }
        let whole = done.find(|(j, _)| j.reviews_the_whole()).map(|(j, _)| j);
        if building && whole.is_none() && build.reviews_the_whole() {
            return self.review_whole(&build, last, run).await;
        }
        let found = whole.and_then(|w| Some((w.id, w.passed.last()?)));
        let mut open_finding = None;
        if let Some((whole, found)) = found.filter(|(_, p)| p.result == StageResult::Back) {
            if building && !jobs.iter().any(|(j, _)| j.id > whole) {
                return self
                    .fix_whole(&build, last, run, &found.why, &found.page)
                    .await;
            }
            // The job that was to fix it was given up: the user has to know, until more is done.
            if !work.iter().any(|(j, _)| j.id > whole) {
                open_finding = Some(found);
            }
        }
        // What the build says is about work that is there, never about a job that was given up.
        let passed = |j: &Job| {
            let mut stages = j.passed.iter().rev();
            stages
                .find(|p| p.stage == Stage::Build && p.result == StageResult::Pass)
                .cloned()
        };
        let newest = work.iter().rev();
        let mut said: Vec<(PassedStage, &str)> = newest
            .filter_map(|(j, run)| Some((passed(j)?, run.to_try.as_str())))
            .collect();
        if build.branch.is_none() && !build.is_large() {
            said.truncate(1);
        }
        if !said.is_empty() {
            // A large build is tried as a whole, so every job of it has its say.
            let texts = said.iter().map(|(_, to_try)| *to_try);
            let texts: Vec<&str> = texts.filter(|t| !t.is_empty()).collect();
            build.to_try = texts.join("\n\n");
            let pages: Vec<String> = said
                .iter()
                .map(|(p, _)| format!("{}\n\n{}", p.why, p.page).trim().to_owned())
                .collect();
            build.built = Some(Built {
                page: pages.join("\n\n"),
                branch: build.branch.clone().or_else(|| last.branch.clone()),
                commit: last_commit(last),
            });
        }
        if let Some(found) = open_finding {
            build.to_try = format!(
                "Not fixed, from the review of the whole: {}\n\n{}",
                found.why, build.to_try
            );
            if let Some(built) = &mut build.built {
                built.page = format!(
                    "The review of the whole build found something, and the job to fix it was \
                     given up: {}\n\n{}\n\n{}",
                    found.why, found.page, built.page
                );
            }
        }
        // "Try" put after landing, where a pull request lands it: it is tried once merged.
        let lands_first = build.tried && !build.try_first && last.stages != [Stage::Land];
        let next = match build.stage {
            _ if lands_first && run.merge == Some(Merge::Waits) => BuildStage::Land,
            BuildStage::Build if build.tried => BuildStage::Try,
            BuildStage::Land if lands_first => BuildStage::Try,
            _ if run.merge == Some(Merge::Waits) => BuildStage::Land,
            _ if has_landed(&build, last, run) => return self.finish_build(effort, build).await,
            // Its landing was given up, or refused.
            _ => BuildStage::Try,
        };
        let moves = next != build.stage;
        build.stage = next;
        let to_try = build.to_try.clone();
        if self.build(id)?.1 != build {
            self.put_build(build).await?;
        }
        if moves && next == BuildStage::Try {
            // Whether it can be run may have changed since the clients were told.
            self.trying_changed();
            self.build_activity(effort, "it waits for you to try it");
            let name = self.effort_name(effort);
            self.tell_coordinator(format!(
                "the build of effort {name} waits for the user to try it: {to_try}\n\nThey answer \
                 in the window, with \"Good\" or with what to change; Dovetail does the rest.{}",
                self.next_build()
            ));
        }
        Ok(())
    }

    /// Every job of a large build is done: a fresh reviewer looks at all of it.
    async fn review_whole(
        &mut self,
        build: &Build,
        last: &Job,
        run: &JobRun,
    ) -> Result<(), AreaError> {
        let brief = format!("Review the whole build.\n\n{}", build.plan);
        let request = self.next_job(build, last, run, vec![Stage::Review], brief)?;
        self.add_job(request).await?;
        Ok(())
    }

    /// What the review of the whole found is one job more, in the area that worked last. It has a
    /// review of its own, and the whole is not reviewed again.
    async fn fix_whole(
        &mut self,
        build: &Build,
        last: &Job,
        run: &JobRun,
        why: &str,
        page: &str,
    ) -> Result<(), AreaError> {
        let brief = format!(
            "A fresh reviewer looked at the whole build and found something: {why}\n\n{page}\n\n\
             Fix what holds up, also outside your own paths, and nothing else. The plan the work \
             follows:\n\n{}",
            build.plan
        );
        let request = self.next_job(build, last, run, build.job_stages(), brief)?;
        self.add_job(request).await?;
        Ok(())
    }

    /// What the reviewer of a whole build is given.
    pub(super) async fn whole_review_prompt(&self, job: &Job) -> String {
        let Some((_, build)) = job.build.and_then(|id| self.build(id).ok()) else {
            return String::new();
        };
        let jobs = self.db.jobs_of(build.id).await.unwrap_or_else(|e| {
            tracing::warn!("reading the jobs of a build: {e}");
            Vec::new()
        });
        let mut parts = Vec::new();
        for (done, run) in jobs {
            if done.state != JobState::Done || done.reviews_the_whole() {
                continue;
            }
            let title = self.task(done.task).await.map(|t| t.title);
            parts.push(prompts::Part {
                commit: last_commit(&done),
                job: done,
                title: title.unwrap_or_default(),
                base: run.base,
            });
        }
        let onto = build.branch.as_deref();
        prompts::review_whole(self.prompts(), job, &build.plan, &parts, onto)
    }

    /// A build is done, and so are its task and, with nothing else open in it, its effort.
    async fn finish_build(&mut self, id: EffortId, mut build: Build) -> Result<(), AreaError> {
        build.stage = BuildStage::Done;
        // Also those of an earlier plan of it.
        let jobs = self.db.jobs_of(build.id).await?;
        let done = jobs.iter().filter(|(j, _)| j.state == JobState::Done);
        let mut tasks: BTreeSet<TaskId> = done.map(|(j, _)| j.task).collect();
        tasks.extend(build.jobs.iter().map(|j| j.task));
        self.put_build(build).await?;
        for task in &tasks {
            self.finish_task(*task).await;
        }
        let open = self.db.load_tasks().await?;
        let open = open.iter().any(|t| t.effort == id && is_open(t));
        let met = self.tracking.efforts.get(&id).is_some_and(|e| {
            e.status == EffortStatus::Open
                && e.criteria.iter().all(|c| c.state == CriterionState::Met)
        });
        let closes = !open && met;
        if closes {
            let patch = vec![EffortChange::Status(EffortStatus::Closed)];
            let effort = self.db.update_effort(id, patch).await?;
            self.effort_upserted(effort);
        } else if let Some(effort) = self.tracking.efforts.get(&id).cloned() {
            self.offer_close_when_all_met(&effort);
        }
        self.build_activity(id, "its build is finished");
        let name = self.effort_name(id);
        self.tell_coordinator(format!(
            "the build of effort {name} is finished, and {} done.{}{}{}",
            match &tasks
                .iter()
                .map(|t| format!("#{}", t.0))
                .collect::<Vec<_>>()[..]
            {
                [task] => format!("task {task} is"),
                tasks => format!("tasks {} are", tasks.join(", ")),
            },
            if closes {
                " Nothing else was open in the effort, so it is closed."
            } else {
                ""
            },
            self.product_reminder(),
            self.next_build()
        ));
        Ok(())
    }

    /// Work on a task is finished and landed.
    pub(super) async fn finish_task(&mut self, id: TaskId) {
        // Another area may still be at its part of it.
        if self.open_job_on(id).is_none() && self.task(id).await.is_some_and(|t| is_open(&t)) {
            self.update_task(id, vec![TaskChange::Status(TaskStatus::Done)])
                .await;
        }
    }

    pub(crate) fn open_build_on(&self, task: TaskId) -> Option<Build> {
        let mut builds = self
            .tracking
            .efforts
            .values()
            .filter_map(|e| e.build.as_ref());
        builds.find(|b| b.does(task) && b.is_open()).cloned()
    }

    /// Whether the user may call `task` done themselves: planned work that is being done, or that
    /// is there, waits for their "good" instead.
    pub(crate) fn may_finish(&self, task: TaskId) -> Result<(), AreaError> {
        match self.open_build_on(task) {
            Some(build)
                if self.open_job_of(build.id).is_some()
                    || build.is_large()
                    || matches!(build.stage, BuildStage::Try | BuildStage::Land) =>
            {
                Err(AreaError::PlannedWork(task.0))
            }
            _ => Ok(()),
        }
    }

    /// The user calls `task` done: a plan nobody works on ends with it.
    pub(crate) async fn finish_by_hand(&mut self, task: TaskId) -> Result<(), AreaError> {
        self.may_finish(task)?;
        self.give_up_build(task).await;
        Ok(())
    }

    /// Nothing more comes of `task`: its build goes on without it, or ends with its last task.
    pub(crate) async fn give_up_build(&mut self, task: TaskId) {
        let Some(mut build) = self.open_build_on(task) else {
            return;
        };
        if build.is_large() {
            build.jobs.retain(|j| j.task != task);
            if let Err(e) = self.put_build(build).await {
                self.fail(e);
            }
            return;
        }
        self.stop_trying_build(build.id);
        build.stage = BuildStage::Done;
        let id = build.id;
        let done = match self.forget_unmerged(id, Merge::Closed).await {
            Ok(()) => self.put_build(build).await,
            Err(e) => Err(e),
        };
        if let Err(e) = done {
            return self.fail(e);
        }
        // Also the review of the whole, whichever task that is on.
        while let Some(job) = self.open_job_of(id) {
            if let Err(e) = self.drop_job(job, "dropped: its build was given up").await {
                return self.fail(e);
            }
        }
        let mut efforts = self.tracking.efforts.values();
        let effort = efforts.find(|e| e.build.as_ref().is_some_and(|b| b.id == id));
        if let Some(effort) = effort.cloned() {
            self.offer_close_when_all_met(&effort);
        }
    }

    // --- the user tried it ---

    /// The user's "good".
    pub(super) async fn good(&mut self, id: BuildId) -> Result<(), AreaError> {
        let (effort, mut build) = self.build(id)?;
        match build.stage {
            BuildStage::Try => {}
            BuildStage::Land if self.open_job_of(id).is_none() => {
                // They say it has landed.
                self.forget_unmerged(id, None).await?;
                return self.finish_build(effort, build).await;
            }
            _ => return Err(AreaError::NotToTry(self.effort_name(effort))),
        }
        let (last, run) = self.last_done_job(id).await?;
        self.stop_trying_build(id);
        if has_landed(&build, &last, &run) {
            return self.finish_build(effort, build).await;
        }
        // The pull request of a large build is about all of it.
        let mut brief = match &build.branch {
            Some(_) => build.plan.clone(),
            None => last.brief.clone(),
        };
        let jobs = self.db.jobs_of(id).await?;
        let stopped = jobs.iter().rfind(|(j, _)| {
            j.id > last.id && j.stages == [Stage::Land] && j.state == JobState::Dropped
        });
        if let Some(branch) = stopped.and_then(|(j, _)| j.branch.as_deref()) {
            brief.push_str(&format!(
                "\n\nAn earlier landing of this work was stopped, on branch `{branch}`. If it left \
                 an open pull request from another branch than yours, close that one."
            ));
        }
        let request = self.next_job(&build, &last, &run, vec![Stage::Land], brief)?;
        // The stage first: cut off in between, the build comes back to be tried.
        build.stage = BuildStage::Land;
        self.put_build(build).await?;
        self.add_job(request).await?;
        self.build_activity(effort, "you said it is good; it lands");
        Ok(())
    }

    /// The user wants something changed: one job in the area that did the work.
    pub(super) async fn change_build(&mut self, id: BuildId, words: &str) -> Result<(), AreaError> {
        let words = words.trim();
        let (effort, mut build) = self.build(id)?;
        if build.stage != BuildStage::Try {
            return Err(AreaError::NotToTry(self.effort_name(effort)));
        }
        if words.is_empty() {
            return Err(AreaError::NoWords);
        }
        let (last, run) = self.last_done_job(id).await?;
        let stages = build.job_stages();
        let brief = format!(
            "The user tried what was built and wants a change. In their words:\n\n{words}\n\nDo \
             that and nothing else. The plan the work follows:\n\n{}",
            build.plan
        );
        let request = self.next_job(&build, &last, &run, stages, brief)?;
        self.stop_trying_build(id);
        build.stage = BuildStage::Build;
        self.put_build(build).await?;
        let text = self.add_job(request).await?;
        self.build_activity(effort, "you asked for a change");
        self.tell_coordinator(format!(
            "the user tried the build of effort {} and wants a change: {words}\n\nDovetail gave \
             it to the area. {text}",
            self.effort_name(effort)
        ));
        Ok(())
    }

    /// A job that follows `last` in the same area, or in one of the plan's when that is closed. Work that has not landed goes on where it is.
    fn next_job(
        &self,
        build: &Build,
        last: &Job,
        run: &JobRun,
        stages: Vec<Stage>,
        brief: String,
    ) -> Result<JobRequest, AreaError> {
        let all = &self.agents.areas.all;
        let planned = build.jobs.iter().rev();
        let area = all
            .get(&last.area)
            .or_else(|| planned.clone().find_map(|j| all.get(&j.area)))
            .ok_or(AreaError::Gone)?;
        // The task of the last job may have left the plan.
        let mut tasks = planned.map(|j| j.task);
        let task = match tasks.next() {
            Some(task) if !build.does(last.task) => task,
            _ => last.task,
        };
        let goes_on = match &build.branch {
            // Every job starts from the build's branch; the last one is that branch.
            Some(branch) if stages == [Stage::Land] => Some(branch.clone()),
            Some(_) => None,
            None if has_landed(build, last, run) => None,
            None => last.branch.clone(),
        };
        Ok(JobRequest {
            area: Some(area.id),
            name: area.name.clone(),
            task,
            build: Some(build.id),
            brief,
            stages,
            goes_on: goes_on.zip(last_commit(last)),
            repo: run.repo,
            model: run.model.clone(),
            driver: run.driver,
        })
    }

    // --- pull requests ---

    /// Nobody waits any more for the pull requests of a build; `was` is what became of them.
    async fn forget_unmerged(
        &mut self,
        id: BuildId,
        was: impl Into<Option<Merge>>,
    ) -> Result<(), AreaError> {
        let was = was.into();
        let of = |u: &Unmerged| u.build == Some(id);
        let jobs: Vec<JobId> = self
            .agents
            .areas
            .unmerged
            .iter()
            .filter(|u| of(u))
            .map(|u| u.job)
            .collect();
        for job in jobs {
            self.db.set_merge(job, was).await?;
        }
        self.agents.areas.unmerged.retain(|u| !of(u));
        Ok(())
    }

    /// Looks whether the pull requests of finished jobs were merged. `now`: also when that was
    /// looked at a moment ago.
    pub(crate) fn look_for_merges(&mut self, now: bool) {
        self.look_at_recipe();
        let areas = &mut self.agents.areas;
        let recent = areas
            .merges_seen
            .is_some_and(|at| at.elapsed() < LOOK_AGAIN);
        if areas.unmerged.is_empty() || (recent && !now) {
            return;
        }
        areas.merges_seen = Some(Instant::now());
        let gh = self.options.gh.clone();
        let gh = gh.unwrap_or_else(|| PathBuf::from("gh"));
        let looks: Vec<_> = self
            .agents
            .areas
            .unmerged
            .iter()
            .filter_map(|u| {
                let repo = self.tracking.project.repo(u.repo)?;
                Some((u.job, u.branch.clone(), repo.path))
            })
            .collect();
        let (paths, inputs) = (self.paths.clone(), self.inputs.clone());
        tokio::spawn(async move {
            for (job, branch, repo) in looks {
                let context = Context {
                    paths: paths.clone(),
                    repo,
                    gh: gh.clone(),
                    ssh_command: None,
                };
                let pr = context.pr(&branch).await;
                let _ = inputs.send(Input::MergeSeen { job, pr });
            }
        });
    }

    pub(crate) async fn on_merge_seen(&mut self, job: JobId, pr: PrLookup) {
        let PrLookup::Found(pr) = pr else { return };
        if pr.state == PrState::Open {
            return;
        }
        let areas = &mut self.agents.areas;
        let Some(at) = areas.unmerged.iter().position(|u| u.job == job) else {
            return;
        };
        let was = areas.unmerged.remove(at);
        let merged = pr.state == PrState::Merged;
        let became = (!merged).then_some(Merge::Closed);
        if let Err(e) = self.db.set_merge(job, became).await {
            return self.fail(e);
        }
        if !merged {
            self.tell_coordinator(format!(
                "pull request {} of job {} on task #{} was closed without a merge: {}",
                pr.number, job.0, was.task.0, pr.url
            ));
        }
        match was.build {
            // Closed, it is the user's again.
            Some(build) => self.settle_build(build).await,
            None if merged => {
                self.finish_task(was.task).await;
                let remind = self.product_reminder();
                if !remind.is_empty() {
                    self.tell_coordinator(format!(
                        "pull request {} of job {} on task #{} is merged.{remind}",
                        pr.number, job.0, was.task.0
                    ));
                }
            }
            None => {}
        }
    }

    // --- at the start ---

    /// Puts every build where it belongs after a restart, and asks again for the go of plans.
    pub(crate) async fn settle_builds(&mut self) {
        self.clear_stale_try();
        match self.db.unmerged_jobs().await {
            Ok(jobs) => {
                let jobs = jobs.iter().filter_map(|(j, run)| Unmerged::new(j, run));
                self.agents.areas.unmerged = jobs.collect();
            }
            Err(e) => tracing::warn!("reading the jobs with a pull request: {e}"),
        }
        let efforts: Vec<(EffortId, Option<BuildId>)> = self
            .tracking
            .efforts
            .values()
            .map(|e| (e.id, e.build.as_ref().map(|b| b.id)))
            .collect();
        for (effort, build) in efforts {
            self.sync_plan_question(effort);
            if let Some(build) = build {
                self.settle_build(build).await;
            }
        }
        self.look_for_merges(true);
    }

    /// The build an area's job is part of, if the user tries it when it is done.
    pub(super) fn tried_build_of(&self, job: &Job) -> Option<Build> {
        let (_, build) = self.build(job.build?).ok()?;
        build.tried.then_some(build)
    }

    /// Whether `job` goes on in the chat its area has: one chat lasts for one build.
    pub(super) fn keeps_chat(&self, job: &Job, run: &JobRun) -> bool {
        let area = self.agents.areas.all.get(&job.area);
        let before = area.and_then(|a| a.jobs.iter().rfind(|j| !j.state.is_open()));
        let row = self.agents.rows.get(&area_agent(job.area));
        job.build.is_some()
            && before.is_some_and(|b| b.build == job.build)
            && row.is_some_and(|r| {
                r.transcript_path.is_some()
                    && r.repo == run.repo
                    && r.agent.context_pct.is_none_or(|used| used < FULL_CHAT)
            })
    }
}

/// How the coordinator gives the jobs of a build that has its go.
fn how_to_start(build: &Build) -> String {
    let tasks: Vec<String> = build
        .jobs
        .iter()
        .map(|j| format!("#{}", j.task.0))
        .collect();
    match &tasks[..] {
        [task] => {
            format!("Start it with `areas_start_job` on task {task}; it needs no other approval.")
        }
        _ => format!(
            "Give all its jobs with `areas_start_job`, one for each of the tasks {}; they need no \
             other approval, and one that depends on another waits for it.",
            tasks.join(", ")
        ),
    }
}

/// A chat this full, in percent, does not take another job.
const FULL_CHAT: u8 = 60;
