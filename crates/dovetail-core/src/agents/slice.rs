//! Slices: workers from before helpers, each with a git worktree of its own. No new ones start;
//! those that run finish as they are (ADR 0040, milestone 6). This file archives them, with side
//! chats and the like, and has what slices shared with areas: picking a repo and a model.
//!
//! **Archive.** The session is stopped first. Then the worktree is inspected: clean and pushed
//! work is removed at once (our symlinks, `git worktree remove`, the `dovetail/*` branch);
//! otherwise the user is asked through a Permission item before anything is lost.

use std::collections::BTreeSet;
use std::time::Duration;

use dovetail_api::Event;
use dovetail_api::activity::{ActivityKind, inbox::InboxKind};
use dovetail_api::agents::{
    agent::{AgentEvent, AgentId, AgentKind},
    model::DriverKind,
};
use dovetail_api::tracking::task::{Bucket, Task, TaskChange, TaskId, TaskStatus};
use dovetail_tools::SocketResponseBody;
use serde_json::json;
use tokio::sync::oneshot;

use crate::engine::{Core, Input};
use crate::inbox::Waiter;
use crate::projects::Repo;
use crate::worktree::{self, WorktreeError};

/// Why no work can start in a repo, or on a model.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PickError {
    /// The open project is a research project: it has no repo.
    #[error(
        "this is a research project: it has no repo, so nobody works on code here. Use research \
         rounds and subagents; code work belongs in a code project"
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
}

/// A `tasks_archive` call whose answer waits for its slices' outcomes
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

impl Core {
    /// The repo that work asked for by `name` is in (ADR 0021): the named one; with no name,
    /// the only one. Refused in a project with no repos, with several and no name, or for a
    /// name the project does not have.
    pub(crate) fn pick_repo(&self, name: Option<&str>) -> Result<Repo, PickError> {
        if self.tracking.project.is_research() {
            return Err(PickError::ResearchProject);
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
                .ok_or_else(|| PickError::UnknownRepo {
                    name: name.to_owned(),
                    known: known(),
                }),
            None if repos.len() == 1 => Ok(repos[0].clone()),
            None if repos.is_empty() => Err(PickError::ResearchProject),
            None => Err(PickError::RepoRequired(known())),
        }
    }

    /// Refuses a model the driver lists others of, but not this one.
    pub(crate) fn check_model(&self, driver: DriverKind, model: &str) -> Result<(), PickError> {
        if self.model_listed(driver, model) == Some(false) {
            return Err(PickError::UnknownModel {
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
            )
        ) {
            self.fail(format!("{} is not a slice", agent.0));
            return;
        }
        if self.refuse_while_taken_over(agent) {
            return;
        }
        // The user has the question already.
        if !confirmed && self.asking_to_remove(agent) {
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
            // The task path closes its own slices .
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
    /// (M14): native runs in it. Says so, to the user and to any `tasks_archive` call waiting.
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

    /// The slice is gone for good: forget it.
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
            AgentKind::Area if self.is_helper(agent) => "helper",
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
