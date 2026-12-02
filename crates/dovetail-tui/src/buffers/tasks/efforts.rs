//! Shared effort-tree grouping and ordering used by both the sidebar tree (`TreeBuffer`) and
//! the full-width efforts tree (`EffortsTreeBuffer`).

use std::collections::HashSet;

use dovetail_api::{
    Snapshot,
    agents::agent::{Agent, AgentKind, AgentStatus},
    tracking::effort::{Effort, EffortId, EffortKind, EffortStatus, UNSORTED_EFFORT},
    tracking::task::{Task, TaskId, TaskStatus},
};

/// One effort with the tasks that show under it.
pub(super) struct EffortGroup<'a> {
    pub(super) id: EffortId,
    /// `None` for Unsorted when the snapshot does not list it.
    pub(super) effort: Option<&'a Effort>,
    pub(super) tasks: Vec<&'a Task>,
}

impl EffortGroup<'_> {
    /// Whether the effort has been closed by the user.
    pub(super) fn closed(&self) -> bool {
        self.effort
            .is_some_and(|e| e.status == EffortStatus::Closed)
    }

    /// Whether the effort holds any non-done, non-archived task.
    pub(super) fn has_open_tasks(&self) -> bool {
        self.tasks
            .iter()
            .any(|t| !matches!(t.status, TaskStatus::Done | TaskStatus::Archived))
    }
}

/// Resolves a task's effort id against the snapshot, falling back to [`UNSORTED_EFFORT`] when
/// the snapshot does not list it.
pub(crate) fn resolve_effort(snap: &Snapshot, id: EffortId) -> EffortId {
    if snap.efforts.iter().any(|e| e.id == id) {
        id
    } else {
        UNSORTED_EFFORT
    }
}

/// The first open non-`Unsorted` effort in id order, used as the default focused effort when
/// none has been chosen yet.
pub(crate) fn default_focused_effort(snap: &Snapshot) -> Option<EffortId> {
    snap.efforts
        .iter()
        .filter(|e| e.id != UNSORTED_EFFORT && e.status == EffortStatus::Open)
        .min_by_key(|e| e.id)
        .map(|e| e.id)
}

/// Non-archived tasks belonging to `id` in display order. Tasks whose effort the snapshot does
/// not list belong to [`UNSORTED_EFFORT`].
pub(super) fn effort_tasks(snap: &Snapshot, id: EffortId) -> Vec<&Task> {
    let listed: HashSet<EffortId> = snap.efforts.iter().map(|e| e.id).collect();
    let mut tasks: Vec<&Task> = snap
        .tasks
        .iter()
        .filter(|t| t.status != TaskStatus::Archived)
        .filter(|t| {
            if listed.contains(&t.effort) && t.effort != UNSORTED_EFFORT {
                t.effort == id
            } else {
                id == UNSORTED_EFFORT
            }
        })
        .collect();
    tasks.sort_by_key(|t| {
        (
            status_rank(t.status),
            t.p_level.is_none(),
            t.p_level,
            t.order,
            t.id,
        )
    });
    tasks
}

/// The efforts in display order: open ones, then closed ones, each in id order, then Unsorted
/// when it holds a task. A task whose effort the snapshot does not list shows under Unsorted, so
/// none is ever hidden. Archived tasks never show.
pub(super) fn effort_groups(snap: &Snapshot) -> Vec<EffortGroup<'_>> {
    let mut efforts: Vec<&Effort> = snap
        .efforts
        .iter()
        .filter(|e| e.id != UNSORTED_EFFORT)
        .collect();
    efforts.sort_by_key(|e| (e.status == EffortStatus::Closed, e.id));
    let mut groups: Vec<EffortGroup> = efforts
        .into_iter()
        .map(|e| EffortGroup {
            id: e.id,
            effort: Some(e),
            tasks: effort_tasks(snap, e.id),
        })
        .collect();
    let unsorted = effort_tasks(snap, UNSORTED_EFFORT);
    if !unsorted.is_empty() {
        groups.push(EffortGroup {
            id: UNSORTED_EFFORT,
            effort: snap.efforts.iter().find(|e| e.id == UNSORTED_EFFORT),
            tasks: unsorted,
        });
    }
    groups
}

/// Work under way first, then what waits, then what is finished.
pub(super) fn status_rank(status: TaskStatus) -> u8 {
    match status {
        TaskStatus::Review => 0,
        TaskStatus::InProgress => 1,
        TaskStatus::Todo => 2,
        TaskStatus::Done => 3,
        TaskStatus::Archived => 4,
    }
}

/// Slices still running on the effort's tasks.
pub(super) fn running_slices(snap: &Snapshot, tasks: &[&Task]) -> usize {
    let ids: HashSet<TaskId> = tasks.iter().map(|t| t.id).collect();
    snap.agents
        .iter()
        .filter(|a| a.kind == AgentKind::Slice && a.status != AgentStatus::Done)
        .filter(|a| a.task.is_some_and(|t| ids.contains(&t)))
        .count()
}

/// The active (non-`Done`) effort lead for `effort`, if one is running.
pub(super) fn effort_lead(snap: &Snapshot, effort: EffortId) -> Option<&Agent> {
    snap.agents.iter().find(|a| {
        a.kind == AgentKind::EffortLead
            && a.effort_id == Some(effort)
            && a.status != AgentStatus::Done
    })
}

/// An effort's kind in a single word.
pub(crate) fn kind_word(kind: EffortKind) -> &'static str {
    match kind {
        EffortKind::Feature => "feature",
        EffortKind::Fix => "fix",
        EffortKind::Cleanup => "cleanup",
        EffortKind::Research => "research",
        EffortKind::Experiment => "experiment",
    }
}
