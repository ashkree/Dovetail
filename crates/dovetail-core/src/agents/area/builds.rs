//! Builds (ADR 0040): an effort's planned work, from the plan over the user's go to their "good".
//!
//! Only the user moves a build out of [`BuildStage::Shape`] and [`BuildStage::Try`]. The rest
//! follows from its jobs, read back from the database by [`Core::settle_build`]: after a job ends,
//! after one is given up, and at the start, so a build cut off between two steps comes right.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::{InboxKind, PLAN_PERMISSION, PermissionAnswer};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::area::{
    Area, AreaId, Job, JobId, JobSize, JobState, Stage, StageResult, area_agent,
};
use dovetail_api::code::worktree::{PrLookup, PrState};
use dovetail_api::effort::{
    Build, BuildId, BuildStage, Built, CriterionState, EffortChange, EffortCommand, EffortId,
    EffortStatus, PLAN_MAX, UNSORTED_EFFORT,
};
use dovetail_api::project::RepoId;
use dovetail_api::task::{Task, TaskChange, TaskId, TaskStatus};
use dovetail_tools::Role;
use dovetail_tools::SocketResponseBody;
use dovetail_tools::effort::ProposePlan;
use serde_json::json;

use super::trying::last_commit;
use super::{AreaError, JobRequest, JobRun, Merge};
use crate::activity::inbox::Waiter;
use crate::code::worktree_info::Context;
use crate::engine::{COORDINATOR, Core, Input};
use crate::mcp::tools::{error, ok};
use crate::projects::{self, Repo};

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

/// Whether the work of a finished job is where the project's work belongs.
fn has_landed(job: &Job, run: &JobRun) -> bool {
    job.stages.contains(&Stage::Land) && run.merge.is_none()
}

fn is_open(task: &Task) -> bool {
    !matches!(task.status, TaskStatus::Done | TaskStatus::Archived)
}

impl Core {
    pub(crate) async fn handle_build_command(&mut self, command: EffortCommand) {
        let done = match command {
            EffortCommand::SetBuildSize { build, size } => self.set_build_size(build, size).await,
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
                build.is_some_and(|b| b.area == area && b.stage != BuildStage::Done)
            })
            .map(|e| e.name.clone())
    }

    /// The last finished job of a build.
    pub(super) async fn last_done_job(&self, id: BuildId) -> Result<(Job, JobRun), AreaError> {
        let mut jobs = self.db.jobs_of(id).await?;
        let at = jobs.iter().rposition(|(j, _)| j.state == JobState::Done);
        at.map(|at| jobs.swap_remove(at)).ok_or(AreaError::NoWork)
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
            again = before.stage == BuildStage::Build && before.task == propose.task;
            if !again {
                return Err(AreaError::BuildUnderWay(name));
            }
        }
        let task = self.task(propose.task).await;
        let Some(task) = task.filter(|t| t.effort == id && is_open(t)) else {
            return Err(AreaError::NotItsTask(propose.task.0, name));
        };
        if let Some(job) = self.open_job_on(task.id) {
            return Err(AreaError::SmallJobOpen(job.0, task.id.0));
        }
        let area = self.agents.areas.named(&propose.area)?.clone();
        let repo = self.job_repo(&area, propose.repo.as_deref())?;
        let text = propose.plan.trim().to_owned();
        let length = text.chars().count();
        if length > PLAN_MAX {
            return Err(AreaError::LongPlan(length));
        }
        let build = Build {
            id: before.as_ref().map_or(BuildId(0), |b| b.id),
            task: task.id,
            area: area.id,
            // The user's choice outlives a new plan, unless the work turned out bigger.
            size: before
                .as_ref()
                .filter(|_| !again)
                .map_or(JobSize::Medium, |b| b.size),
            try_first: self.landing(&repo) != Landing::Main,
            repo: Some(repo.id).filter(|r| r.0 > 0),
            plan: text,
            stage: BuildStage::Shape,
            to_try: String::new(),
            built: None,
            asked: None,
        };
        let effort = match before {
            Some(_) => self.db.save_build(build).await?,
            None => self.db.insert_build(id, build).await?,
        };
        self.effort_upserted(effort);
        self.build_activity(id, "a plan waits for your go");
        Ok(format!(
            "The plan for effort {name} waits for the user's go; the answer arrives as a message."
        ))
    }

    fn open_job_on(&self, task: TaskId) -> Option<JobId> {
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
        let task = build.task.0;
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
                format!(
                    "the user gave the go for the plan of effort {name}{}. Start it now with \
                     `areas_start_job` on task #{task}; it needs no other approval.",
                    if build.is_tried() {
                        ""
                    } else {
                        ", and made it small: it is not reviewed"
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
        build.size = size;
        self.put_build(build).await
    }

    /// Whether `area` may start a job of `size` on `task` now, and for which build: planned work
    /// needs the user's go, and only small work goes without a plan.
    pub(super) fn may_start(
        &self,
        task: &Task,
        size: JobSize,
        area: &Area,
    ) -> Result<Option<Build>, AreaError> {
        let effort = self.tracking.efforts.get(&task.effort);
        let build = effort
            .and_then(|e| e.build.clone())
            .filter(|b| b.task == task.id && b.stage != BuildStage::Done);
        match build {
            None if size == JobSize::Small => Ok(None),
            None => Err(AreaError::NoPlan),
            Some(build) => match build.stage {
                BuildStage::Shape => Err(AreaError::NoGo),
                BuildStage::Build if build.area == area.id => match self.open_job_on(task.id) {
                    Some(job) => Err(AreaError::JobOpen(job.0, task.id.0)),
                    None => Ok(Some(build)),
                },
                BuildStage::Build => {
                    let planned = self.agents.areas.all.get(&build.area);
                    Err(AreaError::OtherArea(
                        planned.map_or_else(|| "another".into(), |a| a.name.clone()),
                    ))
                }
                _ => Err(AreaError::WithTheUser),
            },
        }
    }

    // --- where a build stands ---

    /// Puts a build where its jobs have brought it.
    pub(super) async fn settle_build(&mut self, id: BuildId) {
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
        let Some((last, run)) = jobs.iter().rfind(|(j, _)| j.state == JobState::Done) else {
            // Nothing is there yet: the coordinator starts it, again if need be.
            return Ok(());
        };
        // What the build says is about work that is there, never about a job that was given up.
        let passed = |j: &Job| {
            let mut stages = j.passed.iter().rev();
            stages
                .find(|p| p.stage == Stage::Build && p.result == StageResult::Pass)
                .cloned()
        };
        let mut done = jobs.iter().rev().filter(|(j, _)| j.state == JobState::Done);
        if let Some((work, said)) = done.find_map(|(j, run)| Some((passed(j)?, &run.to_try))) {
            build.to_try.clone_from(said);
            build.built = Some(Built {
                page: format!("{}\n\n{}", work.why, work.page).trim().to_owned(),
                branch: last.branch.clone(),
                commit: last_commit(last),
            });
        }
        let next = match build.stage {
            BuildStage::Build if build.is_tried() => BuildStage::Try,
            _ if run.merge == Some(Merge::Waits) => BuildStage::Land,
            _ if has_landed(last, run) => return self.finish_build(effort, build).await,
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
                 in the window, with \"Good\" or with what to change; Dovetail does the rest."
            ));
        }
        Ok(())
    }

    /// A build is done, and so are its task and, with nothing else open in it, its effort.
    async fn finish_build(&mut self, id: EffortId, mut build: Build) -> Result<(), AreaError> {
        build.stage = BuildStage::Done;
        let task = build.task;
        self.put_build(build).await?;
        self.finish_task(task).await;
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
            "the build of effort {name} is finished, and task #{} is done.{}",
            task.0,
            if closes {
                " Nothing else was open in the effort, so it is closed."
            } else {
                ""
            }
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

    fn open_build_on(&self, task: TaskId) -> Option<Build> {
        let mut builds = self
            .tracking
            .efforts
            .values()
            .filter_map(|e| e.build.as_ref());
        builds.find(|b| b.task == task && b.is_open()).cloned()
    }

    /// Whether the user may call `task` done themselves: planned work that is being done, or that
    /// is there, waits for their "good" instead.
    pub(crate) fn may_finish(&self, task: TaskId) -> Result<(), AreaError> {
        match self.open_build_on(task) {
            Some(build)
                if self.open_job_on(task).is_some()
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

    /// Nothing more comes of the build on `task`.
    pub(crate) async fn give_up_build(&mut self, task: TaskId) {
        let Some(mut build) = self.open_build_on(task) else {
            return;
        };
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
            BuildStage::Land if self.open_job_on(build.task).is_none() => {
                // They say it has landed.
                self.forget_unmerged(id, None).await?;
                return self.finish_build(effort, build).await;
            }
            _ => return Err(AreaError::NotToTry(self.effort_name(effort))),
        }
        let (last, run) = self.last_done_job(id).await?;
        self.stop_trying_build(id);
        if has_landed(&last, &run) {
            return self.finish_build(effort, build).await;
        }
        let mut brief = last.brief.clone();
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
        let stages = JobSize::Medium.stages(build.try_first);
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

    /// A job that follows `last` in the same area. Work that has not landed goes on where it is.
    fn next_job(
        &self,
        build: &Build,
        last: &Job,
        run: &JobRun,
        stages: Vec<Stage>,
        brief: String,
    ) -> Result<JobRequest, AreaError> {
        let area = self
            .agents
            .areas
            .all
            .get(&last.area)
            .ok_or(AreaError::Gone)?;
        let landed = has_landed(last, run);
        let goes_on = last.branch.clone().zip(last_commit(last));
        Ok(JobRequest {
            area: area.id,
            name: area.name.clone(),
            task: build.task,
            build: Some(build.id),
            brief,
            stages,
            goes_on: goes_on.filter(|_| !landed),
            repo: run.repo,
            model: run.model.clone(),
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
            None if merged => self.finish_task(was.task).await,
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
        build.is_tried().then_some(build)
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

/// A chat this full, in percent, does not take another job.
const FULL_CHAT: u8 = 60;
