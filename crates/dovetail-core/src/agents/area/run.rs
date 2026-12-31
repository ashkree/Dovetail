//! How a job runs (ADR 0040): it waits for its turn, gets the project's code copy, and goes
//! through its stages. Dovetail moves it on; the sessions only say how their stage ended.
//!
//! What the next session has to be told is stored with the job first ([`JobRun::pending`]) and
//! sent by [`Core::advance`] once nothing stands in the way: the copy is ready and the other
//! session of the job has ended. So a job cut off between two sessions goes on from there, and
//! only one session at a time ever has the copy.

use std::path::PathBuf;
use std::time::Duration;

use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::{InboxKind, REMOVE_WORKTREE_PERMISSION};
use dovetail_api::agents::agent::{AgentId, AgentKind, AgentStatus, WorktreeRef};
use dovetail_api::agents::conversation::{Attachment, EntryKind};
use dovetail_api::area::{
    Area, AreaId, Job, JobId, JobState, MAX_SENT_BACK, PassedStage, Stage, StageResult, area_agent,
};
use dovetail_api::task::{TaskChange, TaskStatus};
use dovetail_tools::SocketResponseBody;
use dovetail_tools::coordination::FinishStage;
use serde_json::json;
use tokio::sync::oneshot;

use super::builds::{Landing, Unmerged};
use super::{AreaError, JobRun, check_notes, prompts};
use crate::activity::inbox::Waiter;
use crate::agents::new_agent;
use crate::code::copies;
use crate::engine::{COORDINATOR, Core, Input};
use crate::mcp::tools::{error, ok};
use crate::projects::{self, Repo};
use crate::recipe::Recipe;
use crate::storage::{AgentRow, now_ms};
use crate::worktree::{self, WorktreeError};

/// How long a session whose stage is over gets to finish its turn before it is stopped.
const HAND_OVER: Duration = Duration::from_secs(60);
/// How long a session gets when its job is given up.
const GIVE_UP: Duration = Duration::from_secs(3);

const NUDGE: &str = "Your turn ended, but your stage has not. If it is done, or you cannot go on, \
                     end it with `coordination_finish_stage`; otherwise go on.";

/// A stage somebody said is done, while its code copy is looked at.
pub(crate) struct StageCheck {
    agent: AgentId,
    job: JobId,
    finish: FinishStage,
    reply: oneshot::Sender<SocketResponseBody>,
    /// What the copy holds, and whether the job has commits of its own.
    found: Result<(copies::Held, bool), WorktreeError>,
}

impl Core {
    // --- the queue ---

    /// Whether an area or reviewer session runs, also one that is only ending.
    fn job_session_runs(&self) -> bool {
        self.sessions.live.keys().any(|id| {
            self.agents
                .rows
                .get(id)
                .is_some_and(|r| matches!(r.agent.kind, AgentKind::Area | AgentKind::Reviewer))
        })
    }

    /// Whether a job takes one of the `max_slices` places.
    pub(crate) fn job_place(&self) -> usize {
        let areas = &self.agents.areas;
        let taken = areas.active().is_some()
            || areas.copy_busy.is_some()
            || areas.copy_is_tried()
            || self.job_session_runs();
        usize::from(taken)
    }

    /// What has to happen before another job can start; `None`: it can start now.
    pub(super) fn why_jobs_wait(&self) -> Option<&'static str> {
        let waiting = self.agents.areas.all.values().flat_map(|a| &a.jobs);
        if self.agents.areas.copy_is_tried() {
            Some("the user has finished trying a build in the code copy")
        } else if self.job_place() > 0 || waiting.clone().any(|j| j.state == JobState::Queued) {
            Some("the jobs before it are finished")
        } else if self.places_taken() >= self.config.max_slices as usize {
            Some("a slice is archived: the most that may run at once are running")
        } else {
            None
        }
    }

    /// Starts the job that waited longest, if nothing is in its way.
    pub(crate) async fn start_next_job(&mut self) {
        if self.job_place() > 0 || self.places_taken() >= self.config.max_slices as usize {
            return;
        }
        let next = self
            .agents
            .areas
            .all
            .values()
            .flat_map(|a| &a.jobs)
            .filter(|j| j.state == JobState::Queued)
            .min_by_key(|j| j.id)
            .cloned();
        if let Some(job) = next {
            self.begin_job(job).await;
        }
    }

    /// The repo a job works in, and whether it has git.
    pub(super) fn repo_of_job(&self, run: &JobRun) -> Option<(Repo, bool)> {
        let repo = self.tracking.project.repo(run.repo)?;
        let git = !repo.is_folder() && projects::has_git(&repo.path);
        Some((repo, git))
    }

    async fn begin_job(&mut self, mut job: Job) {
        let areas = &mut self.agents.areas;
        let (Some(area), Some(mut run)) = (
            areas.all.get_mut(&job.area),
            areas.runs.get(&job.id).cloned(),
        ) else {
            return;
        };
        area.last_on_ms = Some(now_ms());
        let area = area.clone();
        job.state = JobState::Running;
        job.stage = job.stages.first().copied();
        let task = self.task(job.task).await;
        let found = self.repo_of_job(&run);
        let agent = area_agent(area.id);
        let mut worktree = None;
        let mut folder = PathBuf::new();
        if let Some((repo, git)) = &found {
            folder.clone_from(&repo.path);
            if *git {
                let slug = projects::slug(&area.name);
                let branch = job
                    .branch
                    .clone()
                    .unwrap_or_else(|| worktree::branch_name(&format!("{slug}-{}", job.id.0)));
                folder = worktree::worktree_path(&repo.path, copies::COPY_NAME);
                job.branch = Some(branch.clone());
                worktree = Some(WorktreeRef {
                    path: folder.clone(),
                    branch,
                });
            }
        }
        run.pending = Some(if job.stage == Some(Stage::Land) {
            prompts::land_good(&self.paths, &job, task.as_ref(), &folder, &area.notes)
        } else {
            prompts::build(
                &self.paths,
                &job,
                task.as_ref(),
                &folder,
                &self.session_name(COORDINATOR),
                self.tried_build_of(&job).is_some(),
            )
        });

        // A chat lasts for one build (ADR 0040): the area starts the next one fresh, from its
        // notes.
        let keeps_chat = self.keeps_chat(&job, &run);
        let mut row = self.agents.rows.get(&agent).cloned().unwrap_or(AgentRow {
            agent: new_agent(agent.clone(), area.name.clone(), AgentKind::Area, None),
            session_id: None,
            transcript_path: None,
            task_list_id: None,
            created_ms: now_ms(),
            tool_use_id: None,
            claude_home: None,
            takeover: None,
            model_choice: None,
            repo: None,
        });
        let had_chat = row.transcript_path.is_some();
        if !keeps_chat {
            row.session_id = Some(uuid::Uuid::new_v4().to_string());
            row.transcript_path = None;
            row.claude_home = None;
            row.agent.context_pct = None;
        }
        row.task_list_id = Some(self.task_list_id(Some(job.task), &area.name));
        row.model_choice = Some(run.model.clone());
        row.repo = run.repo;
        row.agent.task = Some(job.task);
        row.agent.worktree = worktree;
        row.agent.status_line = String::new();
        row.agent.status = AgentStatus::SettingUp;
        self.agents.rows.insert(agent.clone(), row);
        self.save_agent(&agent);
        // Its steps for the job before are not steps of this one.
        self.reassign_todos_of(&agent);
        if had_chat && !keeps_chat {
            self.notice(&agent, format!("Job {} starts a fresh chat", job.id.0));
        }

        if let Some(task) = &task {
            self.task_started(task).await;
        }
        self.activity(
            ActivityKind::Lifecycle,
            Some(&agent),
            format!("{} starts job {}", area.name, job.id.0),
        );
        let id = job.id;
        self.persist("an area", self.db.save_areas(vec![area]));
        self.put_job(job, run, None);
        if found.is_none() {
            self.stop_job(id, "its repo is not in the project any more", "");
            return;
        }
        self.advance(id);
    }

    /// Keeps, stores and shows where a job is now.
    fn put_job(&mut self, job: Job, run: JobRun, passed: Option<PassedStage>) {
        self.persist(
            "a job",
            self.db.save_job(job.clone(), run.clone(), passed, None),
        );
        self.keep_job(job, run);
    }

    /// Keeps and shows a job that is stored already.
    fn keep_job(&mut self, job: Job, run: JobRun) {
        let (id, area) = (job.id, job.area);
        if job.state.is_open() {
            self.agents.areas.runs.insert(id, run);
        } else {
            self.agents.areas.runs.remove(&id);
        }
        if let Some(area) = self.agents.areas.all.get_mut(&area) {
            if !job.state.is_open() {
                // Only the latest finished job is kept.
                area.jobs.retain(|j| j.state.is_open() || j.id == id);
            }
            if let Some(slot) = area.jobs.iter_mut().find(|j| j.id == id) {
                *slot = job;
            }
            area.jobs.sort_by_key(|j| (j.state.is_open(), j.id));
        }
        self.area_changed(area);
    }

    fn job_and_run(&self, id: JobId) -> Option<(Job, JobRun)> {
        let areas = &self.agents.areas;
        Some((areas.job(id)?.clone(), areas.runs.get(&id)?.clone()))
    }

    // --- moving on ---

    /// Gives the session of the job's stage what it has to be told, once nothing is in the way.
    fn advance(&mut self, id: JobId) {
        let Some((job, run)) = self.job_and_run(id) else {
            return;
        };
        let (Some(stage), Some(text)) = (job.stage, run.pending.clone()) else {
            return;
        };
        if job.state != JobState::Running
            || self.quitting.is_some()
            || self.agents.areas.copy_busy.is_some()
        {
            return;
        }
        // A session that still runs in the copy: its end calls this again.
        let agent = area_agent(job.area);
        let in_the_way = self.sessions.live.iter().any(|(other, live)| {
            self.agents.rows.get(other).is_some_and(|r| {
                matches!(r.agent.kind, AgentKind::Area | AgentKind::Reviewer)
                    && (*other != agent || live.stopping || stage == Stage::Review)
            })
        });
        if in_the_way {
            return;
        }
        let Some((repo, git)) = self.repo_of_job(&run) else {
            return self.stop_job(id, "its repo is not in the project any more", "");
        };
        if git {
            let copy = worktree::worktree_path(&repo.path, copies::COPY_NAME);
            if run.base.is_none() || !copy.join(".git").exists() {
                return self.prepare_copy(&job, &run, repo);
            }
        }
        let agent = if stage == Stage::Review {
            self.new_reviewer(&job, &run)
        } else {
            agent
        };
        // A failed session gets another go.
        self.update_agent(&agent, |row| {
            if row.agent.status == AgentStatus::Error {
                row.agent.status = AgentStatus::Idle;
            }
        });
        if let Err(e) = self.send_text(&agent, &text, EntryKind::ToAgent, text.clone()) {
            self.refresh_status(&agent);
            return self.stop_job(id, &format!("its session did not start: {e}"), "");
        }
        let Some((job, mut run)) = self.job_and_run(id) else {
            return;
        };
        run.pending = None;
        run.nudged = false;
        self.put_job(job, run, None);
    }

    /// A reviewer is new for every review: it has seen nothing but what it is given.
    fn new_reviewer(&mut self, job: &Job, run: &JobRun) -> AgentId {
        self.close_reviewers();
        let area = area_agent(job.area);
        let id = AgentId(format!("reviewer-{}-{}", job.id.0, now_ms()));
        let name = format!("{} review", self.name_of(&area));
        let mut agent = new_agent(
            id.clone(),
            name.clone(),
            AgentKind::Reviewer,
            Some(job.task),
        );
        agent.worktree = self
            .agents
            .rows
            .get(&area)
            .and_then(|r| r.agent.worktree.clone());
        let row = AgentRow {
            agent,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            transcript_path: None,
            // Its own list: the task's is the area's.
            task_list_id: Some(self.task_list_id(None, &id.0)),
            created_ms: now_ms(),
            tool_use_id: None,
            claude_home: None,
            takeover: None,
            model_choice: Some(run.model.clone()),
            repo: run.repo,
        };
        self.agents.rows.insert(id.clone(), row);
        self.save_agent(&id);
        id
    }

    /// Forgets the reviewers that do not run any more.
    fn close_reviewers(&mut self) {
        let done: Vec<AgentId> = self
            .agents
            .rows
            .values()
            .filter(|r| r.agent.kind == AgentKind::Reviewer)
            .map(|r| r.agent.id.clone())
            .filter(|id| !self.sessions.live.contains_key(id))
            .collect();
        for id in done {
            self.closed(&id);
        }
    }

    /// Lets a session finish its turn and end. What comes next waits for its exit.
    fn end_session(&mut self, agent: &AgentId, grace: Duration) {
        if let Some(live) = self.sessions.live.get_mut(agent) {
            live.stopping = true;
            live.session.shutdown(grace);
        }
    }

    // --- the code copy ---

    fn prepare_copy(&mut self, job: &Job, run: &JobRun, repo: Repo) {
        let Some(branch) = job.branch.clone() else {
            return;
        };
        self.agents.areas.copy_busy = Some(job.id);
        self.update_agent(&area_agent(job.area), |row| {
            row.agent.status = AgentStatus::SettingUp;
        });
        let request = copies::PrepareRequest {
            project: self.tracking.project.key().to_owned(),
            recipe: Recipe::load(&self.paths.recipe(self.tracking.project.key()))
                .unwrap_or_default()
                .for_repo(&repo.name),
            repo: repo.path,
            branch,
            first: run.base.is_none() && run.from.is_none(),
            from: run.from.clone(),
        };
        let (paths, inputs, job) = (self.paths.clone(), self.inputs.clone(), job.id);
        tokio::task::spawn_blocking(move || {
            let result = copies::prepare(&paths, &request);
            let _ = inputs.send(Input::CopyPrepared { job, result });
        });
    }

    pub(crate) fn on_copy_prepared(
        &mut self,
        id: JobId,
        result: Result<copies::Prepared, WorktreeError>,
    ) {
        self.agents.areas.copy_busy = None;
        let Some((mut job, mut run)) = self.job_and_run(id) else {
            // Given up meanwhile.
            return self.areas_off();
        };
        let agent = area_agent(job.area);
        self.refresh_status(&agent);
        match result {
            Ok(prepared) => {
                run.base = Some(run.from.clone().unwrap_or(prepared.base));
                if job.branch.as_ref() != Some(&prepared.branch) {
                    // Its name was taken: the area is told the one it has.
                    if let (Some(was), Some(text)) = (&job.branch, &mut run.pending) {
                        *text =
                            text.replace(&format!("`{was}`"), &format!("`{}`", prepared.branch));
                    }
                    job.branch = Some(prepared.branch.clone());
                    self.update_agent(&agent, |row| {
                        if let Some(worktree) = &mut row.agent.worktree {
                            worktree.branch = prepared.branch;
                        }
                    });
                }
                self.put_job(job, run, None);
                self.advance(id);
            }
            Err(WorktreeError::Unsafe(found)) => {
                let worktree = self
                    .agents
                    .rows
                    .get(&agent)
                    .and_then(|r| r.agent.worktree.clone());
                self.raise_titled(
                    &agent,
                    InboxKind::Permission {
                        tool: REMOVE_WORKTREE_PERMISSION.into(),
                        input: json!({
                            "worktree": worktree.map(|w| w.path),
                            "uncommitted": found.uncommitted,
                            "unpushed_commits": found.unpushed_commits,
                        }),
                        reason: Some(
                            "the code copy has work from before this job that is not saved on a \
                             branch; removing it would lose that work"
                                .into(),
                        ),
                        suggestions: Vec::new(),
                    },
                    Waiter::DiscardCopy { job: id },
                    Some("Remove the code copy and lose its unsaved work?"),
                );
                self.stop_job(
                    id,
                    "the code copy has unsaved work from before it; the user is asked whether \
                     that may go",
                    "",
                );
            }
            Err(e) => {
                self.record_problem(
                    Some(&agent),
                    crate::storage::ProblemKind::FailedToStart,
                    None,
                );
                self.stop_job(
                    id,
                    &format!("the code copy could not be made ready: {e}"),
                    "",
                );
            }
        }
    }

    /// The user answered whether the unsaved work in the code copy may go.
    pub(crate) fn answer_discard_copy(&mut self, id: JobId, discard: bool) {
        let Some((job, run)) = self.job_and_run(id) else {
            return;
        };
        // Only the job that stopped for this may lose the copy: one that runs works in it.
        if job.state != JobState::Waiting || self.job_session_runs() {
            return self.fail("the job has gone on: the code copy stays");
        }
        if !discard {
            return self.tell_coordinator(format!(
                "job {} still waits: the user keeps the unsaved work in the code copy. Once they \
                 have saved it, go on with `areas_decide_job`.",
                id.0
            ));
        }
        let Some((repo, _)) = self.repo_of_job(&run) else {
            return self.stop_job(id, "its repo is not in the project any more", "");
        };
        if self.agents.areas.copy_busy.is_some() {
            return self.fail("the code copy is in use right now");
        }
        self.agents.areas.copy_busy = Some(id);
        let mut job = job;
        job.state = JobState::Running;
        job.summary = String::new();
        self.put_job(job, run, None);
        let (paths, inputs) = (self.paths.clone(), self.inputs.clone());
        let key = self.tracking.project.key().to_owned();
        tokio::task::spawn_blocking(move || {
            let copy = worktree::worktree_path(&repo.path, copies::COPY_NAME);
            let result = worktree::remove(&paths, &key, copies::COPY_NAME, &copy, &repo.path, true);
            let _ = inputs.send(Input::CopyFreed { job: id, result });
        });
    }

    /// Takes back the question whether the unsaved work in the code copy may go.
    fn withdraw_copy_question(&mut self, id: JobId, why: &str) {
        let asked: Vec<_> = self
            .activity
            .inbox
            .values()
            .filter(|p| matches!(p.waiter, Waiter::DiscardCopy { job } if job == id))
            .map(|p| p.item.id)
            .collect();
        for item in asked {
            self.resolve(item, Some(why.into()));
        }
    }

    /// A restart dropped the question about the code copy: the job `agent` stopped in looks at
    /// the copy again ([`Self::restore_jobs`] moves it on), and asks again if it has to. Returns
    /// whether the question was a job's.
    pub(crate) fn ask_about_copy_again(&mut self, agent: &AgentId) -> bool {
        let Some(area) = self.agents.areas.of_agent(agent) else {
            return false;
        };
        let waiting = area
            .active_job()
            .filter(|j| j.state == JobState::Waiting)
            .map(|j| j.id);
        if let Some((mut job, run)) = waiting.and_then(|id| self.job_and_run(id))
            && run.pending.is_some()
        {
            job.state = JobState::Running;
            job.summary = String::new();
            self.put_job(job, run, None);
        }
        true
    }

    /// The code copy was removed or handed back.
    pub(crate) fn on_copy_freed(&mut self, id: JobId, result: Result<(), WorktreeError>) {
        self.agents.areas.copy_busy = None;
        let waits = self.agents.areas.runs.contains_key(&id);
        match result {
            Err(e) if waits => {
                self.stop_job(id, &format!("the code copy could not be removed: {e}"), "");
            }
            // The next job looks at the copy again, and asks if it holds unsaved work.
            Err(e) => {
                tracing::warn!("handing back the code copy: {e}");
                self.areas_off();
            }
            Ok(()) if waits => self.advance(id),
            // Given up while its copy was being removed.
            Ok(()) => self.areas_off(),
        }
    }

    /// Switches off every area without a job, once no session of a job runs, and hands back the
    /// code copy it had.
    fn areas_off(&mut self) {
        if self.quitting.is_some()
            || self.agents.areas.active().is_some()
            || self.agents.areas.copy_busy.is_some()
            || self.job_session_runs()
        {
            return;
        }
        self.close_reviewers();
        let on: Vec<(AreaId, Option<PathBuf>)> = self
            .agents
            .areas
            .all
            .keys()
            .filter_map(|id| {
                let agent = &self.agents.rows.get(&area_agent(*id))?.agent;
                (agent.task.is_some() || agent.worktree.is_some())
                    .then(|| (*id, agent.worktree.as_ref().map(|w| w.path.clone())))
            })
            .collect();
        for (area, copy) in on {
            self.update_agent(&area_agent(area), |row| {
                row.agent.task = None;
                row.agent.worktree = None;
                row.agent.status_line = String::new();
                row.agent.status = AgentStatus::Idle;
            });
            let last = self
                .agents
                .areas
                .all
                .get(&area)
                .and_then(|a| a.jobs.iter().find(|j| !j.state.is_open()))
                .map(|j| j.id);
            let (Some(copy), Some(job)) = (copy, last) else {
                continue;
            };
            if !copy.exists() {
                continue;
            }
            self.agents.areas.copy_busy = Some(job);
            let inputs = self.inputs.clone();
            tokio::task::spawn_blocking(move || {
                let result = copies::release(&copy);
                let _ = inputs.send(Input::CopyFreed { job, result });
            });
        }
    }

    // --- the end of a stage ---

    /// `coordination_finish_stage`. An area's `pass` is answered once its code copy was looked
    /// at: everything has to be committed.
    pub(crate) async fn finish_stage_tool(
        &mut self,
        agent: &AgentId,
        finish: FinishStage,
        reply: oneshot::Sender<SocketResponseBody>,
    ) {
        let (id, stage, folder) = match self.stage_of(agent) {
            Ok(found) => found,
            Err(why) => {
                let _ = reply.send(error(why));
                return;
            }
        };
        if stage == Stage::Land && finish.result == StageResult::Pass {
            let problem = if finish.notes.trim().is_empty() {
                Some("give your `notes`, whole: they are all that lasts of this job".to_owned())
            } else {
                check_notes(&finish.notes).err().map(|e| e.to_string())
            };
            if let Some(problem) = problem {
                let _ = reply.send(error(problem));
                return;
            }
        }
        if stage == Stage::Build
            && finish.result == StageResult::Pass
            && finish.to_try.trim().is_empty()
            && let Some(job) = self.agents.areas.job(id)
            && self.tried_build_of(job).is_some()
        {
            let _ = reply.send(error(
                "give `to_try`: in a line or two, what the user opens to try this, what they do \
                 there and what to look for",
            ));
            return;
        }
        let base = self.agents.areas.runs.get(&id).and_then(|r| r.base.clone());
        let (Some(folder), Some(base), true) = (
            folder,
            base,
            stage != Stage::Review && finish.result == StageResult::Pass,
        ) else {
            let answer = self.end_stage(agent, id, finish, None).await;
            let _ = reply.send(answer);
            return;
        };
        self.agents.areas.copy_busy = Some(id);
        let inputs = self.inputs.clone();
        let agent = agent.clone();
        tokio::task::spawn_blocking(move || {
            let found = copies::held(&folder)
                .and_then(|held| Ok((held, copies::has_commits(&folder, &base)?)));
            let _ = inputs.send(Input::StageChecked(Box::new(StageCheck {
                agent,
                job: id,
                finish,
                reply,
                found,
            })));
        });
    }

    /// The job and stage `agent` may end, with its code copy.
    fn stage_of(&self, agent: &AgentId) -> Result<(JobId, Stage, Option<PathBuf>), &'static str> {
        let none = "you have no stage to end: end your turn";
        let row = self.agents.rows.get(agent).ok_or(none)?;
        let job = self.agents.areas.active().ok_or(none)?;
        let stage = job.stage.ok_or(none)?;
        let ending = self.sessions.live.get(agent).is_none_or(|l| l.stopping);
        let own = match row.agent.kind {
            AgentKind::Area => area_agent(job.area) == *agent && stage != Stage::Review,
            AgentKind::Reviewer => stage == Stage::Review,
            _ => false,
        };
        if !own || ending {
            return Err(none);
        }
        if self.agents.areas.copy_busy.is_some() {
            return Err("your stage is being checked already: wait for that answer");
        }
        let folder = row.agent.worktree.as_ref().map(|w| w.path.clone());
        Ok((job.id, stage, folder))
    }

    pub(crate) async fn on_stage_checked(&mut self, check: StageCheck) {
        let StageCheck {
            agent,
            job,
            finish,
            reply,
            found,
        } = check;
        self.agents.areas.copy_busy = None;
        let stage = match self.stage_of(&agent) {
            Ok((id, stage, _)) if id == job => stage,
            _ => {
                let _ = reply.send(error("the job was stopped: end your turn"));
                return self.areas_off();
            }
        };
        let answer = match found {
            Err(e) => error(format!("your code copy could not be checked: {e}")),
            Ok((held, _)) if !held.uncommitted.is_empty() => error(format!(
                "not everything is committed: {}. Commit what belongs to the job, remove the \
                 rest, and end the stage again.",
                held.uncommitted.join(", ")
            )),
            Ok((held, _)) if !held.on_branch => error(
                "your last commits are on no branch, so they would be lost. Put them on your \
                 branch and end the stage again.",
            ),
            Ok((_, false)) if stage == Stage::Build => error(
                "there are no commits on your branch. Commit your work; if there was nothing to \
                 change, end the stage as `blocked` and say why.",
            ),
            Ok((held, _)) => self.end_stage(&agent, job, finish, Some(held.commit)).await,
        };
        let _ = reply.send(answer);
    }

    /// Records how a stage ended and decides what comes next. The answer goes to the session.
    async fn end_stage(
        &mut self,
        agent: &AgentId,
        id: JobId,
        finish: FinishStage,
        commit: Option<String>,
    ) -> SocketResponseBody {
        let Some((mut job, mut run)) = self.job_and_run(id) else {
            return error("there is no such job any more: end your turn");
        };
        let Some(stage) = job.stage else {
            return error("you have no stage to end: end your turn");
        };
        let why = finish.why.trim().to_owned();
        let page = finish.page.trim().to_owned();
        let commit = commit.or_else(|| job.passed.iter().rev().find_map(|p| p.commit.clone()));
        let passed = PassedStage {
            stage,
            result: finish.result,
            why: why.clone(),
            page: page.clone(),
            commit,
            at_ms: now_ms(),
        };
        job.passed.push(passed.clone());
        job.state = JobState::Running;
        job.summary = String::new();
        run.nudged = false;
        if stage == Stage::Build
            && finish.result == StageResult::Pass
            && let Some(build) = self.tried_build_of(&job)
        {
            self.set_to_try(build, &finish.to_try).await;
        }
        let task = self.task(job.task).await;
        let next = job
            .stages
            .iter()
            .position(|s| *s == stage)
            .and_then(|at| job.stages.get(at + 1))
            .copied();
        let mut area = None;
        let mut landing = None;
        // What the coordinator is told, and what the session is answered.
        let mut told = None;
        let mut answer = "Your stage is over. End your turn now.".to_owned();
        let mut ends = true;
        match (finish.result, next) {
            (StageResult::Blocked, _) => {
                job.state = JobState::Waiting;
                job.summary = why.clone();
                told = Some(stopped(&job, &self.area_name_of(&job), &why, &page));
                ends = stage == Stage::Review;
                if !ends {
                    answer = "The job waits for an answer, which arrives as a message. End your \
                              turn now."
                        .into();
                }
            }
            (StageResult::Back, _) => {
                job.stage = Some(Stage::Build);
                run.pending = Some(prompts::fix(&job, &why, &page));
                let backs = job
                    .passed
                    .iter()
                    .filter(|p| p.stage == Stage::Review && p.result == StageResult::Back)
                    .count();
                if backs >= MAX_SENT_BACK as usize {
                    job.state = JobState::Waiting;
                    job.summary = format!("Reviews sent it back {backs} times: {why}");
                    let why = job.summary.clone();
                    told = Some(stopped(&job, &self.area_name_of(&job), &why, &page));
                }
            }
            (StageResult::Pass, Some(Stage::Review)) => {
                job.stage = Some(Stage::Review);
                run.pending = Some(self.review_prompt(&job, &run, task.as_ref()));
                answer = "Your stage is over: a fresh reviewer checks the work now. End your \
                          turn; you hear from Dovetail when that is done."
                    .into();
            }
            (StageResult::Pass, Some(next)) => {
                job.stage = Some(next);
                let review = (stage == Stage::Review).then_some(page.as_str());
                let notes = self
                    .agents
                    .areas
                    .all
                    .get(&job.area)
                    .map_or("", |a| &a.notes);
                let land = prompts::land(&self.paths, &job, review, notes);
                if stage == Stage::Review {
                    run.pending = Some(land);
                } else {
                    // The same session goes on at once: a small job has no review.
                    ends = false;
                    answer = land;
                }
            }
            (StageResult::Pass, None) => {
                job.stage = None;
                job.state = JobState::Done;
                job.summary = why.clone();
                job.finished_ms = Some(now_ms());
                if stage == Stage::Land {
                    area = self.agents.areas.all.get(&job.area).cloned().map(|mut a| {
                        a.notes = finish.notes.trim().to_owned();
                        a
                    });
                    landing = self.repo_of_job(&run).map(|(repo, _)| self.landing(&repo));
                    run.unmerged = landing == Some(Landing::PullRequest);
                }
                told = Some(format!(
                    "job {} of area {} on task #{} is finished: {why}\n\n{page}\n\n{}Its branch: \
                     {}. The area is off again.",
                    id.0,
                    self.area_name_of(&job),
                    job.task.0,
                    if job.stages.contains(&Stage::Review) {
                        "A fresh reviewer passed it. "
                    } else if job.stages == [Stage::Land] {
                        ""
                    } else {
                        "It was small, so nobody reviewed it. "
                    },
                    job.branch.as_deref().unwrap_or("none"),
                ));
                answer = if stage == Stage::Land {
                    "The job is finished and your notes are kept. End your turn now.".into()
                } else {
                    "The job is finished. End your turn now.".into()
                };
            }
        }
        // Stored before anything follows from it: notes and findings are not said twice.
        let stored = self
            .db
            .save_job(job.clone(), run.clone(), Some(passed), area.clone())
            .await;
        if let Err(e) = stored {
            return error(format!("that could not be stored: {e}. Try again."));
        }
        let done = job.state == JobState::Done;
        self.activity(
            ActivityKind::Lifecycle,
            Some(agent),
            format!(
                "job {}: {} {}",
                id.0,
                stage.as_str(),
                match finish.result {
                    StageResult::Pass => "passed",
                    StageResult::Back => "sent it back",
                    StageResult::Blocked => "is blocked",
                }
            ),
        );
        if let Some(area) = area
            && let Some(kept) = self.agents.areas.all.get_mut(&area.id)
        {
            kept.notes = area.notes;
        }
        let build = job.build;
        self.agents
            .areas
            .unmerged
            .extend(Unmerged::new(&job, &run).filter(|_| run.unmerged));
        self.keep_job(job, run);
        if ends {
            self.end_session(agent, HAND_OVER);
        }
        if done
            && let Some(task) = &task
            && task.status == TaskStatus::InProgress
        {
            self.update_task(task.id, vec![TaskChange::Status(TaskStatus::Review)])
                .await;
        }
        if let Some(told) = told {
            self.tell_coordinator(told);
        }
        if done {
            match build {
                Some(build) => self.settle_build(build).await,
                // Small work is finished once it has landed; a pull request is waited for.
                None if landing == Some(Landing::Main) => {
                    if let Some(task) = task {
                        self.finish_task(task.id).await;
                    }
                }
                None => {}
            }
        }
        ok(answer)
    }

    fn review_prompt(
        &self,
        job: &Job,
        run: &JobRun,
        task: Option<&dovetail_api::task::Task>,
    ) -> String {
        let folder = self
            .agents
            .rows
            .get(&area_agent(job.area))
            .map(|r| self.session_cwd(&r.agent))
            .unwrap_or_default();
        let earlier = job
            .passed
            .iter()
            .rev()
            .find(|p| p.stage == Stage::Review && p.result == StageResult::Back)
            .map(|p| p.page.as_str());
        prompts::review(
            &self.paths,
            job,
            task,
            &folder,
            run.base.as_deref(),
            earlier,
        )
    }

    pub(super) fn area_name_of(&self, job: &Job) -> String {
        self.agents
            .areas
            .all
            .get(&job.area)
            .map_or_else(|| format!("{}", job.area.0), |a| a.name.clone())
    }

    /// What an area's session is told about itself, after its role prompt.
    pub(crate) fn about_area(&self, agent: &AgentId) -> Option<String> {
        self.agents.areas.of_agent(agent).map(prompts::about)
    }

    /// Somebody else changed an area's notes. Its session replaces them whole when it lands: one
    /// that is landing already is told, and any other gets them with that stage.
    pub(super) fn notes_changed(&mut self, area: &Area) {
        let Some(id) = area
            .active_job()
            .filter(|j| j.stage == Some(Stage::Land))
            .map(|j| j.id)
        else {
            return;
        };
        let Some((job, mut run)) = self.job_and_run(id) else {
            return;
        };
        let agent = area_agent(area.id);
        let text = prompts::new_notes(&area.notes);
        let listens = self.sessions.live.get(&agent).is_some_and(|l| !l.stopping);
        if listens && job.state == JobState::Running {
            return self.send_note(&agent, &text);
        }
        run.pending = Some(match run.pending.take() {
            Some(before) => format!("{before}\n\n{text}"),
            None => text,
        });
        self.put_job(job, run, None);
    }

    // --- stopping and going on ---

    /// The job waits: the coordinator is told why, and answers with `areas_decide_job`.
    fn stop_job(&mut self, id: JobId, why: &str, page: &str) {
        let Some((mut job, run)) = self.job_and_run(id) else {
            return;
        };
        job.state = JobState::Waiting;
        job.summary = why.to_owned();
        let text = stopped(&job, &self.area_name_of(&job), why, page);
        self.put_job(job, run, None);
        self.tell_coordinator(text);
    }

    /// A stopped job goes on in its stage, with `message`.
    pub(super) async fn go_on(&mut self, id: JobId, message: &str) -> Result<(), AreaError> {
        let (mut job, mut run) = self.job_and_run(id).ok_or(AreaError::NoJob(id.0))?;
        if job.state != JobState::Waiting {
            return Err(AreaError::NotStopped(id.0));
        }
        // The copy is looked at again, and asked about again if it still holds unsaved work.
        self.withdraw_copy_question(id, "the job goes on");
        let message = message.trim();
        let before = match run.pending.take() {
            Some(pending) => Some(pending),
            // The reviewer it had is gone: a fresh one starts over.
            None if job.stage == Some(Stage::Review) => {
                let task = self.task(job.task).await;
                Some(self.review_prompt(&job, &run, task.as_ref()))
            }
            None => None,
        };
        run.pending = Some(match before {
            Some(before) => format!("{before}\n\n# An answer for this job\n\n{message}"),
            None => message.to_owned(),
        });
        job.state = JobState::Running;
        job.summary = String::new();
        self.db
            .save_job(job.clone(), run.clone(), None, None)
            .await?;
        self.keep_job(job, run);
        self.advance(id);
        Ok(())
    }

    /// Gives a job up. Its branch stays, and what is not committed stays in the copy.
    pub(crate) async fn drop_job(&mut self, id: JobId, why: &str) -> Result<(), AreaError> {
        let (mut job, mut run) = self.job_and_run(id).ok_or(AreaError::NoJob(id.0))?;
        job.state = JobState::Dropped;
        job.stage = None;
        job.summary = why.to_owned();
        job.finished_ms = Some(now_ms());
        run.pending = None;
        self.db
            .save_job(job.clone(), run.clone(), None, None)
            .await?;
        let was_active = self.agents.areas.active().is_some_and(|j| j.id == id);
        let agent = area_agent(job.area);
        self.activity(
            ActivityKind::Lifecycle,
            Some(&agent),
            format!("job {} {why}", id.0),
        );
        let build = job.build;
        self.keep_job(job, run);
        if was_active {
            self.withdraw_copy_question(id, "the job was given up");
            let sessions: Vec<AgentId> = self
                .sessions
                .live
                .keys()
                .filter(|a| {
                    self.agents.rows.get(a).is_some_and(|r| {
                        matches!(r.agent.kind, AgentKind::Area | AgentKind::Reviewer)
                    })
                })
                .cloned()
                .collect();
            for session in sessions {
                self.end_session(&session, GIVE_UP);
            }
            self.areas_off();
        }
        if let Some(build) = build {
            self.settle_build(build).await;
        }
        Ok(())
    }

    /// Drops the unfinished jobs on a task that is archived.
    pub(crate) async fn drop_jobs_of(&mut self, task: dovetail_api::task::TaskId) {
        let jobs: Vec<JobId> = self
            .agents
            .areas
            .all
            .values()
            .flat_map(|a| &a.jobs)
            .filter(|j| j.state.is_open() && j.task == task)
            .map(|j| j.id)
            .collect();
        for job in jobs {
            if let Err(e) = self.drop_job(job, "dropped: its task was archived").await {
                self.fail(e);
            }
        }
    }

    // --- what sessions do ---

    /// Whether area `agent`'s session may run: it has a job, and no reviewer has the copy.
    pub(crate) fn area_may_run(&self, agent: &AgentId) -> bool {
        self.agents
            .areas
            .of_agent(agent)
            .and_then(|a| a.active_job())
            .is_some_and(|j| j.stage != Some(Stage::Review))
    }

    /// Whether `agent` is an area with a job under way, in any stage.
    pub(crate) fn area_has_job(&self, agent: &AgentId) -> bool {
        let area = self.agents.areas.of_agent(agent);
        area.is_some_and(|a| a.active_job().is_some())
    }

    /// The user writes to an area. Returns `false` when its session takes the message as any
    /// other does.
    pub(crate) async fn prompt_area(
        &mut self,
        agent: &AgentId,
        text: &str,
        attachments: &[Attachment],
    ) -> bool {
        let Some(area) = self.agents.areas.of_agent(agent) else {
            return false;
        };
        let name = area.name.clone();
        let Some(job) = area.active_job() else {
            self.fail(format!(
                "{name} is off: it works only on a job. Ask the coordinator to give it one"
            ));
            return true;
        };
        let (id, state) = (job.id, job.state);
        let reviewed = job.stage == Some(Stage::Review);
        let pending = self
            .agents
            .areas
            .runs
            .get(&id)
            .is_some_and(|r| r.pending.is_some());
        if !reviewed && !pending {
            return false;
        }
        if state != JobState::Waiting {
            self.fail(if reviewed {
                format!("a reviewer checks {name}'s work now; write to it when that is done")
            } else {
                format!("{name} is still setting up")
            });
        } else if !attachments.is_empty() {
            self.fail(format!("{name} cannot take a picture right now"));
        } else if let Err(e) = self.go_on(id, text).await {
            self.fail(e);
        }
        true
    }

    /// Something was sent to `agent`: a job that waited for an answer goes on.
    pub(crate) fn job_spoken_to(&mut self, agent: &AgentId) {
        let waiting = self
            .agents
            .areas
            .of_agent(agent)
            .and_then(|a| a.active_job())
            .filter(|j| j.state == JobState::Waiting)
            .map(|j| j.id);
        if let Some((mut job, mut run)) = waiting.and_then(|id| self.job_and_run(id)) {
            job.state = JobState::Running;
            job.summary = String::new();
            run.nudged = false;
            self.put_job(job, run, None);
        }
    }

    /// A session of a job has nothing left to do. Returns whether that is dealt with: the user
    /// is not told about it as a finished turn. `clean`: the turn was neither interrupted nor
    /// ended by an error.
    pub(crate) fn job_turn_ended(&mut self, agent: &AgentId, clean: bool) -> bool {
        let Some(kind) = self.agents.rows.get(agent).map(|r| r.agent.kind) else {
            return false;
        };
        if !matches!(kind, AgentKind::Area | AgentKind::Reviewer) {
            return false;
        }
        let Ok((id, _, _)) = self.stage_of(agent) else {
            return true;
        };
        let Some((job, mut run)) = self.job_and_run(id) else {
            return true;
        };
        let asked =
            self.activity.inbox.values().any(|p| {
                p.item.agent == *agent && matches!(p.item.kind, InboxKind::Question { .. })
            });
        if job.state == JobState::Waiting || asked {
            return true;
        }
        if clean && !run.nudged {
            run.nudged = true;
            self.agents.areas.runs.insert(id, run);
            self.send_note(agent, NUDGE);
            return true;
        }
        if kind == AgentKind::Reviewer {
            self.end_session(agent, GIVE_UP);
            self.stop_job(id, "the reviewer ended without a result", "");
            return true;
        }
        false
    }

    /// A session of a job has ended. `expected`: Dovetail ended it.
    pub(crate) fn job_session_ended(&mut self, agent: &AgentId, expected: bool) {
        if self.quitting.is_some() {
            return;
        }
        let Some(kind) = self.agents.rows.get(agent).map(|r| r.agent.kind) else {
            return;
        };
        if !matches!(kind, AgentKind::Area | AgentKind::Reviewer) {
            return;
        }
        if expected && kind == AgentKind::Reviewer {
            self.closed(agent);
        }
        let Some(job) = self.agents.areas.active().cloned() else {
            return self.areas_off();
        };
        let own = match kind {
            AgentKind::Reviewer => job.stage == Some(Stage::Review),
            _ => area_agent(job.area) == *agent && job.stage != Some(Stage::Review),
        };
        if !expected && own && job.state == JobState::Running {
            self.stop_job(job.id, "its session ended unexpectedly", "");
        }
        self.advance(job.id);
    }

    /// After a restart: a job cut off between two sessions goes on; one whose turn was cut off
    /// waits, as a slice does.
    pub(crate) fn restore_jobs(&mut self) {
        self.areas_off();
        let Some(job) = self.agents.areas.active().cloned() else {
            return;
        };
        if job.state != JobState::Running {
            return;
        }
        let pending = self
            .agents
            .areas
            .runs
            .get(&job.id)
            .is_some_and(|r| r.pending.is_some());
        if pending {
            self.advance(job.id);
        } else {
            self.stop_job(job.id, "it was cut off by a restart", "");
        }
    }
}

fn stopped(job: &Job, area: &str, why: &str, page: &str) -> String {
    let page = page.trim();
    let gap = if page.is_empty() { "" } else { "\n\n" };
    format!(
        "job {} of area {area} on task #{} has stopped in the stage {}: {why}{gap}{page}\n\nAnswer \
         it with `areas_decide_job`; bring the user in if only they can say.",
        job.id.0,
        job.task.0,
        job.stage.map_or("before the first", Stage::as_str),
    )
}
