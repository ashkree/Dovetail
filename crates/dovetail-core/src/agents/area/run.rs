//! How a job runs (ADR 0040): it waits for its turn, gets the project's code copy, and goes
//! through its stages. Dovetail moves it on; the sessions only say how their stage ended.
//!
//! What the next session has to be told is stored with the job first ([`JobRun::pending`]) and
//! sent by [`Core::advance`] once nothing stands in the way: the copy is ready and the other
//! session of the job has ended. So a job cut off between two sessions goes on from there, and
//! only one session at a time ever has the copy. Which copy that is, and whose turn it is, is in
//! [`super::pool`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::InboxKind;
use dovetail_api::agents::agent::{AgentId, AgentKind, AgentStatus, WorktreeRef};
use dovetail_api::agents::conversation::{Attachment, EntryKind};
use dovetail_api::area::{
    Area, AreaId, Job, JobId, JobState, MAX_SENT_BACK, PassedStage, Stage, StageResult, area_agent,
    reviewed_job, reviewer_agent,
};
use dovetail_api::model::DriverKind;
use dovetail_api::task::{TaskChange, TaskStatus};
use dovetail_tools::SocketResponseBody;
use dovetail_tools::coordination::FinishStage;
use tokio::sync::oneshot;

use super::builds::{Landing, Unmerged};
use super::pool::Giving;
use super::{AreaError, JobRun, Merge, check_notes, prompts};
use crate::agents::{DEFAULT_WORKER_MODEL, new_agent};
use crate::code::copies;
use crate::engine::{COORDINATOR, Core, Input};
use crate::mcp::tools::{error, ok};
use crate::projects;
use crate::storage::{AgentRow, ModelChoice, now_ms};
use crate::worktree::{self, WorktreeError};

/// How long a session whose stage is over gets to finish its turn before it is stopped.
const HAND_OVER: Duration = Duration::from_secs(60);
/// How long a session gets when its job is given up.
pub(super) const GIVE_UP: Duration = Duration::from_secs(3);

const NUDGE: &str = "Your turn ended, but your stage has not. If it is done, or you cannot go on, \
                     end it with `coordination_finish_stage`; otherwise go on.";

/// A stage somebody said is done, while its code copy is looked at.
pub(crate) struct StageCheck {
    agent: AgentId,
    job: JobId,
    finish: FinishStage,
    reply: oneshot::Sender<SocketResponseBody>,
    found: Result<Checked, WorktreeError>,
}

/// What was found in a job's code copy.
struct Checked {
    held: copies::Held,
    /// The job has commits of its own.
    has_commits: bool,
    /// The branch a job of a large build has to land on.
    onto: Option<String>,
    /// The tip of that branch, when the work is on it.
    landed: Option<String>,
}

impl Core {
    pub(super) async fn begin_job(&mut self, mut job: Job) {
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
        job.stage = job.stages.first().cloned();
        let task = self.task(job.task).await;
        let found = self.repo_of_job(&run);
        let agent = area_agent(area.id);
        let mut worktree = None;
        if let Some((repo, true)) = &found {
            let slug = projects::slug(&area.name);
            let branch = job
                .branch
                .clone()
                .unwrap_or_else(|| worktree::branch_name(&format!("{slug}-{}", job.id.0)));
            job.branch = Some(branch.clone());
            if let Some(copy) = self.free_copy(&repo.path) {
                worktree = Some(WorktreeRef { path: copy, branch });
            }
        }
        run.pending = Some(match &job.stage {
            Some(Stage::Review) => self.whole_review_prompt(&job).await,
            None | Some(Stage::Land) => {
                prompts::land_good(self.prompts(), &job, task.as_ref(), &area)
            }
            Some(stage) => prompts::first(
                self.prompts(),
                &job,
                stage,
                task.as_ref(),
                &self.session_name(COORDINATOR),
                self.tried_build_of(&job).is_some(),
            ),
        });
        if let Err(e) = self.build_starts(&job).await {
            return self.fail(e);
        }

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
        row.agent.driver = run.driver;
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

        if let Some(task) = task.as_ref().filter(|_| !job.reviews_the_whole()) {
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
    pub(super) fn put_job(&mut self, job: Job, run: JobRun, passed: Option<PassedStage>) {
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

    pub(super) fn job_and_run(&self, id: JobId) -> Option<(Job, JobRun)> {
        let areas = &self.agents.areas;
        Some((areas.job(id)?.clone(), areas.runs.get(&id)?.clone()))
    }

    // --- moving on ---

    /// Gives the session of the job's stage what it has to be told, once nothing is in the way.
    pub(super) fn advance(&mut self, id: JobId) {
        let Some((job, run)) = self.job_and_run(id) else {
            return;
        };
        let (Some(stage), Some(text)) = (job.stage.clone(), run.pending.clone()) else {
            return;
        };
        if job.state != JobState::Running
            || self.quitting.is_some()
            || self.agents.areas.busy.contains(&job.area)
        {
            return;
        }
        // A session that still runs in the copy: its end calls this again.
        let agent = area_agent(job.area);
        let in_the_way = self.sessions_of(job.area).iter().any(|other| {
            let stopping = self.sessions.live.get(other).is_some_and(|l| l.stopping);
            *other != agent || stopping || stage.is_review()
        });
        if in_the_way {
            return;
        }
        let Some((repo, git)) = self.repo_of_job(&run) else {
            return self.stop_job(id, "its repo is not in the project any more", "");
        };
        if git {
            let Some(copy) = self.copy_of(job.area) else {
                return self.take_copy(job, run, &repo.path);
            };
            if !run.placed || !copy.join(".git").exists() {
                return self.prepare_copy(&job, &run, repo, copy);
            }
        }
        let agent = if stage.is_review() {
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
        let folder = self.agents.rows.get(&area_agent(job.area));
        let folder = folder
            .map(|r| self.session_cwd(&r.agent))
            .unwrap_or_default();
        let text = text.replace(prompts::FOLDER, &folder.display().to_string());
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

    /// Gives a job that lost its code copy another one. With none free it says so, and
    /// [`Self::start_next_job`] tries again.
    fn take_copy(&mut self, mut job: Job, run: JobRun, repo: &Path) {
        let id = job.id;
        let free = self.free_copy(repo);
        let summary = if free.is_some() {
            ""
        } else {
            "It waits for a free code copy"
        };
        if job.summary != summary {
            job.summary = summary.into();
            self.put_job(job.clone(), run, None);
        }
        if let (Some(path), Some(branch)) = (free, job.branch) {
            self.update_agent(&area_agent(job.area), |row| {
                row.agent.worktree = Some(WorktreeRef { path, branch });
            });
            self.advance(id);
        }
    }

    /// A reviewer is new for every review: it has seen nothing but what it is given.
    fn new_reviewer(&mut self, job: &Job, run: &JobRun) -> AgentId {
        self.close_reviewers(job.area);
        let area = area_agent(job.area);
        let id = reviewer_agent(job.id, now_ms());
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
            // Only Claude Code holds a reviewer to reading.
            model_choice: Some(match run.driver {
                DriverKind::Claude => run.model.clone(),
                _ => ModelChoice {
                    model: DEFAULT_WORKER_MODEL.to_owned(),
                    effort: None,
                },
            }),
            repo: run.repo,
        };
        self.agents.rows.insert(id.clone(), row);
        self.save_agent(&id);
        id
    }

    /// Forgets the reviewers of `area` that do not run any more.
    pub(super) fn close_reviewers(&mut self, area: AreaId) {
        let done: Vec<AgentId> = self
            .agents
            .rows
            .values()
            .filter(|r| r.agent.kind == AgentKind::Reviewer)
            .map(|r| r.agent.id.clone())
            .filter(|id| !self.sessions.live.contains_key(id))
            .filter(|id| self.reviews_for(id).is_none_or(|a| a == area))
            .collect();
        for id in done {
            self.closed(&id);
        }
    }

    /// Lets a session finish its turn and end. What comes next waits for its exit.
    pub(super) fn end_session(&mut self, agent: &AgentId, grace: Duration) {
        if let Some(live) = self.sessions.live.get_mut(agent) {
            live.stopping = true;
            live.session.shutdown(grace);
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
            let problem = if self.is_helper(agent) {
                None
            } else if finish.notes.trim().is_empty() {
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
            !stage.is_review() && finish.result == StageResult::Pass,
        ) else {
            let answer = self.end_stage(agent, id, finish, None).await;
            let _ = reply.send(answer);
            return;
        };
        let job = self.agents.areas.job(id);
        let onto = job
            .filter(|_| stage == Stage::Land)
            .and_then(|j| self.lands_on(j));
        if let Some(area) = job.map(|j| j.area) {
            self.agents.areas.busy.insert(area);
        }
        let inputs = self.inputs.clone();
        let agent = agent.clone();
        tokio::task::spawn_blocking(move || {
            let look = || {
                Ok(Checked {
                    held: copies::held(&folder)?,
                    has_commits: copies::has_commits(&folder, &base)?,
                    landed: match &onto {
                        Some(onto) => copies::landed_on(&folder, onto)?,
                        None => None,
                    },
                    onto,
                })
            };
            let found = look();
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
        let job = match row.agent.kind {
            AgentKind::Reviewer => reviewed_job(agent).and_then(|id| self.agents.areas.job(id)),
            _ => self.agents.areas.of_agent(agent).and_then(Area::active_job),
        };
        let job = job.filter(|j| j.state.is_active()).ok_or(none)?;
        let stage = job.stage.clone().ok_or(none)?;
        let ending = self.sessions.live.get(agent).is_none_or(|l| l.stopping);
        let own = match row.agent.kind {
            AgentKind::Area => !stage.is_review(),
            AgentKind::Reviewer => stage.is_review(),
            _ => false,
        };
        if !own || ending {
            return Err(none);
        }
        if self.agents.areas.busy.contains(&job.area) {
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
        let area = self.agents.areas.job(job).map(|j| j.area);
        if let Some(area) = area {
            self.agents.areas.busy.remove(&area);
        }
        let stage = match self.stage_of(&agent) {
            Ok((id, stage, _)) if id == job => stage,
            _ => {
                let _ = reply.send(error("the job was stopped: end your turn"));
                return self.areas_off();
            }
        };
        let answer = match found {
            Err(e) => error(format!("your code copy could not be checked: {e}")),
            Ok(Checked { held, .. }) if !held.uncommitted.is_empty() => error(format!(
                "not everything is committed: {}. Commit what belongs to the job, remove the \
                 rest, and end the stage again.",
                held.uncommitted.join(", ")
            )),
            Ok(Checked { held, .. }) if !held.on_branch => error(
                "your last commits are on no branch, so they would be lost. Put them on your \
                 branch and end the stage again.",
            ),
            Ok(Checked {
                has_commits: false, ..
            }) if stage == Stage::Build => error(
                "there are no commits on your branch. Commit your work; if there was nothing to \
                 change, end the stage as `blocked` and say why.",
            ),
            Ok(Checked {
                onto: Some(onto),
                landed: None,
                ..
            }) => error(format!(
                "your commits are not on the build's branch `{onto}` yet. Rebase on it, run \
                 `git push . HEAD:{onto}`, and end the stage again."
            )),
            Ok(Checked { held, landed, .. }) => {
                let commit = landed.unwrap_or(held.commit);
                self.end_stage(&agent, job, finish, Some(commit)).await
            }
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
        let Some(stage) = job.stage.clone() else {
            return error("you have no stage to end: end your turn");
        };
        let why = finish.why.trim().to_owned();
        let page = finish.page.trim().to_owned();
        let commit = commit.or_else(|| job.passed.iter().rev().find_map(|p| p.commit.clone()));
        let passed = PassedStage {
            stage: stage.clone(),
            result: finish.result,
            why: why.clone(),
            page: page.clone(),
            commit,
            at_ms: now_ms(),
        };
        self.agents.areas.giving.remove(&job.area);
        job.passed.push(passed.clone());
        job.state = JobState::Running;
        job.summary = String::new();
        run.nudged = false;
        if stage == Stage::Build && finish.result == StageResult::Pass {
            run.to_try = finish.to_try.trim().to_owned();
        }
        let task = self.task(job.task).await;
        let next = job
            .stages
            .iter()
            .position(|s| *s == stage)
            .and_then(|at| job.stages.get(at + 1))
            .cloned();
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
                told = Some(stopped(&job, &self.worker_of(&job), &why, &page));
                ends = stage.is_review();
                if !ends {
                    answer = "The job waits for an answer, which arrives as a message. End your \
                              turn now."
                        .into();
                }
            }
            // What the review of a whole build finds is a job of its own.
            (StageResult::Back, _) if job.reviews_the_whole() => {
                job.stage = None;
                job.state = JobState::Done;
                job.summary = why.clone();
                job.finished_ms = Some(now_ms());
                told = Some(format!(
                    "the review of the whole build found something: {why}\n\n{page}\n\nDovetail \
                     gives it to area {} as one more job.",
                    self.area_name_of(&job)
                ));
            }
            (StageResult::Back, _) => {
                job.stage = Some(Stage::Build);
                run.pending = Some(prompts::fix(&job, &why, &page));
                let backs = job
                    .passed
                    .iter()
                    .filter(|p| p.stage.is_review() && p.result == StageResult::Back)
                    .count();
                if backs >= MAX_SENT_BACK as usize {
                    job.state = JobState::Waiting;
                    job.summary = format!("Reviews sent it back {backs} times: {why}");
                    let why = job.summary.clone();
                    told = Some(stopped(&job, &self.worker_of(&job), &why, &page));
                }
            }
            (StageResult::Pass, Some(next)) if next.is_review() => {
                run.pending = Some(self.review_prompt(&job, &next, &run, task.as_ref()));
                job.stage = Some(next);
                if !stage.is_review() {
                    answer = "Your stage is over: a fresh reviewer checks the work now. End your \
                              turn; you hear from Dovetail when that is done."
                        .into();
                }
            }
            (StageResult::Pass, Some(next)) => {
                let does = self.work_prompt(&job, &next);
                job.stage = Some(next);
                if stage.is_review() {
                    run.pending = Some(format!("{}{does}", prompts::reviewed(&job)));
                } else {
                    // The same session goes on at once.
                    ends = false;
                    answer = does;
                }
            }
            (StageResult::Pass, None) => {
                job.stage = None;
                job.state = JobState::Done;
                job.summary = why.clone();
                job.finished_ms = Some(now_ms());
                if stage == Stage::Land {
                    let kept = self.agents.areas.all.get(&job.area).filter(|a| !a.helper);
                    area = kept.cloned().map(|mut a| {
                        a.notes = finish.notes.trim().to_owned();
                        a
                    });
                    let on_the_builds_branch = self.lands_on(&job).is_some();
                    landing = self
                        .repo_of_job(&run)
                        .filter(|_| !on_the_builds_branch)
                        .map(|(repo, _)| self.landing(&repo));
                    run.merge = (landing == Some(Landing::PullRequest)).then_some(Merge::Waits);
                }
                told = Some(if job.reviews_the_whole() {
                    format!("a fresh reviewer passed the whole build: {why}\n\n{page}")
                } else {
                    format!(
                        "job {} of {} on task #{} is finished: {why}\n\n{page}\n\n{}Its branch: {}.{}",
                        id.0,
                        self.worker_of(&job),
                        job.task.0,
                        if job.stages.iter().any(Stage::is_review) {
                            "A fresh reviewer passed it. "
                        } else if job.stages == [Stage::Land] {
                            ""
                        } else {
                            "Its size has no review. "
                        },
                        job.branch.as_deref().unwrap_or("none"),
                        if self.is_helper(agent) {
                            ""
                        } else {
                            " The area is off again."
                        },
                    )
                });
                answer = if area.is_some() {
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
                stage.name(),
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
        let whole = job.reviews_the_whole();
        self.agents
            .areas
            .unmerged
            .extend(Unmerged::new(&job, &run).filter(|_| run.merge.is_some()));
        self.keep_job(job, run);
        if ends {
            self.end_session(agent, HAND_OVER);
        }
        if done
            && !whole
            && let Some(task) = &task
            && task.status == TaskStatus::InProgress
        {
            self.update_task(task.id, vec![TaskChange::Status(TaskStatus::Review)])
                .await;
        }
        if let Some(mut told) = told {
            // A build says it when all of it is there.
            if done && build.is_none() && landing == Some(Landing::Main) {
                told.push_str(&self.product_reminder());
            }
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

    pub(crate) fn prompts(&self) -> prompts::Prompts<'_> {
        prompts::Prompts {
            paths: &self.paths,
            pipeline: &self.pipeline,
        }
    }

    /// What the area of `job` is told for `stage`, when it goes on with it.
    fn work_prompt(&self, job: &Job, stage: &Stage) -> String {
        if *stage != Stage::Land {
            let tried = self.tried_build_of(job).is_some();
            return prompts::work_stage(self.prompts(), stage, tried);
        }
        let area = self.agents.areas.all.get(&job.area);
        let onto = self.lands_on(job);
        prompts::land(self.prompts(), job, area, onto.as_deref())
    }

    fn review_prompt(
        &self,
        job: &Job,
        stage: &Stage,
        run: &JobRun,
        task: Option<&dovetail_api::task::Task>,
    ) -> String {
        let earlier = job
            .passed
            .iter()
            .rev()
            .find(|p| p.stage == *stage && p.result == StageResult::Back)
            .map(|p| p.page.as_str());
        prompts::review(
            self.prompts(),
            job,
            stage,
            task,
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

    /// Who does `job`, as the coordinator is told.
    pub(super) fn worker_of(&self, job: &Job) -> String {
        let name = self.area_name_of(job);
        match self.agents.areas.all.get(&job.area) {
            Some(a) if a.helper => name,
            _ => format!("area {name}"),
        }
    }

    /// Whether `agent` is a helper, which has no notes to keep.
    pub(crate) fn is_helper(&self, agent: &AgentId) -> bool {
        self.agents.areas.of_agent(agent).is_some_and(|a| a.helper)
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
    pub(super) fn stop_job(&mut self, id: JobId, why: &str, page: &str) {
        let Some((mut job, run)) = self.job_and_run(id) else {
            return;
        };
        job.state = JobState::Waiting;
        job.summary = why.to_owned();
        let text = stopped(&job, &self.worker_of(&job), why, page);
        self.put_job(job, run, None);
        self.tell_coordinator(text);
    }

    /// A stopped job goes on in its stage, with `message`.
    pub(super) async fn go_on(&mut self, id: JobId, message: &str) -> Result<(), AreaError> {
        let (mut job, mut run) = self.job_and_run(id).ok_or(AreaError::NoJob(id.0))?;
        if job.state != JobState::Waiting {
            return Err(AreaError::NotStopped(id.0));
        }
        // It keeps its code copy, unless that is on its way to another job already.
        if self.agents.areas.giving.get(&job.area) != Some(&Giving::Ending) {
            self.agents.areas.giving.remove(&job.area);
        }
        // The copy is looked at again, and asked about again if it still holds unsaved work.
        self.withdraw_copy_question(id, "the job goes on");
        let message = message.trim();
        let reviewed = job.stage.clone().filter(Stage::is_review);
        let before = match run.pending.take() {
            Some(pending) => Some(pending),
            // The reviewer it had is gone: a fresh one starts over.
            None if job.reviews_the_whole() => {
                let text = self.whole_review_prompt(&job).await;
                Some(match &run.base {
                    Some(base) => text.replace(prompts::BASE, base),
                    None => text,
                })
            }
            None => match &reviewed {
                Some(stage) => {
                    let task = self.task(job.task).await;
                    Some(self.review_prompt(&job, stage, &run, task.as_ref()))
                }
                None => None,
            },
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

    /// Somebody gives a job up. No stage of a build is left out that way.
    pub(super) async fn give_up_job(&mut self, id: JobId, why: &str) -> Result<(), AreaError> {
        let job = self.agents.areas.job(id);
        if job.is_some_and(|j| j.state.is_open() && j.reviews_the_whole()) {
            return Err(AreaError::WholeReview(id.0));
        }
        self.drop_job(id, why).await
    }

    /// Gives a job up. Its branch stays, and what is not committed stays in the copy.
    pub(crate) async fn drop_job(&mut self, id: JobId, why: &str) -> Result<(), AreaError> {
        let (mut job, mut run) = self.job_and_run(id).ok_or(AreaError::NoJob(id.0))?;
        let was_active = job.state.is_active();
        let area = job.area;
        job.state = JobState::Dropped;
        job.stage = None;
        job.summary = why.to_owned();
        job.finished_ms = Some(now_ms());
        run.pending = None;
        self.db
            .save_job(job.clone(), run.clone(), None, None)
            .await?;
        let agent = area_agent(job.area);
        self.activity(
            ActivityKind::Lifecycle,
            Some(&agent),
            format!("job {} {why}", id.0),
        );
        let build = job.build;
        self.keep_job(job, run);
        if was_active {
            // Its copy goes back the usual way now, once its session has ended.
            self.agents.areas.giving.remove(&area);
            self.withdraw_copy_question(id, "the job was given up");
            for session in self.sessions_of(area) {
                self.end_session(&session, GIVE_UP);
            }
            self.area_off(area);
        } else {
            self.close_helper(area);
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

    /// Whether area `agent`'s session may run: it has a job and the code copy for it, and no
    /// reviewer works there.
    pub(crate) fn area_may_run(&self, agent: &AgentId) -> bool {
        self.agents
            .areas
            .of_agent(agent)
            .and_then(|a| a.active_job())
            .is_some_and(|j| !j.is_reviewed() && !self.lacks_copy(j))
    }

    /// Whether `agent` is an area that gave its code copy to another job, or gives it now.
    pub(crate) fn area_lacks_copy(&self, agent: &AgentId) -> bool {
        let Some(area) = self.agents.areas.of_agent(agent) else {
            return false;
        };
        self.agents.areas.giving.get(&area.id) == Some(&Giving::Ending)
            || area.active_job().is_some_and(|j| self.lacks_copy(j))
    }

    /// Keeps words for area `agent` until its job has a code copy again. Returns `false` when its
    /// session can take them now, or when a review is due: a reviewer is not told what the area
    /// asked.
    pub(crate) fn say_later(&mut self, agent: &AgentId, text: &str) -> bool {
        if !self.area_lacks_copy(agent) {
            return false;
        }
        let area = self.agents.areas.of_agent(agent);
        let waiting = area.and_then(Area::active_job);
        let waiting = waiting.filter(|j| !j.is_reviewed()).map(|j| j.id);
        let Some((mut job, mut run)) = waiting.and_then(|id| self.job_and_run(id)) else {
            return false;
        };
        run.pending = Some(match run.pending.take() {
            Some(before) => format!("{before}\n\n{text}"),
            None => text.to_owned(),
        });
        job.state = JobState::Running;
        job.summary = String::new();
        let id = job.id;
        self.put_job(job, run, None);
        self.advance(id);
        true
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
        let reviewed = job.is_reviewed();
        let pending = self
            .agents
            .areas
            .runs
            .get(&id)
            .is_some_and(|r| r.pending.is_some());
        if !reviewed && !pending && !self.area_lacks_copy(agent) {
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
        let Some(area) = self.agents.areas.of_agent(agent) else {
            return;
        };
        // Told to commit, it still waits for its answer.
        if self.agents.areas.giving.get(&area.id) == Some(&Giving::Asking) {
            return;
        }
        let waiting = area
            .active_job()
            .filter(|j| j.state == JobState::Waiting)
            .map(|j| j.id);
        let area = area.id;
        self.agents.areas.giving.remove(&area);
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
        let Some((mut job, mut run)) = self.job_and_run(id) else {
            return true;
        };
        if self.gave_what_it_could(job.area) {
            return true;
        }
        let asked =
            self.activity.inbox.values().any(|p| {
                p.item.agent == *agent && matches!(p.item.kind, InboxKind::Question { .. })
            });
        if asked && kind == AgentKind::Area && job.state == JobState::Running {
            // It waits as one that is blocked does, so another job can have its code copy.
            job.state = JobState::Waiting;
            job.summary = "It waits for your answer".into();
            self.put_job(job, run, None);
            return true;
        }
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
        let reviews_for = self.reviews_for(agent);
        if expected && kind == AgentKind::Reviewer {
            self.closed(agent);
        }
        let area = match kind {
            AgentKind::Reviewer => reviews_for,
            _ => self.agents.areas.of_agent(agent).map(|a| a.id),
        };
        let Some(area) = area else {
            return self.areas_off();
        };
        if self.gave_what_it_could(area) {
            return;
        }
        let Some((job, _)) = self.active_job_of(area).and_then(|id| self.job_and_run(id)) else {
            return self.area_off(area);
        };
        let own = match kind {
            AgentKind::Reviewer => job.is_reviewed(),
            _ => !job.is_reviewed(),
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
        let running: Vec<JobId> = self
            .agents
            .areas
            .active()
            .filter(|j| j.state == JobState::Running)
            .map(|j| j.id)
            .collect();
        for id in running {
            let run = self.agents.areas.runs.get(&id);
            if run.is_some_and(|r| r.pending.is_some()) {
                self.advance(id);
            } else {
                self.stop_job(id, "it was cut off by a restart", "");
            }
        }
    }
}

fn stopped(job: &Job, worker: &str, why: &str, page: &str) -> String {
    let page = page.trim();
    let gap = if page.is_empty() { "" } else { "\n\n" };
    format!(
        "job {} of {worker} on task #{} has stopped in the stage {}: {why}{gap}{page}\n\nAnswer \
         it with `areas_decide_job`; bring the user in if only they can say.",
        job.id.0,
        job.task.0,
        job.stage.as_ref().map_or("before the first", Stage::name),
    )
}
