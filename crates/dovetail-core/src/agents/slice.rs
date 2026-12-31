//! Slices (M8, ADR 0004, ADR 0005): starting them in hook-created worktrees, the ready or
//! setup-failed signal, the `max_slices` queue, and archiving with cleanup.
//!
//! **Start.** A Claude Code slice in a git project launches in the repo checkout with
//! `--worktree <name>`; the `WorktreeCreate` hook creates the worktree and runs the recipe's
//! setup, then records its outcome (`worktree::HookOutcome`). The core holds the brief until that
//! outcome says the worktree is ready, so a failed setup never gets a first prompt. An `agy`
//! slice has no `--worktree` flag, so the core runs `worktree::create` on a blocking task first
//! and launches `agy` directly in the created worktree. In a folder without git the slice runs
//! in the shared folder, and its first prompt says so.
//!
//! **Archive.** The session is stopped first. Then the worktree is inspected: clean and pushed
//! work is removed at once (our symlinks, `git worktree remove`, the `dovetail/*` branch);
//! otherwise the user is asked through a Permission item before anything is lost.

use std::collections::BTreeSet;
use std::time::Duration;

use dovetail_api::Event;
use dovetail_api::activity::{ActivityKind, inbox::InboxKind};
use dovetail_api::agents::{
    agent::{AgentEvent, AgentId, AgentKind, AgentStatus, WorktreeRef},
    model::DriverKind,
};
use dovetail_api::tracking::task::{Bucket, Task, TaskChange, TaskId, TaskStatus};
use dovetail_tools::SocketResponseBody;
use serde_json::json;
use tokio::sync::oneshot;

use crate::engine::{COORDINATOR, Core, Input, new_agent};
use crate::inbox::Waiter;
use crate::projects;
use crate::projects::Repo;
use crate::recipe::Recipe;
use crate::sessions::SessionError;
use crate::storage::{AgentRow, DbError, ModelChoice, ProblemKind, QueuedSlice, now_ms};
use crate::worktree::{self, SUBAGENT_PREFIX, WorktreeError};

/// Why a slice could not start (`project_start_slice` answers `denied: <this>`).
#[derive(Debug, thiserror::Error)]
pub enum SliceError {
    /// The name is not usable as a directory and branch name.
    #[error("{0}: use letters, digits, `-`, `_` or `.`, not starting with `.` or `-`")]
    BadName(#[source] WorktreeError),
    /// The name has the subagent prefix.
    #[error(
        "slice names may not start with `{SUBAGENT_PREFIX}`: that prefix marks subagent \
         worktrees, which skip setup"
    )]
    SubagentPrefix,
    /// The name is a code copy's folder.
    #[error("slice names may not be like `copy-1`: those folders are Dovetail's code copies")]
    CopyName,
    /// The name is the coordinator's.
    #[error("`coordinator` is taken")]
    Reserved,
    /// Another slice, running or queued, has the name.
    #[error("a slice named `{0}` already exists")]
    Taken(String),
    /// The task does not exist.
    #[error("there is no task #{0}; create it first with `tasks_create`")]
    NoTask(i64),
    /// The open project is a research project: it has no repo, so no slices.
    #[error(
        "this is a research project: it has no repo, so it runs no slices. Use research rounds \
         and subagents here; code work belongs in a code project"
    )]
    ResearchProject,
    /// The project has several repos and the request named none (ADR 0021).
    #[error("this project has several repos: name one with `repo` ({0})")]
    RepoRequired(String),
    /// No repo of the project has this name.
    #[error("there is no repo `{name}` in this project; its repos are: {known}")]
    UnknownRepo {
        /// The name asked for.
        name: String,
        /// The project's repo names, comma-separated.
        known: String,
    },
    /// The `model` asked for is not one the driver lists (task #42).
    #[error("there is no model `{model}`; the models are: {known}")]
    UnknownModel {
        /// The name asked for.
        model: String,
        /// The models the driver listed, comma-separated.
        known: String,
    },
    /// `project_archive_slice` named the coordinator.
    #[error("the coordinator cannot be archived")]
    ArchiveCoordinator,
    /// `project_archive_slice` named no open slice.
    #[error("there is no slice named {0} (unknown or already archived)")]
    NoSlice(String),
    /// The session did not start.
    #[error(transparent)]
    Session(#[from] SessionError),
    /// Storage failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Why a slice's worktree setup failed, as the hook (or the wait for it) reported it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SetupFailure(pub String);

/// Longer than the hook's own 15-minute timeout (B5), so the hook always reports first.
const SETUP_TIMEOUT: Duration = Duration::from_secs(16 * 60);
const SETUP_POLL: Duration = Duration::from_millis(500);

/// A request to start a slice, from `<leader>sn` or `project_start_slice`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SliceRequest {
    pub(crate) task: Option<TaskId>,
    pub(crate) name: String,
    pub(crate) brief: String,
    pub(crate) by_coordinator: bool,
    /// The repo by name (ADR 0021); `None` when the project has one.
    pub(crate) repo: Option<String>,
    /// The model and effort the coordinator picked (task #42); `None`: the default.
    pub(crate) model_choice: Option<ModelChoice>,
    /// The CLI driver the slice runs on (task #46).
    pub(crate) driver: DriverKind,
}

/// What became of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SliceStart {
    /// Launched; its ready signal follows.
    Started(String),
    /// Over the cap; it starts when a slice is archived.
    Queued(String),
}

/// A `project_archive_slice` or `tasks_archive` call whose answer waits for its slices' outcomes
/// (task #9): each slice ends archived, waiting for the user, or failed.
pub(crate) struct ArchiveCall {
    /// Slices with no outcome yet.
    pub(crate) pending: BTreeSet<AgentId>,
    pub(crate) archived: Vec<String>,
    pub(crate) waiting: Vec<String>,
    pub(crate) failed: Vec<String>,
    /// The task, for `tasks_archive`.
    pub(crate) task: Option<TaskId>,
    pub(crate) reply: oneshot::Sender<SocketResponseBody>,
}

/// What became of one slice of an [`ArchiveCall`].
enum ArchiveOutcome {
    Archived,
    Waiting,
    Failed(String),
}

/// A slice's agent id.
pub(crate) fn slice_id(name: &str) -> AgentId {
    AgentId(format!("slice-{name}"))
}

impl Core {
    /// How many of the `max_slices` places are taken: the open slices, and the areas that are on.
    pub(crate) fn places_taken(&self) -> usize {
        self.open_slices() + self.areas_on()
    }

    fn open_slices(&self) -> usize {
        self.agents
            .rows
            .values()
            .filter(|r| r.agent.kind == AgentKind::Slice)
            .count()
    }

    /// The repo a slice asked for by `name` works in (ADR 0021): the named one; with no name,
    /// the only one. Refused in a project with no repos, with several and no name, or for a
    /// name the project does not have.
    pub(crate) fn pick_repo(&self, name: Option<&str>) -> Result<Repo, SliceError> {
        if self.tracking.project.is_research() {
            return Err(SliceError::ResearchProject);
        }
        let repos = self.tracking.project.repos();
        let known = || {
            repos
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => repos
                .iter()
                .find(|r| r.name == name)
                .cloned()
                .ok_or_else(|| SliceError::UnknownRepo {
                    name: name.to_owned(),
                    known: known(),
                }),
            None if repos.len() == 1 => Ok(repos[0].clone()),
            None if repos.is_empty() => Err(SliceError::ResearchProject),
            None => Err(SliceError::RepoRequired(known())),
        }
    }

    /// Everything that makes a request impossible, checked before asking anyone.
    pub(crate) async fn check_slice(&self, request: &SliceRequest) -> Result<(), SliceError> {
        self.pick_repo(request.repo.as_deref())?;
        let name = request.name.trim();
        worktree::validate_name(name).map_err(SliceError::BadName)?;
        if name.starts_with(SUBAGENT_PREFIX) {
            return Err(SliceError::SubagentPrefix);
        }
        if crate::code::copies::is_copy(name) {
            return Err(SliceError::CopyName);
        }
        if name == COORDINATOR {
            return Err(SliceError::Reserved);
        }
        let taken = self.agents.rows.values().any(|r| r.agent.name == name)
            || self.agents.queue.iter().any(|r| r.name == name)
            // An area has no agent before its first job.
            || self.agents.areas.all.values().any(|a| a.name == name);
        if taken {
            return Err(SliceError::Taken(name.to_owned()));
        }
        if let Some(task) = request.task
            && self.task(task).await.is_none()
        {
            return Err(SliceError::NoTask(task.0));
        }
        if self.options.drivers.get(request.driver).is_none() {
            return Err(SessionError::NoDriver(request.driver).into());
        }
        if let Some(choice) = &request.model_choice {
            self.check_model(request.driver, &choice.model)?;
        }
        Ok(())
    }

    /// Refuses a model the driver lists others of, but not this one.
    pub(crate) fn check_model(&self, driver: DriverKind, model: &str) -> Result<(), SliceError> {
        if self.model_listed(driver, model) == Some(false) {
            return Err(SliceError::UnknownModel {
                model: model.to_owned(),
                known: self.model_catalog_names(driver),
            });
        }
        Ok(())
    }

    /// Work on a task has started: it is in progress (B4) and in Now (task #7).
    pub(crate) async fn task_started(&mut self, task: &Task) {
        let mut patch = Vec::new();
        if task.status == TaskStatus::Todo {
            patch.push(TaskChange::Status(TaskStatus::InProgress));
        }
        if task.status != TaskStatus::Done && task.bucket != Some(Bucket::Now) {
            patch.push(TaskChange::Bucket(Some(Bucket::Now)));
        }
        if !patch.is_empty() {
            self.update_task(task.id, patch).await;
        }
    }

    /// Starts a slice now, or queues it when `max_slices` are running (ADR 0004).
    pub(crate) async fn request_slice(
        &mut self,
        request: SliceRequest,
    ) -> Result<SliceStart, SliceError> {
        self.check_slice(&request).await?;
        let name = request.name.trim().to_owned();
        if self.places_taken() >= self.config.max_slices as usize {
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "slice {name} queued: {} slices are running",
                    self.config.max_slices
                ),
            );
            let mut queued = QueuedSlice {
                id: 0,
                task: request.task,
                name: name.clone(),
                brief: request.brief,
                by_coordinator: request.by_coordinator,
                repo: request.repo,
                model_choice: request.model_choice,
                driver: request.driver,
            };
            queued.id = self.db.enqueue_slice(queued.clone()).await?;
            self.agents.queue.push_back(queued);
            self.queue_changed();
            return Ok(SliceStart::Queued(name));
        }
        self.start_slice(request).await?;
        Ok(SliceStart::Started(name))
    }

    /// The slice queue as the snapshot shows it (task #69).
    pub(crate) fn queue_summary(&self) -> Vec<dovetail_api::agents::agent::QueuedSlice> {
        self.agents
            .queue
            .iter()
            .map(|q| dovetail_api::agents::agent::QueuedSlice {
                name: q.name.clone(),
                task: q.task,
            })
            .collect()
    }

    /// Tells the client the slice queue changed.
    pub(crate) fn queue_changed(&mut self) {
        let queue = self.queue_summary();
        self.emit(Event::Agent(AgentEvent::QueueChanged(queue)));
    }

    /// Starts queued slices while there is room.
    pub(crate) async fn start_queued(&mut self) {
        while self.places_taken() < self.config.max_slices as usize {
            let Some(queued) = self.agents.queue.pop_front() else {
                return;
            };
            self.persist("the slice queue", self.db.dequeue_slice(queued.id));
            let request = SliceRequest {
                task: queued.task,
                name: queued.name,
                brief: queued.brief,
                by_coordinator: queued.by_coordinator,
                repo: queued.repo,
                model_choice: queued.model_choice,
                driver: queued.driver,
            };
            let name = request.name.clone();
            let by_coordinator = request.by_coordinator;
            let started = self.start_slice(request).await;
            // Only now, with the slice's agent registered: told earlier, a client would briefly
            // list its task as unstarted.
            self.queue_changed();
            if let Err(e) = started {
                if by_coordinator {
                    self.tell_coordinator(format!("queued slice {name} could not start: {e}"));
                }
                self.fail(format!("queued slice {name} could not start: {e}"));
            }
        }
    }

    async fn start_slice(&mut self, request: SliceRequest) -> Result<(), SliceError> {
        // A folder that is not a project yet may run slices too; their state is kept with the
        // rest on registration (ADR 0005, decided 2026-11-06).
        let repo = self.pick_repo(request.repo.as_deref())?;
        let repo_path = repo.path.clone();
        let name = request.name.trim().to_owned();
        let id = slice_id(&name);
        // Transitional (ADR 0031): a folder stand-in runs in the folder, never in a worktree of
        // a repo it may happen to sit inside.
        let git = !repo.is_folder() && projects::has_git(&repo_path);
        let task = match request.task {
            Some(t) => self.task(t).await,
            None => None,
        };

        let mut first_prompt = String::new();
        if !git {
            first_prompt.push_str(&format!(
                "This project has no git repository, so you have no worktree: you work in the \
                 shared project folder `{}`, together with the coordinator and any other slices. \
                 Change only the files your brief gives you.\n\n",
                repo_path.display()
            ));
        }
        first_prompt.push_str(&format!(
            "The coordinator's session is named `{}`: use that name when you message it.\n\n",
            self.session_name(COORDINATOR)
        ));
        if let Some(task) = &task {
            first_prompt.push_str(&format!("Task #{}: {}\n\n", task.id.0, task.title));
            if !task.notes.trim().is_empty() {
                first_prompt.push_str(task.notes.trim());
                first_prompt.push_str("\n\n");
            }
        }
        if self.tracking.project.repos().len() > 1 {
            first_prompt.push_str(&format!(
                "You work in the repo `{}` ({}).\n\n",
                repo.name,
                repo_path.display()
            ));
        }
        first_prompt.push_str(request.brief.trim());

        let mut agent = new_agent(id.clone(), name.clone(), AgentKind::Slice, request.task);
        agent.driver = request.driver;
        agent.status = AgentStatus::SettingUp;
        if git {
            agent.worktree = Some(WorktreeRef {
                path: worktree::locate(&self.paths, self.tracking.project.key(), &name, &repo_path),
                branch: worktree::branch_name(&name),
            });
        }
        let row = AgentRow {
            agent,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            transcript_path: None,
            task_list_id: Some(self.task_list_id(request.task, &name)),
            created_ms: now_ms(),
            tool_use_id: None,
            claude_home: None,
            takeover: None,
            model_choice: request.model_choice.clone(),
            // An unregistered folder's repo (id 0) is never stored.
            repo: Some(repo.id).filter(|r| r.0 > 0),
        };
        self.agents.rows.insert(id.clone(), row);
        self.save_agent(&id);

        if let Some(task) = &task {
            // Queued and approval-gated starts reach this point only when they actually start.
            self.task_started(task).await;
        }

        match request.driver {
            DriverKind::Claude => {
                let cwd = repo_path;
                if git {
                    worktree::clear_hook_outcome(&self.paths, self.tracking.project.key(), &name);
                }
                if let Err(e) = self.launch(&id, cwd, git.then(|| name.clone())) {
                    self.closed(&id);
                    return Err(e.into());
                }
                let generation = self.finish_launch(&id, &name, first_prompt)?;
                if git {
                    self.watch_setup(id, name, generation);
                } else {
                    self.slice_ready(&id);
                }
            }
            DriverKind::Agy => {
                if git {
                    let recipe = Recipe::load(&self.paths.recipe(self.tracking.project.key()))
                        .unwrap_or_default()
                        .for_repo(&repo.name);
                    let paths = self.paths.clone();
                    let project = self.tracking.project.key().to_owned();
                    let inputs = self.inputs.clone();
                    let agent = id;
                    tokio::task::spawn_blocking(move || {
                        let result = worktree::create(
                            &paths,
                            &worktree::CreateRequest {
                                project,
                                name,
                                cwd: repo_path,
                                recipe,
                            },
                        );
                        let _ = inputs.send(Input::AgyWorktreeCreated {
                            agent,
                            brief: first_prompt,
                            result,
                        });
                    });
                } else {
                    if let Err(e) = self.launch(&id, repo_path, None) {
                        self.closed(&id);
                        return Err(e.into());
                    }
                    self.finish_launch(&id, &name, first_prompt)?;
                    self.slice_ready(&id);
                }
            }
        }
        Ok(())
    }

    /// The steps after a slice's session launched: the activity line, the brief it gets once set
    /// up, and the setting-up flag. Returns the session's generation.
    fn finish_launch(
        &mut self,
        id: &AgentId,
        name: &str,
        brief: String,
    ) -> Result<u64, SliceError> {
        self.activity(
            ActivityKind::Lifecycle,
            Some(id),
            format!("slice {name} started"),
        );
        let Some(live) = self.sessions.live.get_mut(id) else {
            return Err(SessionError::NotRunning(id.0.clone()).into());
        };
        live.brief = Some(brief);
        live.setting_up = true;
        Ok(live.generation)
    }

    /// Finishes starting an `agy` slice once its blocking `worktree::create` completes.
    pub(crate) fn on_agy_worktree_created(
        &mut self,
        agent: AgentId,
        brief: String,
        result: Result<worktree::Created, WorktreeError>,
    ) {
        let Some(row) = self.agents.rows.get(&agent) else {
            return;
        };
        if row.agent.status != AgentStatus::SettingUp || self.sessions.live.contains_key(&agent) {
            return;
        }
        let name = row.agent.name.clone();
        let created = match result {
            Ok(created) => created,
            Err(e) => {
                self.record_problem(Some(&agent), ProblemKind::FailedToStart, None);
                self.setup_failed(&agent, e.to_string());
                return;
            }
        };
        if let Err(e) = self.launch(&agent, created.path, None) {
            self.setup_failed(&agent, e.to_string());
            return;
        }
        // The launch just succeeded, so the session is live; if it died already, `slice_ready`
        // and the exit handling deal with it.
        let _ = self.finish_launch(&agent, &name, brief);
        self.slice_ready(&agent);
    }

    /// Waits for the worktree hook's outcome off the loop, then reports it as an [`Input`].
    fn watch_setup(&mut self, agent: AgentId, name: String, generation: u64) {
        let (cancel, mut cancelled) = oneshot::channel::<()>();
        if let Some(live) = self.sessions.live.get_mut(&agent) {
            live.setup_cancel = Some(cancel);
        }
        let paths = self.paths.clone();
        let key = self.tracking.project.key().to_owned();
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + SETUP_TIMEOUT;
            let outcome = loop {
                tokio::select! {
                    // The session ended or setup was settled another way.
                    _ = &mut cancelled => return,
                    _ = tokio::time::sleep(SETUP_POLL) => {}
                }
                if let Some(outcome) = worktree::read_hook_outcome(&paths, &key, &name) {
                    break match outcome.error {
                        Some(error) => Err(SetupFailure(error)),
                        None => Ok(outcome.path.unwrap_or_default()),
                    };
                }
                if tokio::time::Instant::now() >= deadline {
                    break Err(SetupFailure(
                        "the worktree hook did not report within 16 minutes".into(),
                    ));
                }
            };
            let _ = inputs.send(Input::SetupFinished {
                agent,
                generation,
                outcome,
            });
        });
    }

    pub(crate) async fn on_setup(
        &mut self,
        agent: AgentId,
        generation: u64,
        outcome: Result<std::path::PathBuf, SetupFailure>,
    ) {
        let waiting = self
            .sessions
            .live
            .get(&agent)
            .is_some_and(|l| l.generation == generation && l.setting_up);
        if !waiting {
            return;
        }
        match outcome {
            Ok(_) => self.slice_ready(&agent),
            Err(reason) => {
                self.record_problem(Some(&agent), ProblemKind::FailedToStart, None);
                self.setup_failed(&agent, reason.0);
            }
        }
    }

    /// The worktree is ready: send the brief and tell the coordinator (ADR 0004).
    pub(crate) fn slice_ready(&mut self, agent: &AgentId) {
        let Some(live) = self.sessions.live.get_mut(agent) else {
            return;
        };
        live.setting_up = false;
        live.setup_cancel = None;
        let brief = live.brief.take();
        self.refresh_status(agent);
        if let Some(brief) = brief
            && let Err(e) = self.send_text(
                agent,
                &brief,
                dovetail_api::agents::conversation::EntryKind::User,
                brief.clone(),
            )
        {
            self.fail(e);
        }
        let name = self.name_of(agent);
        self.activity(
            ActivityKind::Lifecycle,
            Some(agent),
            format!("slice {name} ready"),
        );
        let session = self.session_name(&name);
        let msg = if self
            .agents
            .rows
            .get(agent)
            .is_some_and(|r| r.agent.driver == DriverKind::Agy)
        {
            format!("slice {name} ready (runs on agy; cannot receive SendMessage)")
        } else {
            format!("slice {name} ready; its session is named `{session}` for SendMessage")
        };
        self.tell_coordinator(msg);
    }

    /// Setup failed: no first prompt, an inbox error, and the coordinator is told. The caller
    /// records the problem, unless [`Core::launch`] did.
    pub(crate) fn setup_failed(&mut self, agent: &AgentId, reason: String) {
        if let Some(live) = self.sessions.live.get_mut(agent) {
            live.setting_up = false;
            live.setup_cancel = None;
            live.brief = None;
            live.stopping = true;
            live.session.kill();
        }
        let name = self.name_of(agent);
        self.raise(
            agent,
            InboxKind::Error {
                text: format!("Slice {name}: worktree setup failed: {reason}"),
            },
            Waiter::None,
        );
        self.update_agent(agent, |row| row.agent.status = AgentStatus::Error);
        self.activity(
            ActivityKind::Lifecycle,
            Some(agent),
            format!("slice {name} setup failed"),
        );
        self.tell_coordinator(format!("slice {name} setup failed: {reason}"));
    }

    /// The key a slice's worktree files live under: a worktree made before registration stays
    /// under `new-<pid>`, so read it from the recorded path; else the current key.
    pub(crate) fn worktree_key(&self, agent: &dovetail_api::agents::agent::Agent) -> String {
        agent
            .worktree
            .as_ref()
            .and_then(|w| worktree::project_of(&self.paths, &w.path))
            .unwrap_or_else(|| self.tracking.project.key().to_owned())
    }

    pub(crate) fn name_of(&self, agent: &AgentId) -> String {
        self.agents
            .rows
            .get(agent)
            .map_or_else(|| agent.0.clone(), |r| r.agent.name.clone())
    }

    /// Archives a slice: stop its session, then clean up its worktree. A side chat has no
    /// worktree, so it is just stopped and forgotten (ADR 0011).
    /// `confirmed`: the user has already agreed to lose unsaved work.
    pub(crate) fn close_slice(&mut self, agent: &AgentId, confirmed: bool) {
        let kind = self.agents.rows.get(agent).map(|r| r.agent.kind);
        if !matches!(
            kind,
            Some(
                AgentKind::Slice
                    | AgentKind::SideChat
                    | AgentKind::Ideate
                    | AgentKind::Ask
                    | AgentKind::Tangent
                    | AgentKind::EffortLead
            )
        ) {
            self.fail(format!("{} is not a slice", agent.0));
            return;
        }
        if self.refuse_while_taken_over(agent) {
            return;
        }
        // The preview runs in the worktree about to go (ADR 0026).
        self.stop_preview(agent, true);
        // A last look at its pull request: the coordinator merges and archives in one turn, so
        // no slice turn ends in between to show the merge (ADR 0024).
        if self
            .agents
            .rows
            .get(agent)
            .is_some_and(|r| r.agent.task.is_some())
        {
            self.refresh_worktree_after_turn(agent);
        }
        if let Some(live) = self.sessions.live.get_mut(agent) {
            live.stopping = true;
            live.close_after = Some(confirmed);
            live.session.shutdown(Duration::from_secs(3));
            return;
        }
        self.finish_close(agent, confirmed);
    }

    /// The session is gone: remove the worktree if there is one, else close the slice.
    pub(crate) fn finish_close(&mut self, agent: &AgentId, confirmed: bool) {
        let has_worktree = self
            .agents
            .rows
            .get(agent)
            .is_some_and(|r| r.agent.worktree.is_some());
        if has_worktree {
            self.remove_worktree(agent, confirmed);
        } else {
            self.closed(agent);
        }
    }

    /// Removes a slice's worktree on a blocking task. Unless `confirmed`, unsaved work stops it
    /// and the user is asked.
    pub(crate) fn remove_worktree(&mut self, agent: &AgentId, confirmed: bool) {
        if self.refuse_while_taken_over(agent) {
            return;
        }
        self.stop_preview(agent, false);
        if self.sessions.live.contains_key(agent) {
            // Stop the session first; the removal follows its exit.
            self.close_slice(agent, confirmed);
            return;
        }
        let Some(row) = self.agents.rows.get(agent) else {
            self.fail(format!("no agent {}", agent.0));
            return;
        };
        // The stored path: a worktree from before ADR 0034 is removed where it is.
        let Some(wt) = row.agent.worktree.as_ref().map(|w| w.path.clone()) else {
            self.closed(agent);
            return;
        };
        let name = row.agent.name.clone();
        let paths = self.paths.clone();
        let key = self.worktree_key(&row.agent);
        let Some(repo) = self.repo_of(agent).map(|r| r.path) else {
            self.fail(format!("{name}: its repo is no longer in the project"));
            return;
        };
        let inputs = self.inputs.clone();
        let agent = agent.clone();
        tokio::task::spawn_blocking(move || {
            let result = worktree::remove(&paths, &key, &name, &wt, &repo, confirmed);
            let _ = inputs.send(Input::WorktreeRemoved { agent, result });
        });
    }

    pub(crate) async fn on_worktree_removed(
        &mut self,
        agent: AgentId,
        result: Result<(), WorktreeError>,
    ) {
        match result {
            Ok(()) => self.closed(&agent),
            Err(WorktreeError::Unsafe(report)) => {
                let worktree = self
                    .agents
                    .rows
                    .get(&agent)
                    .and_then(|r| r.agent.worktree.clone());
                let input = json!({
                    "worktree": worktree.as_ref().map(|w| w.path.clone()),
                    "branch": worktree.as_ref().map(|w| w.branch.clone()),
                    "uncommitted": report.uncommitted,
                    "unpushed_commits": report.unpushed_commits,
                });
                let title = format!(
                    "Remove {}'s worktree and lose its unpushed work?",
                    self.name_of(&agent)
                );
                self.raise_titled(
                    &agent,
                    InboxKind::Permission {
                        tool: dovetail_api::activity::inbox::REMOVE_WORKTREE_PERMISSION.into(),
                        input,
                        reason: Some(
                            "the slice has uncommitted or unpushed work, which removing it \
                             would lose"
                                .into(),
                        ),
                        suggestions: Vec::new(),
                    },
                    Waiter::RemoveWorktree,
                    Some(&title),
                );
                let name = self.name_of(&agent);
                self.archive_outcome(&agent, &name, ArchiveOutcome::Waiting);
                // The worktree view shows the unsaved work the user is asked about.
                self.refresh_worktree(&agent);
            }
            Err(e) => {
                let name = self.name_of(&agent);
                self.raise(
                    &agent,
                    InboxKind::Error {
                        text: format!("Slice {name}: removing its worktree failed: {e}"),
                    },
                    Waiter::None,
                );
                self.refresh_status(&agent);
                self.archive_outcome(&agent, &name, ArchiveOutcome::Failed(e.to_string()));
            }
        }
    }

    /// The user kept a slice with unsaved work: it stays, idle, with its worktree.
    pub(crate) fn keep_slice(&mut self, agent: &AgentId) {
        self.notice(agent, "Kept: the worktree has unsaved work");
        self.refresh_status(agent);
        self.refresh_worktree(agent);
        if self.agents.archive_told.remove(agent) {
            let name = self.name_of(agent);
            self.tell_coordinator(format!(
                "slice {name} kept: the user chose to keep its unsaved work, so it was not \
                 archived"
            ));
        }
    }

    /// Finds the slice a `project_archive_slice` call names, refusing the coordinator.
    pub(crate) fn slice_named(&self, name: &str) -> Result<AgentId, SliceError> {
        let name = name.trim();
        if name == COORDINATOR {
            return Err(SliceError::ArchiveCoordinator);
        }
        self.agents
            .rows
            .values()
            .find(|r| r.agent.kind == AgentKind::Slice && r.agent.name == name)
            .map(|r| r.agent.id.clone())
            .ok_or_else(|| SliceError::NoSlice(name.to_owned()))
    }

    /// Whether the user is already asked about the slice's unsaved work.
    pub(crate) fn asking_to_remove(&self, agent: &AgentId) -> bool {
        self.activity
            .inbox
            .values()
            .any(|e| &e.item.agent == agent && matches!(e.waiter, Waiter::RemoveWorktree))
    }

    /// Archives `slices` for a tool call and answers it once each has an outcome. A slice the
    /// user is already asked about counts as waiting at once. `archive` runs after the call is
    /// registered, so outcomes it settles synchronously are not missed.
    pub(crate) async fn archive_for_tool(
        &mut self,
        slices: Vec<AgentId>,
        task: Option<TaskId>,
        reply: oneshot::Sender<SocketResponseBody>,
    ) {
        let mut call = ArchiveCall {
            pending: BTreeSet::new(),
            archived: Vec::new(),
            waiting: Vec::new(),
            failed: Vec::new(),
            task,
            reply,
        };
        let mut to_close = Vec::new();
        for slice in slices {
            if self.asking_to_remove(&slice) {
                self.agents.archive_told.insert(slice.clone());
                call.waiting.push(self.name_of(&slice));
            } else {
                call.pending.insert(slice.clone());
                to_close.push(slice);
            }
        }
        self.agents.archive_calls.push(call);
        match task {
            // The task path closes its own slices (and drops its queued starts).
            Some(id) => self.archive_task(id, &to_close).await,
            None => {
                for slice in to_close {
                    self.close_slice(&slice, false);
                }
            }
        }
        self.answer_settled_archives();
    }

    /// Records a slice's outcome in the calls waiting on it. `name` is passed in because a
    /// closed slice is no longer in `agents`.
    fn archive_outcome(&mut self, agent: &AgentId, name: &str, outcome: ArchiveOutcome) {
        let name = name.to_owned();
        for call in &mut self.agents.archive_calls {
            if !call.pending.remove(agent) {
                continue;
            }
            match &outcome {
                ArchiveOutcome::Archived => call.archived.push(name.clone()),
                ArchiveOutcome::Waiting => {
                    self.agents.archive_told.insert(agent.clone());
                    call.waiting.push(name.clone());
                }
                ArchiveOutcome::Failed(e) => call.failed.push(format!("{name}: {e}")),
            }
        }
        self.answer_settled_archives();
    }

    fn answer_settled_archives(&mut self) {
        let (done, open) = std::mem::take(&mut self.agents.archive_calls)
            .into_iter()
            .partition(|c| c.pending.is_empty());
        self.agents.archive_calls = open;
        for call in done {
            crate::tools::answer_archive(call);
        }
    }

    /// A slice taken over in a native terminal is never archived and its worktree never removed
    /// (M14): native runs in it. Says so, to the user and to any `project_archive_slice` call waiting.
    fn refuse_while_taken_over(&mut self, agent: &AgentId) -> bool {
        if !self.locked(agent) {
            return false;
        }
        let name = self.name_of(agent);
        let why = format!(
            "{name} is taken over in a native terminal; archive it once that claude has exited"
        );
        self.archive_outcome(agent, &name, ArchiveOutcome::Failed(why.clone()));
        self.fail(why);
        true
    }

    /// The slice is gone for good: forget it and make room for a queued one.
    pub(crate) fn closed(&mut self, agent: &AgentId) {
        let list = self.list_of(agent);
        let Some(row) = self.agents.rows.remove(agent) else {
            return;
        };
        // A slice without a task had a list of its own, and so has every reviewer; a task's list
        // goes when the task does. An area that is off still names its last task's list.
        let own_list = match row.agent.kind {
            AgentKind::Area => false,
            AgentKind::Reviewer => true,
            _ => row.agent.task.is_none(),
        };
        if own_list && let Some(list) = list {
            self.delete_todo_list(&list);
        }
        self.sessions.live.remove(agent);
        self.agents.tails.remove(agent);
        self.agents.pending_shell.remove(agent);
        if let (AgentKind::Slice, Some(task), Some(_)) =
            (row.agent.kind, row.agent.task, &row.agent.worktree)
        {
            self.agents.closed_slices.insert(agent.clone(), task);
        }
        // The client drops its copy with `AgentRemoved`.
        self.code.worktrees.remove(agent);
        self.stop_preview(agent, false);
        self.persist("forgotten variants", self.db.forget_variants(agent.clone()));
        let items: Vec<_> = self
            .activity
            .inbox
            .values()
            .filter(|p| &p.item.agent == agent)
            .map(|p| p.item.id)
            .collect();
        let what = match row.agent.kind {
            AgentKind::SideChat => "side chat",
            AgentKind::Ideate => "idea",
            AgentKind::Ask => "ask session",
            AgentKind::Area => "area",
            AgentKind::Reviewer => "reviewer",
            AgentKind::Tangent => "tangent",
            _ => "slice",
        };
        for id in items {
            self.resolve(id, Some(format!("{what} archived")));
        }
        self.close_subagents_of(agent);
        let key = self.worktree_key(&row.agent);
        worktree::clear_hook_outcome(&self.paths, &key, &row.agent.name);
        self.remove_attachments_of(agent);
        self.persist("a closed agent", self.db.close_agent(agent.clone()));
        self.agents.commands.remove(agent);
        self.emit(Event::Agent(AgentEvent::Removed(agent.clone())));
        if row.agent.kind == AgentKind::Ideate {
            self.idea_closed(agent);
        }
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("{what} {} archived", row.agent.name),
        );
        // A call still waiting gets its answer; one that already returned `waiting_for_user`
        // learns the user's yes as a message.
        self.archive_outcome(agent, &row.agent.name, ArchiveOutcome::Archived);
        if self.agents.archive_told.remove(agent) {
            self.tell_coordinator(format!("slice {} archived", row.agent.name));
        }
    }
}
