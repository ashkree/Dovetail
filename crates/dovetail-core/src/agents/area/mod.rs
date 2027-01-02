//! Areas: the project's lasting workers (ADR 0038), and the jobs they do through the stages
//! build, review and land (ADR 0040). A helper is an area that is made for one job
//! ([`Area::helper`]).
//!
//! This file has the records: what the coordinator's `areas_*` tools and the user's commands
//! change. [`builds`] has planned work, [`trying`] what the user tries. [`run`] moves a job from
//! stage to stage, and [`pool`] says whose turn it is and which code copy it gets.

mod builds;
mod db;
mod helpers;
mod pool;
mod prompts;
mod run;
mod trying;

pub(crate) use prompts::{ideate, shape};
pub(crate) use run::StageCheck;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use dovetail_api::Event;
use dovetail_api::activity::inbox::{InboxKind, START_JOB_PERMISSION};
use dovetail_api::agents::agent::{AgentId, PermissionMode};
use dovetail_api::area::{
    Area, AreaCommand, AreaEvent, AreaId, AreaPath, Job, JobId, JobSize, JobState, MAX_AREAS,
    NOTES_MAX, Stage, area_agent, stage_names,
};
use dovetail_api::effort::{BuildId, MAX_PLANNED_JOBS, PLAN_MAX};
use dovetail_api::model::DriverKind;
use dovetail_api::project::RepoId;
use dovetail_api::task::TaskId;
use dovetail_tools::SocketResponseBody;
use dovetail_tools::area::{
    AreaTool, CloseArea, CreateArea, DecideJob, JobDecision, StartJob, UpdateArea,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::PickError;
use crate::activity::inbox::Waiter;
use crate::engine::{COORDINATOR, Core};
use crate::mcp::tools::{error, ok};
use crate::projects::Repo;
use crate::storage::{DbError, ModelChoice, now_ms};

/// How many colours areas have.
const COLOURS: u8 = 6;

/// Why something about an area or a job was refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AreaError {
    #[error(
        "this project has {MAX_AREAS} areas already, the most it can have: {0}. Reuse one, or \
         close or merge one first"
    )]
    TooMany(String),
    #[error("the name {0:?} is taken")]
    Taken(String),
    #[error("an area's name needs a letter or a digit")]
    BadName,
    #[error("there is no area {0:?}; the areas are: {1}")]
    NoArea(String, String),
    #[error("effort {1:?} has a build with {0} that is not finished")]
    HasBuild(String, String),
    #[error("name an effort: small tasks may be Unsorted, planned work may not")]
    NoEffort,
    #[error("effort {0} is closed: propose reopening it first")]
    ClosedEffort(String),
    #[error("effort {0} has a build under way; the next one is planned when it is finished")]
    BuildUnderWay(String),
    #[error("task #{0} is no open task of effort {1}")]
    NotItsTask(i64, String),
    #[error("job {0} is on task #{1} already: give it up with `areas_decide_job` first")]
    SmallJobOpen(i64, i64),
    #[error("job {0} is on task #{1} already")]
    JobOpen(i64, i64),
    #[error("plans are the coordinator's: send it a message with what you would plan")]
    NotYourPlan,
    #[error(
        "task #{0} has planned work that is not finished: say \"Good\" to it once it is built, or \
         archive the task to give the work up"
    )]
    PlannedWork(i64),
    #[error("task #{0} is in the plan twice: a task has one job")]
    TaskTwice(i64),
    #[error("task #{0} cannot come after task #{1}, which has no job in this plan")]
    AfterOther(i64, i64),
    #[error("the jobs wait for each other in a circle: none of them could start")]
    Circle,
    #[error("the plan has {0} jobs; at most {MAX_PLANNED_JOBS}")]
    ManyJobs(usize),
    #[error("the jobs of a build work in one repo: plan the other repo's part as its own build")]
    TwoRepos,
    #[error("a build with several jobs is always large, and one with a single job never is")]
    LargeOnly,
    #[error(
        "the project's pipeline file has `try` after `land` for `large`, but the project does not \
         land on its default branch, so its jobs would not have each other's work. Tell the user: \
         put `try` before `land` there"
    )]
    LargeApart,
    #[error("there is no size {0:?}; the sizes are: {1}")]
    NoSize(String, String),
    #[error("the job on task #{0} is done; Dovetail does the rest of the build")]
    PartDone(i64),
    #[error("that build is not in the queue any more")]
    NotInQueue,
    #[error(
        "job {0} reviews the whole build, which is never left out: let it go on, or archive the \
         tasks to give the build up"
    )]
    WholeReview(i64),
    #[error("the plan has {0} characters; at most {PLAN_MAX}, one page")]
    LongPlan(usize),
    #[error(
        "{0} work needs a plan with the user's go: put the task in an effort and call \
         `efforts_propose_plan`"
    )]
    NoPlan(JobSize),
    #[error("its plan has no go from the user yet")]
    NoGo,
    #[error("it has a plan with the user's go by now: call `areas_start_job` again")]
    PlannedSince,
    #[error("its plan has the go already")]
    HasGo,
    #[error("its plan gives it to {0}")]
    OtherArea(String),
    #[error("areas run on Claude Code: leave `driver` out, or `area` to have a helper made")]
    AreaDriver,
    #[error("name a `model` for a helper on {}", .0.as_str())]
    DriverModel(DriverKind),
    #[error("there is no {} here", .0.as_str())]
    NoDriver(DriverKind),
    #[error("its build is with the user now: they say \"Good\" or what to change")]
    WithTheUser,
    #[error("there is no such build any more")]
    NoBuild,
    #[error("the build has no finished work")]
    NoWork,
    #[error("effort {0} has nothing to try right now")]
    NotToTry(String),
    #[error("say what to change")]
    NoWords,
    #[error("its repo is not in the project any more")]
    NoRepo,
    #[error("the project's recipe has no `try` command")]
    NothingToRun,
    #[error("this area is gone")]
    Gone,
    #[error("the notes have {0} characters; at most {NOTES_MAX}, one page")]
    LongNotes(usize),
    #[error("{0} still has a job: wait for it, or stop it first")]
    HasJob(String),
    #[error("{0} changed its notes meanwhile: yours were not kept, look at them again")]
    NotesMoved(String),
    #[error("an area cannot be merged into itself")]
    IntoItself,
    #[error("there is no task #{0}; create it first with `tasks_create`")]
    NoTask(i64),
    #[error("the area's paths are in several repos: name one with `repo`")]
    SeveralRepos,
    #[error("there is no job {0} that is not finished")]
    NoJob(i64),
    #[error("job {0} has not stopped: there is nothing to answer")]
    NotStopped(i64),
    #[error(transparent)]
    Repo(#[from] PickError),
    #[error(transparent)]
    Db(#[from] DbError),
}

/// How an unfinished job runs: the parts of its record no client needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobRun {
    /// The repo it works in; `None` in a folder that is not a stored repo.
    pub(crate) repo: Option<RepoId>,
    pub(crate) model: ModelChoice,
    /// The commit its work starts after, once the code copy was made ready.
    pub(crate) base: Option<String>,
    /// The commit it goes on from, when an earlier job of its build left work that has not landed.
    pub(crate) from: Option<String>,
    /// It is done, but its pull request was not merged.
    pub(crate) merge: Option<Merge>,
    /// The code copy its area has was made ready for it.
    pub(crate) placed: bool,
    /// What its area says the user should open and look for. The build gets it with the work.
    pub(crate) to_try: String,
    /// What the session of its stage has to be told and was not yet.
    pub(crate) pending: Option<String>,
    /// The session ended a turn without ending its stage and was reminded. Not stored.
    pub(crate) nudged: bool,
    /// What its worker runs on. An area's is always Claude Code.
    pub(crate) driver: DriverKind,
}

/// What became of a pull request that was not merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Merge {
    /// It waits for somebody to merge it.
    Waits,
    /// It was closed.
    Closed,
}

/// The project's areas.
#[derive(Default)]
pub(crate) struct Areas {
    /// The open areas.
    pub(crate) all: BTreeMap<AreaId, Area>,
    /// The unfinished jobs.
    pub(crate) runs: BTreeMap<JobId, JobRun>,
    /// The areas whose code copy is being made ready, checked or handed back.
    pub(crate) busy: BTreeSet<AreaId>,
    /// The areas that wait for an answer while another job needs their code copy.
    giving: BTreeMap<AreaId, pool::Giving>,
    /// What the user tries now.
    trying: Option<trying::Try>,
    /// The code copies that were found to hold unsaved work of an earlier job.
    unsaved: BTreeSet<PathBuf>,
    /// The code copy that is being made ready to try something in.
    showing: Option<PathBuf>,
    /// Counts what was tried.
    last_try: u64,
    /// Whether the clients know the recipe has something to try.
    can_try: bool,
    /// The finished jobs whose pull request nobody merged yet.
    unmerged: Vec<builds::Unmerged>,
    /// When their pull requests were last looked at.
    merges_seen: Option<std::time::Instant>,
}

/// A job somebody asked for, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobRequest {
    /// `None`: a helper is made for it.
    pub(crate) area: Option<AreaId>,
    pub(crate) name: String,
    pub(crate) task: TaskId,
    pub(crate) build: Option<BuildId>,
    pub(crate) brief: String,
    pub(crate) stages: Vec<Stage>,
    /// The branch it goes on with, and the commit that is on it.
    pub(crate) goes_on: Option<(String, String)>,
    pub(crate) repo: Option<RepoId>,
    pub(crate) model: ModelChoice,
    pub(crate) driver: DriverKind,
}

impl Areas {
    /// The lasting areas: all but the helpers.
    fn lasting(&self) -> impl Iterator<Item = &Area> {
        self.all.values().filter(|a| !a.helper)
    }

    fn names(&self) -> String {
        let names: Vec<&str> = self.lasting().map(|a| a.name.as_str()).collect();
        if names.is_empty() {
            return "none yet".into();
        }
        names.join(", ")
    }

    fn named(&self, name: &str) -> Result<&Area, AreaError> {
        let name = name.trim();
        self.lasting()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| AreaError::NoArea(name.to_owned(), self.names()))
    }

    pub(crate) fn job(&self, id: JobId) -> Option<&Job> {
        self.all.values().flat_map(|a| &a.jobs).find(|j| j.id == id)
    }

    /// The jobs that are under way, running or waiting for an answer: one for each area at most.
    pub(crate) fn active(&self) -> impl Iterator<Item = &Job> {
        self.all.values().filter_map(Area::active_job)
    }

    /// The area whose session `agent` is.
    pub(crate) fn of_agent(&self, agent: &AgentId) -> Option<&Area> {
        self.all.values().find(|a| area_agent(a.id) == *agent)
    }
}

fn check_notes(notes: &str) -> Result<(), AreaError> {
    let length = notes.chars().count();
    if length > NOTES_MAX {
        return Err(AreaError::LongNotes(length));
    }
    Ok(())
}

fn denied(e: AreaError) -> SocketResponseBody {
    error(format!("denied: {e}"))
}

impl Core {
    pub(crate) async fn load_areas(&mut self) -> Result<(), DbError> {
        let (areas, runs) = self.db.load_areas().await?;
        self.agents.areas.all = areas.into_iter().map(|a| (a.id, a)).collect();
        self.agents.areas.runs = runs;
        Ok(())
    }

    /// Tells the clients how an area is now.
    pub(super) fn area_changed(&mut self, id: AreaId) {
        if let Some(area) = self.agents.areas.all.get(&id).cloned() {
            self.emit(Event::Area(AreaEvent::Upserted(area)));
        }
    }

    pub(crate) async fn handle_area_command(&mut self, command: AreaCommand) {
        let done = match command {
            AreaCommand::SetNotes { area, notes, from } => self.set_notes(area, notes, &from).await,
            AreaCommand::StopJob { job } => self.give_up_job(job, "stopped by the user").await,
            AreaCommand::StartHelper {
                task,
                name,
                brief,
                repo,
            } => self.start_helper(task, &name, brief, repo).await,
            AreaCommand::Close { area } => self.close_area(area, None).await,
        };
        if let Err(e) = done {
            self.fail(e);
        }
    }

    pub(crate) async fn handle_area_tool(
        &mut self,
        agent: &AgentId,
        tool: AreaTool,
    ) -> SocketResponseBody {
        let answer = match tool {
            AreaTool::List(_) => Ok(self.list_areas()),
            AreaTool::Create(create) => self.create_area(create).await,
            AreaTool::Update(update) => self.update_area(update).await,
            AreaTool::Close(close) => self.close_area_tool(close).await,
            AreaTool::StartJob(start) => self.start_job_tool(agent, start).await,
            AreaTool::DecideJob(decide) => self.decide_job(decide).await,
        };
        match answer {
            Ok(text) => ok(text),
            Err(e) => denied(e),
        }
    }

    fn list_areas(&self) -> String {
        let areas = &self.agents.areas;
        let sizes = self.pipeline.sizes.iter();
        let sizes: Vec<_> = sizes
            .map(|s| json!({"size": s.size, "stages": s.names(s.try_first == Some(true))}))
            .collect();
        let jobs = |a: &Area| -> Vec<_> {
            let jobs = a.jobs.iter().map(|j| {
                json!({
                    "job": j.id.0,
                    "task": j.task.0,
                    "state": j.state,
                    "stage": j.stage.as_ref().map(Stage::name),
                    "branch": j.branch,
                    "summary": j.summary,
                })
            });
            jobs.collect()
        };
        let list: Vec<_> = areas
            .lasting()
            .map(|a| {
                json!({
                    "name": a.name,
                    "paths": a.paths,
                    "notes": a.notes,
                    "jobs": jobs(a),
                })
            })
            .collect();
        let helpers = areas.all.values().filter(|a| a.helper);
        let helpers: Vec<_> = helpers
            .map(|a| json!({ "name": a.name, "jobs": jobs(a) }))
            .collect();
        let all = json!({ "areas": list, "helpers": helpers, "sizes": sizes });
        if list.is_empty() {
            return format!("This project has no areas yet. Make them with `areas_create`. {all}");
        }
        all.to_string()
    }

    /// A free, usable name for an area; `own` may keep its own.
    fn area_name(&self, name: &str, own: Option<AreaId>) -> Result<String, AreaError> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if !name.chars().any(|c| c.is_ascii_alphanumeric()) {
            return Err(AreaError::BadName);
        }
        let by_area = self
            .agents
            .areas
            .all
            .values()
            .any(|a| Some(a.id) != own && a.name.eq_ignore_ascii_case(&name));
        let own_agent = own.map(area_agent);
        let by_agent = self
            .agents
            .rows
            .values()
            .any(|r| Some(&r.agent.id) != own_agent.as_ref() && r.agent.name == name);
        if by_area || by_agent || name.eq_ignore_ascii_case(COORDINATOR) {
            return Err(AreaError::Taken(name));
        }
        Ok(name)
    }

    fn check_paths(&self, paths: &[AreaPath]) -> Result<(), AreaError> {
        for repo in paths.iter().filter_map(|p| p.repo.as_deref()) {
            self.pick_repo(Some(repo))?;
        }
        Ok(())
    }

    async fn create_area(&mut self, create: CreateArea) -> Result<String, AreaError> {
        let areas = &self.agents.areas;
        if areas.lasting().count() >= MAX_AREAS {
            return Err(AreaError::TooMany(areas.names()));
        }
        let name = self.area_name(&create.name, None)?;
        self.check_paths(&create.paths)?;
        check_notes(&create.notes)?;
        let used = |c: &u8| areas.lasting().filter(|a| a.colour == *c).count();
        let mut area = Area {
            id: AreaId(0),
            name,
            paths: create.paths,
            notes: create.notes.trim().to_owned(),
            colour: (0..COLOURS).min_by_key(used).unwrap_or(0),
            last_on_ms: None,
            jobs: Vec::new(),
            helper: false,
        };
        area.id = self.db.insert_area(area.clone()).await?;
        let (id, name) = (area.id, area.name.clone());
        self.agents.areas.all.insert(id, area);
        self.area_changed(id);
        Ok(format!(
            "Area {name} is made. It is off until it has a job."
        ))
    }

    async fn update_area(&mut self, update: UpdateArea) -> Result<String, AreaError> {
        let mut area = self.agents.areas.named(&update.area)?.clone();
        if let Some(name) = &update.name {
            let name = self.area_name(name, Some(area.id))?;
            if name != area.name && area.has_open_job() {
                return Err(AreaError::HasJob(area.name));
            }
            area.name = name;
        }
        if let Some(paths) = update.paths {
            self.check_paths(&paths)?;
            area.paths = paths;
        }
        if let Some(notes) = update.notes {
            check_notes(&notes)?;
            area.notes = notes.trim().to_owned();
        }
        let name = area.name.clone();
        self.store_area(area).await?;
        Ok(format!("Area {name} is changed."))
    }

    async fn set_notes(&mut self, id: AreaId, notes: String, from: &str) -> Result<(), AreaError> {
        check_notes(&notes)?;
        let mut area = self
            .agents
            .areas
            .all
            .get(&id)
            .filter(|a| !a.helper)
            .cloned()
            .ok_or(AreaError::Gone)?;
        if area.notes != from {
            return Err(AreaError::NotesMoved(area.name));
        }
        area.notes = notes.trim().to_owned();
        self.store_area(area).await
    }

    /// Stores a changed area, then shows it.
    async fn store_area(&mut self, area: Area) -> Result<(), AreaError> {
        self.db.save_areas(vec![area.clone()]).await?;
        let (id, name) = (area.id, area.name.clone());
        let notes = area.notes.clone();
        let before = self.agents.areas.all.insert(id, area.clone());
        if before.is_none_or(|b| b.notes != notes) {
            self.notes_changed(&area);
        }
        self.update_agent(&area_agent(id), |row| row.agent.name = name);
        self.area_changed(id);
        Ok(())
    }

    async fn close_area_tool(&mut self, close: CloseArea) -> Result<String, AreaError> {
        let id = self.agents.areas.named(&close.area)?.id;
        let into = close
            .into
            .as_deref()
            .map(|name| {
                self.agents
                    .areas
                    .named(name)
                    .map(|a| (a.id, a.name.clone()))
            })
            .transpose()?;
        self.close_area(id, into.as_ref().map(|(id, _)| *id))
            .await?;
        Ok(match into {
            Some((_, name)) => format!(
                "Area {} is closed; {name} has its paths and notes now. Tidy {name}'s notes \
                 with `areas_update` if they say things twice.",
                close.area.trim()
            ),
            None => format!("Area {} is closed.", close.area.trim()),
        })
    }

    async fn close_area(&mut self, id: AreaId, into: Option<AreaId>) -> Result<(), AreaError> {
        if into == Some(id) {
            return Err(AreaError::IntoItself);
        }
        let areas = &self.agents.areas.all;
        let area = areas.get(&id).ok_or(AreaError::Gone)?;
        // Its session may still be ending after its last job.
        if area.has_open_job() || self.sessions.live.contains_key(&area_agent(id)) {
            return Err(AreaError::HasJob(area.name.clone()));
        }
        if let Some(effort) = self.builds_on(id) {
            return Err(AreaError::HasBuild(area.name.clone(), effort));
        }
        let into = match into {
            Some(into) => {
                let mut into = areas.get(&into).cloned().ok_or(AreaError::Gone)?;
                // It rewrites its notes at the end of its job, from what it knew before.
                if into.has_open_job() {
                    return Err(AreaError::HasJob(into.name));
                }
                for path in &area.paths {
                    if !into.paths.contains(path) {
                        into.paths.push(path.clone());
                    }
                }
                if !area.notes.is_empty() {
                    let gap = if into.notes.is_empty() { "" } else { "\n\n" };
                    into.notes =
                        format!("{}{gap}## From {}\n\n{}", into.notes, area.name, area.notes);
                    check_notes(&into.notes)?;
                }
                Some(into)
            }
            None => None,
        };
        self.db.close_area(id, into.clone()).await?;
        self.agents.areas.all.remove(&id);
        if let Some(into) = into {
            let id = into.id;
            self.agents.areas.all.insert(id, into);
            self.area_changed(id);
        }
        self.closed(&area_agent(id));
        self.emit(Event::Area(AreaEvent::Removed(id)));
        Ok(())
    }

    /// The repo a job works in: the one named, else the one the area's paths are in, else the
    /// project's only one.
    fn job_repo(&self, area: &Area, named: Option<&str>) -> Result<Repo, AreaError> {
        if named.is_some() {
            return Ok(self.pick_repo(named)?);
        }
        let mut repos: Vec<&str> = area
            .paths
            .iter()
            .filter_map(|p| p.repo.as_deref())
            .collect();
        repos.sort_unstable();
        repos.dedup();
        match repos[..] {
            [] => Ok(self.pick_repo(None)?),
            [one] => Ok(self.pick_repo(Some(one))?),
            _ => Err(AreaError::SeveralRepos),
        }
    }

    async fn start_job_tool(
        &mut self,
        agent: &AgentId,
        start: StartJob,
    ) -> Result<String, AreaError> {
        let area = start
            .area
            .as_deref()
            .map(|name| self.agents.areas.named(name).cloned())
            .transpose()?;
        let driver = start.driver.unwrap_or(DriverKind::Claude);
        if area.is_some() && driver != DriverKind::Claude {
            return Err(AreaError::AreaDriver);
        }
        let Some(task) = self.task(start.task).await else {
            return Err(AreaError::NoTask(start.task.0));
        };
        let build = self.plan_for(&task, area.as_ref()).await?;
        let stages = match &build {
            Some(build) => build.job_stages(),
            None => self.unplanned(&start.size)?,
        };
        let repo = match &build {
            Some(build) => self
                .tracking
                .project
                .repo(build.repo)
                .ok_or(AreaError::NoRepo)?,
            None => match &area {
                Some(area) => self.job_repo(area, start.repo.as_deref())?,
                None => self.pick_repo(start.repo.as_deref())?,
            },
        };
        let model = self.model_for(driver, start.model.as_deref())?;
        let request = JobRequest {
            area: area.as_ref().map(|a| a.id),
            name: area.map_or_else(|| "a helper".into(), |a| a.name),
            task: start.task,
            brief: start.brief,
            build: build.as_ref().map(|b| b.id),
            stages,
            goes_on: None,
            repo: Some(repo.id).filter(|r| r.0 > 0),
            model: ModelChoice {
                model,
                effort: start.effort,
            },
            driver,
        };
        let mode = self
            .agents
            .rows
            .get(agent)
            .map_or(PermissionMode::Manual, |r| r.agent.permission_mode);
        // Planned work has the user's go already.
        if mode == PermissionMode::Auto || build.is_some() {
            return self.add_job(request).await;
        }
        // Approval follows the coordinator's permission mode (ADR 0004).
        let who = if request.area.is_some() {
            "an area"
        } else {
            "a helper"
        };
        let input = json!({
            "area": request.area.map(|_| &request.name),
            "task": request.task.0,
            "name": request.name,
            "brief": request.brief,
            "size": start.size,
            "stages": stage_names(&request.stages, false, false).join(", "),
            "reviewed": request.stages.iter().any(Stage::is_review),
            "repo": repo.name,
            "model": request.model.model,
            "effort": request.model.effort,
            "driver": request.driver,
        });
        let text = format!(
            "pending: the user is asked to approve the job for {}. The answer arrives as a \
             message.",
            request.name
        );
        self.raise_titled(
            agent,
            InboxKind::Permission {
                tool: START_JOB_PERMISSION.into(),
                input,
                reason: Some(format!("the coordinator wants to give {who} a job")),
                suggestions: Vec::new(),
            },
            Waiter::StartJob { request },
            start.title.as_deref(),
        );
        Ok(text)
    }

    /// The user answered a job that needed approval.
    pub(crate) async fn answer_start_job(&mut self, request: JobRequest, denied: Option<String>) {
        let what = format!(
            "areas_start_job {} (task #{})",
            request.name, request.task.0
        );
        let text = match denied {
            Some(why) => format!("{what} denied by the user{why}"),
            None => match self.add_approved_job(request).await {
                Ok(text) => format!("{what} approved: {text}"),
                Err(e) => {
                    self.fail(&e);
                    format!("{what} approved, but it could not start: {e}")
                }
            },
        };
        self.tell_coordinator(text);
    }

    /// The task may have got a plan, or another job, while the question waited.
    async fn add_approved_job(&mut self, request: JobRequest) -> Result<String, AreaError> {
        let id = request.task;
        let task = self.task(id).await.ok_or(AreaError::NoTask(id.0))?;
        let area = match request.area {
            Some(id) => {
                let area = self.agents.areas.all.get(&id).cloned();
                Some(area.ok_or(AreaError::Gone)?)
            }
            None => None,
        };
        let planned = self.plan_for(&task, area.as_ref()).await?;
        if planned.is_some() {
            return Err(AreaError::PlannedSince);
        }
        self.add_job(request).await
    }

    /// Records a job; the loop starts it when its turn comes.
    async fn add_job(&mut self, request: JobRequest) -> Result<String, AreaError> {
        let (area, helper) = match request.area {
            Some(id) => (id, false),
            None => (self.make_helper().await?, true),
        };
        let Some(name) = self.agents.areas.all.get(&area).map(|a| a.name.clone()) else {
            return Err(AreaError::Gone);
        };
        let (branch, from) = request.goes_on.unzip();
        let mut job = Job {
            id: JobId(0),
            area,
            task: request.task,
            build: request.build,
            brief: request.brief.trim().to_owned(),
            state: JobState::Queued,
            stages: request.stages,
            stage: None,
            branch,
            summary: String::new(),
            passed: Vec::new(),
            created_ms: now_ms(),
            finished_ms: None,
        };
        let run = JobRun {
            repo: request.repo,
            model: request.model,
            base: None,
            from,
            merge: None,
            placed: false,
            to_try: String::new(),
            pending: None,
            nudged: false,
            driver: request.driver,
        };
        job.id = match self.db.insert_job(job.clone(), run.clone()).await {
            Ok(id) => id,
            Err(e) => {
                if helper {
                    self.close_helper(area);
                }
                return Err(e.into());
            }
        };
        let id = job.id;
        self.agents.areas.runs.insert(id, run);
        if let Some(area) = self.agents.areas.all.get_mut(&area) {
            area.jobs.push(job.clone());
        }
        self.area_changed(area);
        let waits = self.why_job_waits(&job).await;
        Ok(match waits {
            Some(why) => format!("queued: job {} for {name} starts when {why}.", id.0),
            None => format!(
                "started: job {} for {name}. You get a message when it is finished or stops.",
                id.0
            ),
        })
    }

    async fn decide_job(&mut self, decide: DecideJob) -> Result<String, AreaError> {
        let id = decide.job;
        match decide.decision {
            JobDecision::Drop => {
                self.give_up_job(id, "given up by the coordinator").await?;
                Ok(format!("Job {} is given up. Its branch stays.", id.0))
            }
            JobDecision::Continue => {
                self.go_on(id, &decide.message).await?;
                Ok(format!("Job {} goes on.", id.0))
            }
        }
    }
}
