//! Proposals to close or reopen an effort, and to mark a task done (task #60).
//!
//! An agent cannot change either status. `efforts_propose_close` and `tasks_propose_done` raise a
//! y/n item in Needs you (a Permission item with its own tool name, the way a slice start is
//! asked); the status changes only on `y`, through the same paths as the user's own keys, and
//! the proposer gets a message with the answer. Approving an effort's last open criterion raises
//! the same item from the coordinator.

use dovetail_api::activity::{
    ActivityKind,
    inbox::{
        CLOSE_EFFORT_PERMISSION, InboxKind, PermissionAnswer, REOPEN_EFFORT_PERMISSION,
        TASK_DONE_PERMISSION,
    },
};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::tracking::{
    effort::{
        Build, CriterionState, Effort, EffortChange, EffortId, EffortStatus, UNSORTED_EFFORT,
    },
    task::{TaskChange, TaskId, TaskStatus},
};
use dovetail_tools::{SocketResponseBody, effort::ProposeClose, task::ProposeDone};
use serde_json::json;

use crate::activity::inbox::Waiter;
use crate::engine::{COORDINATOR, Core};
use crate::mcp::tools::{error, ok};

impl Core {
    /// Tells `agent` something at once: the coordinator through its signal path, any other
    /// session as a note.
    pub(crate) fn tell_agent(&mut self, agent: &AgentId, text: String) {
        if agent.0 == COORDINATOR {
            self.tell_coordinator(text);
        } else {
            self.send_note(agent, &text);
        }
    }

    /// `efforts_propose_close`: raises the y/n item. Nothing changes until `y`.
    pub(crate) fn propose_effort_status(
        &mut self,
        agent: &AgentId,
        proposal: ProposeClose,
    ) -> SocketResponseBody {
        let ProposeClose {
            effort: id,
            why,
            reopen,
            title,
        } = proposal;
        if id == UNSORTED_EFFORT {
            return error("Unsorted is always open: it cannot be closed or reopened");
        }
        let Some(effort) = self.tracking.efforts.get(&id) else {
            return error(format!("there is no effort {}", id.0));
        };
        let name = effort.name.clone();
        match (effort.status, reopen) {
            (EffortStatus::Closed, false) => {
                return error(format!("effort {name} is already closed"));
            }
            (EffortStatus::Open, true) => return error(format!("effort {name} is not closed")),
            (EffortStatus::Open, false) if effort.build.as_ref().is_some_and(Build::is_open) => {
                return error(format!(
                    "effort {name} has planned work that is not finished: that comes first"
                ));
            }
            _ => {}
        }
        let what = if reopen { "reopening" } else { "closing" };
        if self.join_pending(agent, |w| {
            matches!(w, Waiter::EffortStatus { effort: e, reopen: r, .. } if *e == id && *r == reopen)
        }) {
            return ok(format!(
                "{} effort {name} is already waiting for the user's answer; you will get a message too.",
                if reopen { "Reopening" } else { "Closing" }
            ));
        }
        self.raise_effort_offer(agent, id, &name, why.trim(), reopen, title.as_deref());
        ok(format!(
            "Proposed {what} effort {name}; it waits for the user's answer, and you will get a message."
        ))
    }

    /// Whether an item for this effort and direction is already in Needs you.
    fn effort_offer_pending(&self, effort: EffortId, reopen: bool) -> bool {
        self.activity.inbox.values().any(|p| {
            matches!(&p.waiter, Waiter::EffortStatus { effort: e, reopen: r, .. } if *e == effort && *r == reopen)
        })
    }

    /// When a pending item matches, adds `agent` to those told its answer and returns true.
    fn join_pending(&mut self, agent: &AgentId, is_it: impl Fn(&Waiter) -> bool) -> bool {
        let Some(entry) = self.activity.inbox.values_mut().find(|p| is_it(&p.waiter)) else {
            return false;
        };
        if &entry.item.agent != agent
            && let Waiter::EffortStatus { others, .. } | Waiter::TaskDone { others, .. } =
                &mut entry.waiter
            && !others.contains(agent)
        {
            others.push(agent.clone());
        }
        true
    }

    /// An effort's status changed by another route: a pending item for the direction it now
    /// has is moot, so it goes, and its proposers are told.
    pub(crate) fn drop_moot_effort_items(&mut self, effort: EffortId) {
        let Some(status) = self.tracking.efforts.get(&effort).map(|e| e.status) else {
            return;
        };
        let moot = self.moot_items(|w| {
            matches!(w, Waiter::EffortStatus { effort: e, reopen, .. }
                if *e == effort && *reopen == (status == EffortStatus::Open))
        });
        self.drop_moot(moot, "the effort's status already changed");
    }

    /// A task became done or archived by another route: a pending done item is moot.
    pub(crate) fn drop_moot_task_items(&mut self, task: TaskId) {
        let moot = self.moot_items(|w| matches!(w, Waiter::TaskDone { task: t, .. } if *t == task));
        self.drop_moot(moot, "the task's status already changed");
    }

    fn moot_items(
        &self,
        is_moot: impl Fn(&Waiter) -> bool,
    ) -> Vec<dovetail_api::activity::inbox::InboxId> {
        self.activity
            .inbox
            .values()
            .filter(|p| is_moot(&p.waiter))
            .map(|p| p.item.id)
            .collect()
    }

    fn drop_moot(&mut self, items: Vec<dovetail_api::activity::inbox::InboxId>, why: &str) {
        for id in items {
            let Some(entry) = self.resolve(id, Some("moot".into())) else {
                continue;
            };
            let label = proposal_label_of(&entry.waiter);
            let who =
                std::iter::once(entry.item.agent.clone()).chain(entry.waiter.other_proposers());
            for agent in who.collect::<Vec<_>>() {
                self.tell_agent(&agent, format!("{label} dropped: {why}"));
            }
        }
    }

    fn raise_effort_offer(
        &mut self,
        agent: &AgentId,
        id: EffortId,
        name: &str,
        why: &str,
        reopen: bool,
        title: Option<&str>,
    ) {
        let tool = if reopen {
            REOPEN_EFFORT_PERMISSION
        } else {
            CLOSE_EFFORT_PERMISSION
        };
        let kind = InboxKind::Permission {
            tool: tool.into(),
            input: json!({"effort": id.0, "name": name, "why": why}),
            reason: None,
            suggestions: Vec::new(),
        };
        let waiter = Waiter::EffortStatus {
            effort: id,
            reopen,
            others: Vec::new(),
        };
        self.raise_titled(agent, kind, waiter, title);
    }

    /// After the user approves a criterion: when none of the open effort's criteria is left
    /// unmet, offers to close it (from the coordinator, which is told the answer).
    pub(crate) fn offer_close_when_all_met(&mut self, effort: &Effort) {
        let all_met = !effort.criteria.is_empty()
            && effort
                .criteria
                .iter()
                .all(|c| c.state == CriterionState::Met);
        if !all_met
            || effort.status != EffortStatus::Open
            || effort.id == UNSORTED_EFFORT
            // It closes, or this is asked, when that is finished.
            || effort.build.as_ref().is_some_and(Build::is_open)
            || self.effort_offer_pending(effort.id, false)
        {
            return;
        }
        let coordinator = AgentId(COORDINATOR.into());
        self.raise_effort_offer(
            &coordinator,
            effort.id,
            &effort.name,
            "All criteria met",
            false,
            None,
        );
    }

    /// `tasks_propose_done`: raises the y/n item. Nothing changes until `y`.
    pub(crate) async fn propose_task_done(
        &mut self,
        agent: &AgentId,
        proposal: ProposeDone,
    ) -> SocketResponseBody {
        let id = proposal.task;
        let task = match self.task(id).await {
            None => return error(format!("there is no task #{}", id.0)),
            Some(t) => t,
        };
        match task.status {
            TaskStatus::Done => return error(format!("task #{} is already done", id.0)),
            TaskStatus::Archived => return error(format!("task #{} is archived", id.0)),
            TaskStatus::InProgress => {
                return error(format!(
                    "task #{} is in progress: its slice has not reported done yet",
                    id.0
                ));
            }
            _ => {}
        }
        if let Err(e) = self.may_finish(id) {
            return error(e.to_string());
        }
        if self.join_pending(
            agent,
            |w| matches!(w, Waiter::TaskDone { task, .. } if *task == id),
        ) {
            return ok(format!(
                "Marking task #{} done is already waiting for the user's answer; you will get a message too.",
                id.0
            ));
        }
        // In review with its slice still running: the user should know before saying yes.
        let evidence = if task.status == TaskStatus::Review && !self.task_slices(id).is_empty() {
            format!("{} (its slice is still alive)", proposal.evidence.trim())
        } else {
            proposal.evidence.trim().to_owned()
        };
        let kind = InboxKind::Permission {
            tool: TASK_DONE_PERMISSION.into(),
            input: json!({"task": id.0, "title": task.title, "evidence": evidence}),
            reason: None,
            suggestions: Vec::new(),
        };
        self.raise_titled(
            agent,
            kind,
            Waiter::TaskDone {
                task: id,
                others: Vec::new(),
            },
            proposal.title.as_deref(),
        );
        ok(format!(
            "Proposed marking task #{} done; it waits for the user's answer, and you will get a message.",
            id.0
        ))
    }

    /// `y` or `d` on an effort-status or task-done item.
    pub(crate) async fn answer_status_proposal(
        &mut self,
        id: dovetail_api::activity::inbox::InboxId,
        answer: PermissionAnswer,
    ) {
        let yes = !matches!(answer, PermissionAnswer::Deny { .. });
        let label = if yes { "allowed" } else { "denied" };
        let Some(entry) = self.resolve(id, Some(label.into())) else {
            return;
        };
        let agent = entry.item.agent;
        let others = entry.waiter.other_proposers();
        let because = match &answer {
            PermissionAnswer::Deny {
                message: Some(m), ..
            } => format!(": {m}"),
            _ => String::new(),
        };
        let text = match entry.waiter {
            Waiter::EffortStatus { effort, reopen, .. } => {
                let name = self
                    .tracking
                    .efforts
                    .get(&effort)
                    .map_or_else(|| effort.0.to_string(), |e| e.name.clone());
                let (status, verb) = if reopen {
                    (EffortStatus::Open, "reopen")
                } else {
                    (EffortStatus::Closed, "close")
                };
                if !yes {
                    format!(
                        "efforts_propose_close: the user declined to {verb} effort {name}{because}"
                    )
                } else {
                    match self
                        .db
                        .update_effort(effort, vec![EffortChange::Status(status)])
                        .await
                    {
                        Ok(changed) => {
                            self.effort_upserted(changed);
                            self.activity(
                                ActivityKind::Task,
                                Some(&agent),
                                format!("effort {name}: {verb}d by you"),
                            );
                            format!(
                                "efforts_propose_close: the user approved; effort {name} is now {}",
                                if reopen { "open" } else { "closed" }
                            )
                        }
                        Err(e) => {
                            self.fail(format!("could not {verb} effort {name}: {e}"));
                            format!(
                                "efforts_propose_close: the user approved, but effort {name} could not {verb}: {e}"
                            )
                        }
                    }
                }
            }
            Waiter::TaskDone { task, .. } => {
                if !yes {
                    format!(
                        "tasks_propose_done: the user declined to mark task #{} done{because}",
                        task.0
                    )
                } else {
                    self.mark_task_done(task).await
                }
            }
            _ => return,
        };
        for who in std::iter::once(agent).chain(others) {
            self.tell_agent(&who, text.clone());
            self.refresh_status(&who);
        }
    }

    async fn mark_task_done(&mut self, task: TaskId) -> String {
        if let Err(e) = self.finish_by_hand(task).await {
            self.fail(&e);
            return format!("tasks_propose_done: the user approved, but {e}");
        }
        match self
            .db
            .update_task(task, vec![TaskChange::Status(TaskStatus::Done)])
            .await
        {
            Ok(tasks) => {
                self.task_activity(task, &tasks, &[TaskChange::Status(TaskStatus::Done)]);
                self.emit_tasks(tasks);
                format!(
                    "tasks_propose_done: the user approved; task #{} is now done",
                    task.0
                )
            }
            Err(e) => {
                self.fail(format!("could not mark task #{} done: {e}", task.0));
                format!(
                    "tasks_propose_done: the user approved, but task #{} could not be marked \
                     done: {e}",
                    task.0
                )
            }
        }
    }
}

fn proposal_label_of(waiter: &Waiter) -> &'static str {
    match waiter {
        Waiter::TaskDone { .. } => "tasks_propose_done",
        _ => "efforts_propose_close",
    }
}
