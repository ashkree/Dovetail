//! Whose turn it is, and with which code copy (ADR 0038 point 7, ADR 0040).
//!
//! A copy is taken while the stored row of an area names it, from before its job is given it until
//! it was handed back, so who has which copy outlives a crash. What the user tries takes one too.
//! [`Core::start_next_job`] runs after everything the core does: it starts whatever the limits
//! ([`crate::config::Limits`]) leave room for.
//!
//! An area that waits for an answer keeps its copy until another job needs it. Then it commits
//! what it has, its session ends, and the copy is handed back ([`Giving`]). When the answer comes,
//! the job gets a copy again, maybe another one, and goes on with its branch and its chat.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dovetail_api::activity::inbox::{InboxKind, REMOVE_WORKTREE_PERMISSION};
use dovetail_api::agents::agent::{AgentId, AgentKind, AgentStatus, WorktreeRef};
use dovetail_api::agents::conversation::EntryKind;
use dovetail_api::area::{Area, AreaId, Job, JobId, JobState, Stage, area_agent, reviewed_job};
use dovetail_api::effort::BuildId;
use dovetail_api::task::TaskId;
use serde_json::json;

use super::run::GIVE_UP;
use super::{JobRun, prompts};
use crate::activity::inbox::Waiter;
use crate::code::copies;
use crate::engine::{Core, Input};
use crate::projects::{self, Repo};
use crate::worktree::{self, WorktreeError};

const COMMIT: &str = "You wait for an answer, and another job needs your code copy. Commit what \
                      you have to your branch now, also when it is not finished, and do nothing \
                      else. Then end your turn. When the answer comes you go on, maybe in another \
                      code copy, on the same branch.";

/// How far an area that waits is with giving its code copy to another job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Giving {
    /// The copy is looked at. `asked`: the area was told to commit already.
    Looking { asked: bool },
    /// The area is being told to commit.
    Asking,
    /// It was told, and has not ended its turn yet.
    Asked,
    /// Its work is saved and its session ends.
    Ending,
    /// It keeps the copy: its work could not be saved.
    Kept,
}

/// What a job waits for before it can start.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Turn {
    /// Its area is at another job.
    Area,
    /// Too much runs already.
    Place,
    /// As many builds are worked on as may be.
    Build,
    /// The build's job on this task.
    Task(TaskId),
    /// The other job in a folder that has no copies.
    Folder,
    /// A free code copy.
    Copy,
}

impl Turn {
    fn words(&self) -> String {
        match self {
            Turn::Area => "its area has finished the job before it".into(),
            Turn::Place => "one of the workers that run now has finished".into(),
            Turn::Build => "a build before it is finished or waits to be tried".into(),
            Turn::Task(task) => format!("the job on task #{} is finished", task.0),
            Turn::Folder => "the other job in its folder is finished".into(),
            Turn::Copy => "a code copy is free".into(),
        }
    }
}

impl Core {
    // --- who is on ---

    /// The running sessions of `area`: its own and its reviewers', also ones that are ending.
    pub(super) fn sessions_of(&self, area: AreaId) -> Vec<AgentId> {
        let own = area_agent(area);
        let mut live: Vec<AgentId> = self.sessions.live.keys().cloned().collect();
        live.retain(|id| *id == own || self.reviews_for(id) == Some(area));
        live
    }

    /// The area whose work the reviewer `agent` checks.
    pub(super) fn reviews_for(&self, agent: &AgentId) -> Option<AreaId> {
        Some(self.agents.areas.job(reviewed_job(agent)?)?.area)
    }

    /// The code copy `area` has.
    pub(super) fn copy_of(&self, area: AreaId) -> Option<PathBuf> {
        let row = self.agents.rows.get(&area_agent(area))?;
        row.agent.worktree.as_ref().map(|w| w.path.clone())
    }

    fn is_on(&self, area: &Area) -> bool {
        area.active_job().is_some()
            || self.agents.areas.busy.contains(&area.id)
            || self.copy_of(area.id).is_some()
            || !self.sessions_of(area.id).is_empty()
    }

    /// How many areas are on, also ones that are only ending.
    pub(crate) fn areas_on(&self) -> usize {
        let areas = self.agents.areas.all.values();
        areas.filter(|a| self.is_on(a)).count()
    }

    /// A copy of `repo` nobody has, if one more may be in use.
    pub(super) fn free_copy(&self, repo: &Path) -> Option<PathBuf> {
        let areas = &self.agents.areas;
        let mut used: BTreeSet<PathBuf> =
            areas.all.keys().filter_map(|a| self.copy_of(*a)).collect();
        used.extend(areas.tried_copy());
        if used.len() >= self.config.limits().copies {
            return None;
        }
        let limit = self.config.limits().copies;
        let free = |n: &usize| !used.contains(&copies::copy_path(repo, *n));
        // One that holds unsaved work of an earlier job only when there is no other.
        let clean = (1..=limit)
            .filter(free)
            .find(|n| !areas.unsaved.contains(&copies::copy_path(repo, *n)));
        let n = clean.or_else(|| (1..).find(free))?;
        Some(copies::copy_path(repo, n))
    }

    /// The repo a job works in, and whether it has git.
    pub(super) fn repo_of_job(&self, run: &JobRun) -> Option<(Repo, bool)> {
        let repo = self.tracking.project.repo(run.repo)?;
        let git = !repo.is_folder() && projects::has_git(&repo.path);
        Some((repo, git))
    }

    /// Whether a job works in the folder `repo` itself, which has no copies.
    pub(super) fn folder_in_use(&self, repo: &Repo) -> bool {
        self.agents.areas.active().any(|j| {
            let run = self.agents.areas.runs.get(&j.id);
            run.is_some_and(|r| {
                self.repo_of_job(r)
                    .is_some_and(|(at, _)| at.path == repo.path)
            })
        })
    }

    // --- the queue ---

    /// The jobs that wait for their turn, the next one first: small work nobody planned, then the
    /// builds that have begun, then the others in the user's order.
    fn job_queue(&self) -> Vec<Job> {
        let jobs = self.agents.areas.all.values().flat_map(|a| &a.jobs);
        let mut queue: Vec<Job> = jobs
            .filter(|j| j.state == JobState::Queued)
            .cloned()
            .collect();
        queue.sort_by_key(|j| {
            let build = j.build.and_then(|b| self.build(b).ok()).map(|(_, b)| b);
            (build.map(|b| (!b.started, b.place)), j.id)
        });
        queue
    }

    /// What a queued job has to wait for, but for the jobs it depends on.
    fn waits_for(&self, job: &Job) -> Option<Turn> {
        let areas = &self.agents.areas;
        let limits = self.config.limits();
        if areas.all.get(&job.area).is_some_and(|a| self.is_on(a)) {
            return Some(Turn::Area);
        }
        // A slice from before helpers takes a place while it is at work, not between its turns.
        let slices = self.agents.rows.values().filter(|r| {
            r.agent.kind == AgentKind::Slice
                && self.sessions.live.contains_key(&r.agent.id)
                && !matches!(
                    r.agent.status,
                    AgentStatus::Idle | AgentStatus::Done | AgentStatus::Error
                )
        });
        if self.areas_on() + slices.count() >= limits.areas_on {
            return Some(Turn::Place);
        }
        if let Some(build) = job.build {
            let at_work: BTreeSet<BuildId> = areas.active().filter_map(|j| j.build).collect();
            if !at_work.contains(&build) && at_work.len() >= limits.builds {
                return Some(Turn::Build);
            }
        }
        // One whose repo is gone starts, and stops with the reason.
        match self.repo_of_job(areas.runs.get(&job.id)?)? {
            (repo, true) => self.free_copy(&repo.path).is_none().then_some(Turn::Copy),
            (repo, false) => self.folder_in_use(&repo).then_some(Turn::Folder),
        }
    }

    /// The task of its build that has to be finished before `job` starts: one its own task waits
    /// for.
    async fn waits_for_task(&self, job: &Job) -> Option<Turn> {
        let (_, build) = self.build(job.build?).ok()?;
        if !build.is_large() || job.reviews_the_whole() {
            return None;
        }
        for dep in self.task(job.task).await?.deps {
            if !build.does(dep) {
                continue;
            }
            let done = self.part_is_done(build.id, dep).await;
            if !done.unwrap_or_else(|e| {
                tracing::warn!("reading the jobs of a build: {e}");
                false
            }) {
                return Some(Turn::Task(dep));
            }
        }
        None
    }

    /// Why a job that was just given does not start now, in words; `None`: it does.
    pub(super) async fn why_job_waits(&self, job: &Job) -> Option<String> {
        let mut turn = self.waits_for(job);
        if turn.is_none() {
            turn = self.waits_for_task(job).await;
        }
        let queue = self.job_queue();
        let mut before = queue.iter().take_while(|j| j.id != job.id);
        if turn.is_none() && before.any(|j| self.waits_for(j).is_none()) {
            turn = Some(Turn::Place);
        }
        if turn == Some(Turn::Copy) && self.agents.areas.tried_copy().is_some() {
            return Some("the user has finished trying a build in the code copy".into());
        }
        turn.map(|t| t.words())
    }

    /// Starts every job whose turn it is. One under way that waits for a code copy comes first.
    pub(crate) async fn start_next_job(&mut self) {
        let mut wanted = false;
        let mut begun = BTreeSet::new();
        loop {
            let without: Vec<JobId> = self
                .agents
                .areas
                .active()
                .filter(|j| j.state == JobState::Running && self.lacks_copy(j))
                .map(|j| j.id)
                .collect();
            for id in without {
                self.advance(id);
                let job = self.agents.areas.job(id);
                wanted |= job.is_some_and(|j| self.lacks_copy(j));
            }
            let mut next = None;
            for job in self.job_queue() {
                let turn = self.waits_for(&job);
                if !matches!(turn, None | Some(Turn::Copy))
                    || self.waits_for_task(&job).await.is_some()
                {
                    continue;
                }
                if turn.is_none() {
                    next = Some(job);
                    break;
                }
                wanted = true;
            }
            match next {
                // One that could not begin is not tried again at once.
                Some(job) if begun.insert(job.id) => self.begin_job(job).await,
                _ => break,
            }
        }
        if wanted {
            self.want_copy();
        }
    }

    // --- getting a copy ---

    /// Whether a job under way has no code copy although it works in one.
    pub(super) fn lacks_copy(&self, job: &Job) -> bool {
        let run = self.agents.areas.runs.get(&job.id);
        self.copy_of(job.area).is_none()
            && run
                .and_then(|r| self.repo_of_job(r))
                .is_some_and(|(_, git)| git)
    }

    /// The branch a job lands on in place of the default branch: its build's own.
    pub(super) fn lands_on(&self, job: &Job) -> Option<String> {
        if job.stages == [Stage::Land] {
            return None;
        }
        self.build(job.build?).ok()?.1.branch
    }

    pub(super) fn prepare_copy(&mut self, job: &Job, run: &JobRun, repo: Repo, copy: PathBuf) {
        let Some(branch) = job.branch.clone() else {
            return;
        };
        self.agents.areas.busy.insert(job.area);
        self.update_agent(&area_agent(job.area), |row| {
            row.agent.status = AgentStatus::SettingUp;
        });
        let request = copies::PrepareRequest {
            project: self.tracking.project.key().to_owned(),
            recipe: self.recipe_for(&repo.name),
            repo: repo.path,
            copy,
            branch,
            first: run.base.is_none(),
            from: run.from.clone(),
            onto: self.lands_on(job),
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
        let Some(area) = self.agents.areas.job(id).map(|j| j.area) else {
            return;
        };
        self.agents.areas.busy.remove(&area);
        let Some((mut job, mut run)) = self.job_and_run(id) else {
            // Given up meanwhile.
            return self.area_off(area);
        };
        let agent = area_agent(area);
        self.refresh_status(&agent);
        match result {
            Ok(prepared) => {
                let moved = run.base.is_some() && !run.placed;
                let start = if job.reviews_the_whole() && self.lands_on(&job).is_some() {
                    // Everything on the build's branch, not only what came after its last job.
                    prepared.fork
                } else {
                    run.from.clone().unwrap_or(prepared.base)
                };
                if let Some(text) = &mut run.pending {
                    *text = text.replace(prompts::BASE, &start);
                    if let Some(was) = job.branch.as_ref().filter(|b| **b != prepared.branch) {
                        // Its name was taken: the area is told the one it has.
                        *text =
                            text.replace(&format!("`{was}`"), &format!("`{}`", prepared.branch));
                    }
                    // A reviewer is new, and is told where the work is.
                    if moved && !job.is_reviewed() {
                        *text = prompts::moved(&prepared.path, &prepared.branch, text);
                    }
                }
                self.agents.areas.unsaved.remove(&prepared.path);
                run.base = Some(start);
                run.placed = true;
                job.branch = Some(prepared.branch.clone());
                self.update_agent(&agent, |row| {
                    if let Some(worktree) = &mut row.agent.worktree {
                        worktree.branch = prepared.branch;
                    }
                });
                self.put_job(job, run, None);
                self.advance(id);
            }
            Err(WorktreeError::Unsafe(_)) if self.takes_other_copy(&job, &run) => {
                self.advance(id);
            }
            Err(WorktreeError::Unsafe(found)) => {
                self.raise_titled(
                    &agent,
                    InboxKind::Permission {
                        tool: REMOVE_WORKTREE_PERMISSION.into(),
                        input: json!({
                            "worktree": self.copy_of(area),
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

    /// The copy `job` got holds unsaved work of an earlier job: it takes another one if it may.
    fn takes_other_copy(&mut self, job: &Job, run: &JobRun) -> bool {
        let agent = area_agent(job.area);
        let (Some(copy), Some((repo, _))) = (self.copy_of(job.area), self.repo_of_job(run)) else {
            return false;
        };
        let row = self.agents.rows.get(&agent);
        let had = row.and_then(|r| r.agent.worktree.clone());
        self.agents.areas.unsaved.insert(copy);
        self.update_agent(&agent, |row| row.agent.worktree = None);
        let other = self.free_copy(&repo.path);
        let other = other.filter(|c| !self.agents.areas.unsaved.contains(c));
        let found = other.is_some();
        self.update_agent(&agent, |row| {
            row.agent.worktree = had.map(|was| WorktreeRef {
                path: other.unwrap_or(was.path),
                branch: was.branch,
            });
        });
        found
    }

    /// The user answered whether the unsaved work in the code copy may go.
    pub(crate) fn answer_discard_copy(&mut self, id: JobId, discard: bool) {
        let Some((mut job, run)) = self.job_and_run(id) else {
            return;
        };
        // Only the job that stopped for this may lose the copy: one that runs works in it.
        if job.state != JobState::Waiting || run.placed || !self.sessions_of(job.area).is_empty() {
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
        let Some(copy) = self.copy_of(job.area) else {
            return;
        };
        if !self.agents.areas.busy.insert(job.area) {
            return self.fail("the code copy is in use right now");
        }
        job.state = JobState::Running;
        job.summary = String::new();
        self.put_job(job, run, None);
        let (paths, inputs) = (self.paths.clone(), self.inputs.clone());
        let key = self.tracking.project.key().to_owned();
        tokio::task::spawn_blocking(move || {
            let name = copies::name_of(&copy);
            let result = worktree::remove(&paths, &key, &name, &copy, &repo.path, true);
            let _ = inputs.send(Input::CopyRemoved { job: id, result });
        });
    }

    /// The code copy a job stopped for was removed; it is made anew.
    pub(crate) fn on_copy_removed(&mut self, id: JobId, result: Result<(), WorktreeError>) {
        let Some(area) = self.agents.areas.job(id).map(|j| j.area) else {
            return;
        };
        self.agents.areas.busy.remove(&area);
        if !self.agents.areas.runs.contains_key(&id) {
            // Given up while its copy was being removed.
            return self.area_off(area);
        }
        match result {
            Ok(()) => self.advance(id),
            Err(e) => {
                self.stop_job(id, &format!("the code copy could not be removed: {e}"), "");
            }
        }
    }

    /// Takes back the question whether the unsaved work in the code copy may go.
    pub(super) fn withdraw_copy_question(&mut self, id: JobId, why: &str) {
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

    // --- giving it back ---

    /// Somebody needs a code copy and all are in use: an area that waits for an answer gives its
    /// own, unless one is on its way already.
    pub(super) fn want_copy(&mut self) {
        let areas = &self.agents.areas;
        let coming = areas.giving.values().any(|g| *g != Giving::Kept)
            || areas
                .all
                .values()
                .any(|a| a.active_job().is_none() && self.copy_of(a.id).is_some());
        if coming || self.quitting.is_some() {
            return;
        }
        let waiting = areas.active().find(|j| {
            j.state == JobState::Waiting
                && !areas.busy.contains(&j.area)
                && !areas.giving.contains_key(&j.area)
                && !self.locked(&area_agent(j.area))
                && self.copy_of(j.area).is_some()
        });
        if let Some(area) = waiting.map(|j| j.area) {
            self.look_at_copy(area, false);
        }
    }

    fn look_at_copy(&mut self, area: AreaId, asked: bool) {
        let Some(copy) = self.copy_of(area) else {
            return;
        };
        let looking = Giving::Looking { asked };
        self.agents.areas.giving.insert(area, looking);
        let inputs = self.inputs.clone();
        tokio::task::spawn_blocking(move || {
            // One that could not be made has nothing in it.
            let found = if copy.join(".git").exists() {
                copies::held(&copy)
            } else {
                Ok(copies::Held::nothing())
            };
            let _ = inputs.send(Input::CopyLooked { area, found });
        });
    }

    /// Whether `area` still waits for an answer; else it keeps its copy after all.
    fn still_gives(&mut self, area: AreaId) -> bool {
        let job = self.agents.areas.all.get(&area).and_then(Area::active_job);
        let waits = job.is_some_and(|j| j.state == JobState::Waiting);
        if !waits {
            self.agents.areas.giving.remove(&area);
        }
        waits
    }

    pub(crate) fn on_copy_looked(
        &mut self,
        area: AreaId,
        found: Result<copies::Held, WorktreeError>,
    ) {
        let Some(Giving::Looking { asked }) = self.agents.areas.giving.get(&area).copied() else {
            return;
        };
        if !self.still_gives(area) {
            return;
        }
        let saved = found.as_ref().is_ok_and(copies::Held::is_saved);
        if saved {
            self.agents.areas.giving.insert(area, Giving::Ending);
            for session in self.sessions_of(area) {
                self.end_session(&session, GIVE_UP);
            }
            return self.copy_given(area);
        }
        let runs = &self.agents.areas.runs;
        let active = self.active_job_of(area).and_then(|id| runs.get(&id));
        if !active.is_some_and(|r| r.placed) {
            // What is in there is not its own, and the user is asked about it.
            self.agents.areas.giving.insert(area, Giving::Kept);
            return;
        }
        if !asked && found.is_ok() {
            let agent = area_agent(area);
            self.agents.areas.giving.insert(area, Giving::Asking);
            let sent = self.send_text(
                &agent,
                COMMIT,
                EntryKind::ToAgent,
                format!("Dovetail: {COMMIT}"),
            );
            if sent.is_ok() {
                self.agents.areas.giving.insert(area, Giving::Asked);
                return;
            }
        }
        self.agents.areas.giving.insert(area, Giving::Kept);
        let job = self.agents.areas.all.get(&area).and_then(Area::active_job);
        if let Some(job) = job {
            self.tell_coordinator(format!(
                "job {} of {} waits for an answer and keeps its code copy, which another \
                 job needs: its work is not committed. Answer it with `areas_decide_job`.",
                job.id.0,
                self.worker_of(job)
            ));
        }
    }

    /// The area ended a turn, or its session. Returns whether that was about giving its copy.
    pub(super) fn gave_what_it_could(&mut self, area: AreaId) -> bool {
        match self.agents.areas.giving.get(&area) {
            Some(Giving::Asked) => {
                if self.still_gives(area) {
                    self.look_at_copy(area, true);
                }
                true
            }
            Some(Giving::Ending) => {
                self.copy_given(area);
                true
            }
            _ => false,
        }
    }

    /// Hands back the copy of an area that gives it, once its session has ended.
    fn copy_given(&mut self, area: AreaId) {
        if !self.sessions_of(area).is_empty() {
            return;
        }
        if self.still_gives(area) {
            self.hand_back(area);
        } else if let Some(id) = self.active_job_of(area) {
            self.advance(id);
        }
    }

    pub(super) fn active_job_of(&self, area: AreaId) -> Option<JobId> {
        let area = self.agents.areas.all.get(&area)?;
        area.active_job().map(|j| j.id)
    }

    fn hand_back(&mut self, area: AreaId) {
        let (Some(copy), Some(record)) = (self.copy_of(area), self.agents.areas.all.get(&area))
        else {
            return;
        };
        let job = record.active_job().or(record.jobs.first());
        let onto = job.and_then(|j| self.lands_on(j));
        // The preview runs in the copy.
        self.stop_preview(&area_agent(area), true);
        // First: cut off here, the job has its copy made ready again.
        let active = self.active_job_of(area).and_then(|id| self.job_and_run(id));
        if let Some((job, mut run)) = active {
            run.placed = false;
            self.put_job(job, run, None);
        }
        self.agents.areas.busy.insert(area);
        let inputs = self.inputs.clone();
        tokio::task::spawn_blocking(move || {
            let result = if copy.exists() {
                copies::release(&copy, onto.as_deref())
            } else {
                Ok(())
            };
            let _ = inputs.send(Input::CopyFreed { area, result });
        });
    }

    /// An area's code copy was handed back.
    pub(crate) fn on_copy_freed(&mut self, area: AreaId, result: Result<(), WorktreeError>) {
        self.agents.areas.busy.remove(&area);
        let active = self.active_job_of(area);
        if let Err(e) = &result {
            tracing::warn!("handing back a code copy: {e}");
        }
        if active.is_some() && result.is_err() {
            // Its work is still in there, and the copy is made ready again.
            self.agents.areas.giving.insert(area, Giving::Kept);
        } else {
            // One that holds unsaved work is asked about before the next job gets it.
            self.agents.areas.giving.remove(&area);
            self.update_agent(&area_agent(area), |row| row.agent.worktree = None);
        }
        match active {
            Some(id) => self.advance(id),
            None => self.close_helper(area),
        }
    }

    /// Switches off every area without a job.
    pub(super) fn areas_off(&mut self) {
        let all: Vec<AreaId> = self.agents.areas.all.keys().copied().collect();
        for area in all {
            self.area_off(area);
        }
    }

    /// Switches `area` off if it has no job, once its sessions have ended, and hands back the code
    /// copy it had.
    pub(super) fn area_off(&mut self, area: AreaId) {
        if self.quitting.is_some()
            || self.active_job_of(area).is_some()
            || self.agents.areas.busy.contains(&area)
            || !self.sessions_of(area).is_empty()
        {
            return;
        }
        self.agents.areas.giving.remove(&area);
        self.close_reviewers(area);
        let agent = area_agent(area);
        let row = self.agents.rows.get(&agent);
        if !row.is_some_and(|r| r.agent.task.is_some() || r.agent.worktree.is_some()) {
            return self.close_helper(area);
        }
        self.update_agent(&agent, |row| {
            row.agent.task = None;
            row.agent.status_line = String::new();
            row.agent.status = AgentStatus::Idle;
        });
        self.hand_back(area);
        self.close_helper(area);
    }
}
