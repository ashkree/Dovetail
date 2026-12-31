//! What the overview lists (task #69): its four sections, worked out from the snapshot alone,
//! so the assignment is tested without drawing.
//!
//! - **Needs you**: inbox items, newest first, then claimed criteria waiting for approval.
//! - **Running now**: the agents at work, grouped by effort (Unsorted last). An agent counts
//!   while it works or sets up, while it waits on the user, and while its finished turn waits
//!   to be read. The coordinator's own subagents fold into one helpers row.
//! - **Queued**: slice starts waiting for a slot (`max_slices`), then the Now bucket's tasks
//!   nobody has started.
//! - **Idle**: open efforts with nothing running, then Unsorted's leftover tasks as one line.
//!
//! An empty section is left out.

use std::collections::HashSet;

use dovetail_api::{
    Snapshot,
    activity::inbox::{InboxItem, InboxKind},
    agents::agent::{Agent, AgentId, AgentKind, AgentStatus, QueuedSlice},
    tracking::effort::{
        Criterion, CriterionId, CriterionState, Effort, EffortId, EffortStatus, UNSORTED_EFFORT,
    },
    tracking::task::{Bucket, Task, TaskId, TaskStatus},
};

use super::super::tasks::efforts::{effort_groups, effort_tasks, resolve_effort};

/// A section of the panel, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// What waits on the user.
    NeedsYou,
    /// Agents at work, by effort.
    Running,
    /// Work waiting to start.
    Queued,
    /// Open efforts with nothing running.
    Idle,
}

impl Section {
    /// The heading.
    pub fn label(self) -> &'static str {
        match self {
            Section::NeedsYou => "Needs you",
            Section::Running => "Running now",
            Section::Queued => "Queued",
            Section::Idle => "Idle",
        }
    }
}

/// Identifies a row across rebuilds, so a live update never moves the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// A section heading; the cursor never rests on it.
    Header(Section),
    /// An inbox item.
    Item(dovetail_api::activity::inbox::InboxId),
    /// A claimed criterion.
    Criterion(CriterionId),
    /// The coordinator's helpers.
    Helpers,
    /// An effort heading in Running now.
    Effort(EffortId),
    /// A running agent.
    Agent(AgentId),
    /// A slice start waiting for a slot, by name.
    QueuedSlice(String),
    /// A Now task nobody has started.
    QueuedTask(TaskId),
    /// An effort with nothing running.
    IdleEffort(EffortId),
    /// Unsorted's leftover tasks.
    IdleUnsorted,
}

/// One row of the panel, with what drawing it needs.
#[derive(Debug, Clone)]
pub enum Entry<'a> {
    /// A section heading with how many rows the section holds.
    Header(Section, usize),
    /// An inbox item.
    Item(&'a InboxItem),
    /// A criterion an agent claims is met.
    Criterion(&'a Effort, &'a Criterion),
    /// The coordinator's subagents at work, as one row.
    Helpers {
        /// The coordinator.
        coordinator: &'a Agent,
        /// How many are working.
        count: usize,
    },
    /// An effort heading in Running now.
    Effort {
        /// The effort; Unsorted's id when the agents have none.
        id: EffortId,
        /// `None` for Unsorted, or an effort the snapshot does not list.
        effort: Option<&'a Effort>,
        /// How many agents run under it.
        agents: usize,
        /// Whether its agents show.
        open: bool,
    },
    /// A running agent.
    Agent {
        /// The agent.
        agent: &'a Agent,
        /// Its task.
        task: Option<&'a Task>,
        /// How it stands.
        state: RunState,
    },
    /// A slice start waiting for a slot.
    QueuedSlice(&'a QueuedSlice, Option<&'a Task>),
    /// A Now task nobody has started.
    QueuedTask(&'a Task),
    /// An open effort with nothing running.
    IdleEffort(&'a Effort),
    /// Unsorted's open tasks that are neither running nor queued.
    IdleUnsorted(usize),
}

impl Entry<'_> {
    /// The row's key.
    pub fn key(&self) -> RowKey {
        match self {
            Entry::Header(section, _) => RowKey::Header(*section),
            Entry::Item(item) => RowKey::Item(item.id),
            Entry::Criterion(_, c) => RowKey::Criterion(c.id),
            Entry::Helpers { .. } => RowKey::Helpers,
            Entry::Effort { id, .. } => RowKey::Effort(*id),
            Entry::Agent { agent, .. } => RowKey::Agent(agent.id.clone()),
            Entry::QueuedSlice(q, _) => RowKey::QueuedSlice(q.name.clone()),
            Entry::QueuedTask(t) => RowKey::QueuedTask(t.id),
            Entry::IdleEffort(e) => RowKey::IdleEffort(e.id),
            Entry::IdleUnsorted(_) => RowKey::IdleUnsorted,
        }
    }

    /// The effort the row belongs to, for `o`.
    pub fn effort(&self, snap: &Snapshot) -> Option<EffortId> {
        let of_task = |t: &Task| resolve_effort(snap, t.effort);
        match self {
            Entry::Criterion(e, _) | Entry::IdleEffort(e) => Some(e.id),
            Entry::Effort { id, .. } => Some(*id),
            Entry::Agent { agent, task, .. } => agent.effort_id.or(task.map(of_task)),
            Entry::QueuedSlice(_, task) => task.map(of_task),
            Entry::QueuedTask(t) => Some(of_task(t)),
            Entry::IdleUnsorted(_) => Some(UNSORTED_EFFORT),
            Entry::Item(item) => {
                let agent = snap.agents.iter().find(|a| a.id == item.agent)?;
                let task = agent
                    .task
                    .and_then(|id| snap.tasks.iter().find(|t| t.id == id));
                agent.effort_id.or(task.map(of_task))
            }
            Entry::Header(..) | Entry::Helpers { .. } => None,
        }
    }
}

/// How a running agent stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// Mid-turn.
    Working,
    /// Its worktree and session are being set up.
    SettingUp,
    /// It waits on the user.
    NeedsYou,
    /// Its turn ended and the user has not read it yet.
    Finished,
}

/// How a running agent stands, or `None` when it is not running (idle with nothing to read,
/// done, or failed).
fn run_state(agent: &Agent, finished: &HashSet<&AgentId>) -> Option<RunState> {
    match agent.status {
        AgentStatus::Working => Some(RunState::Working),
        AgentStatus::SettingUp => Some(RunState::SettingUp),
        AgentStatus::NeedsYou => Some(RunState::NeedsYou),
        AgentStatus::Idle if finished.contains(&agent.id) => Some(RunState::Finished),
        _ => None,
    }
}

/// Agents that get rows of their own in Running now: the sessions working on the project's
/// tasks and efforts. The coordinator is the main conversation and side chats have their own
/// panel; subagents show through their parent. An area shows while it has a job.
fn listed(agent: &Agent) -> bool {
    match agent.kind {
        AgentKind::Slice | AgentKind::EffortLead => true,
        AgentKind::Area | AgentKind::Reviewer => agent.task.is_some(),
        _ => false,
    }
}

/// The coordinator's subagents at work.
fn helpers(snap: &Snapshot) -> Option<(&Agent, usize)> {
    let coordinator = snap
        .agents
        .iter()
        .find(|a| a.kind == AgentKind::Coordinator)?;
    let count = snap
        .agents
        .iter()
        .filter(|a| {
            matches!(a.kind, AgentKind::Subagent { .. })
                && a.parent.as_ref() == Some(&coordinator.id)
                && a.status == AgentStatus::Working
        })
        .count();
    (count > 0).then_some((coordinator, count))
}

/// Whether a task is finished or put away: such work leaves the panel.
fn closed(task: &Task) -> bool {
    matches!(task.status, TaskStatus::Done | TaskStatus::Archived)
}

/// The panel's rows, top to bottom. `folded` holds the Running now efforts the user folded.
pub fn entries<'a>(snap: &'a Snapshot, folded: &HashSet<EffortId>) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    let task = |id: Option<TaskId>| id.and_then(|id| snap.tasks.iter().find(|t| t.id == id));

    // Needs you: inbox items and claimed criteria together, newest first.
    let mut items: Vec<&InboxItem> = snap.inbox.iter().collect();
    items.sort_by_key(|i| std::cmp::Reverse((i.at_ms, i.id)));
    let mut needs: Vec<(i64, Entry)> = items
        .into_iter()
        .map(|i| (i.at_ms, Entry::Item(i)))
        .chain(
            snap.efforts
                .iter()
                .filter(|e| e.status == EffortStatus::Open)
                .flat_map(|e| e.criteria.iter().map(move |c| (e, c)))
                .filter(|(_, c)| c.state == CriterionState::Claimed)
                // A claim from before claims had a time counts as the oldest.
                .map(|(e, c)| (c.claimed_ms.unwrap_or(0), Entry::Criterion(e, c))),
        )
        .collect();
    // Ties keep the order above (items by id, then criteria) so the list does not jump.
    needs.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    section(
        &mut out,
        Section::NeedsYou,
        needs.into_iter().map(|(_, e)| e).collect(),
    );

    // Running now.
    let finished: HashSet<&AgentId> = snap
        .inbox
        .iter()
        .filter(|i| matches!(i.kind, InboxKind::FinishedTurn { .. }))
        .map(|i| &i.agent)
        .collect();
    let mut running: Vec<(EffortId, &Agent, RunState)> = snap
        .agents
        .iter()
        .filter(|a| listed(a))
        .filter_map(|a| Some((a, run_state(a, &finished)?)))
        .map(|(a, state)| {
            let effort = a
                .effort_id
                .map(|e| resolve_effort(snap, e))
                .or_else(|| task(a.task).map(|t| resolve_effort(snap, t.effort)))
                .unwrap_or(UNSORTED_EFFORT);
            (effort, a, state)
        })
        .collect();
    running.sort_by_key(|(_, a, _)| (a.task, a.name.clone()));
    let mut rows = Vec::new();
    if let Some((coordinator, count)) = helpers(snap) {
        rows.push(Entry::Helpers { coordinator, count });
    }
    // Efforts in the efforts tree's order, then Unsorted (also for an effort it does not list).
    let mut order: Vec<EffortId> = effort_groups(snap)
        .iter()
        .map(|g| g.id)
        .filter(|id| *id != UNSORTED_EFFORT)
        .collect();
    order.push(UNSORTED_EFFORT);
    for id in &order {
        let agents: Vec<_> = running.iter().filter(|(e, ..)| e == id).collect();
        if agents.is_empty() {
            continue;
        }
        let open = !folded.contains(id);
        rows.push(Entry::Effort {
            id: *id,
            effort: snap
                .efforts
                .iter()
                .find(|e| e.id == *id && e.id != UNSORTED_EFFORT),
            agents: agents.len(),
            open,
        });
        if open {
            rows.extend(agents.iter().map(|(_, agent, state)| Entry::Agent {
                agent,
                task: task(agent.task),
                state: *state,
            }));
        }
    }
    section(&mut out, Section::Running, rows);

    // Queued.
    let started: HashSet<TaskId> = snap
        .agents
        .iter()
        .filter(|a| a.status != AgentStatus::Done)
        .filter_map(|a| a.task)
        .collect();
    let in_queue: HashSet<TaskId> = snap.slice_queue.iter().filter_map(|q| q.task).collect();
    let mut now: Vec<&Task> = snap
        .tasks
        .iter()
        .filter(|t| t.bucket == Some(Bucket::Now) && t.status == TaskStatus::Todo)
        .filter(|t| !started.contains(&t.id) && !in_queue.contains(&t.id))
        .collect();
    now.sort_by_key(|t| (t.p_level.is_none(), t.p_level, t.order, t.id));
    let queued_tasks: HashSet<TaskId> = now.iter().map(|t| t.id).collect();
    section(
        &mut out,
        Section::Queued,
        snap.slice_queue
            .iter()
            .map(|q| Entry::QueuedSlice(q, task(q.task)))
            .chain(now.into_iter().map(Entry::QueuedTask))
            .collect(),
    );

    // Idle.
    let busy: HashSet<EffortId> = running.iter().map(|(e, ..)| *e).collect();
    let mut rows: Vec<Entry> = effort_groups(snap)
        .into_iter()
        .filter_map(|g| g.effort)
        .filter(|e| e.id != UNSORTED_EFFORT && e.status == EffortStatus::Open)
        .filter(|e| !busy.contains(&e.id))
        .map(Entry::IdleEffort)
        .collect();
    let running_tasks: HashSet<TaskId> = running.iter().filter_map(|(_, a, _)| a.task).collect();
    let leftover = effort_tasks(snap, UNSORTED_EFFORT)
        .into_iter()
        .filter(|t| !closed(t))
        .filter(|t| !running_tasks.contains(&t.id) && !in_queue.contains(&t.id))
        .filter(|t| !queued_tasks.contains(&t.id))
        .count();
    if leftover > 0 {
        rows.push(Entry::IdleUnsorted(leftover));
    }
    section(&mut out, Section::Idle, rows);
    out
}

/// Adds a section with its heading, unless it is empty.
fn section<'a>(out: &mut Vec<Entry<'a>>, section: Section, rows: Vec<Entry<'a>>) {
    if rows.is_empty() {
        return;
    }
    let count = match section {
        // One per agent, a folded effort's too, and one for the coordinator's helpers row.
        Section::Running => rows
            .iter()
            .map(|r| match r {
                Entry::Effort { agents, .. } => *agents,
                Entry::Helpers { .. } => 1,
                _ => 0,
            })
            .sum(),
        _ => rows.len(),
    };
    out.push(Entry::Header(section, count));
    out.extend(rows);
}

/// The section a row is in.
pub fn section_of(entries: &[Entry], index: usize) -> Option<Section> {
    entries[..=index.min(entries.len().checked_sub(1)?)]
        .iter()
        .rev()
        .find_map(|e| match e {
            Entry::Header(s, _) => Some(*s),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use dovetail_api::{
        activity::inbox::InboxId,
        agents::agent::{PermissionMode, SessionLock},
        agents::model::DriverKind,
        tracking::effort::{EffortKind, WhereWasI},
    };

    use super::*;

    fn agent(id: &str, kind: AgentKind, status: AgentStatus, task: Option<i64>) -> Agent {
        Agent {
            id: AgentId(id.into()),
            name: id.into(),
            kind,
            parent: None,
            task: task.map(TaskId),
            effort_id: None,
            worktree: None,
            status,
            status_line: String::new(),
            memory_mb: None,
            cost_usd: 0.0,
            permission_mode: PermissionMode::Auto,
            context_pct: None,
            progress: None,
            last_activity_ms: 0,
            lock: SessionLock::Headless,
            model: None,
            effort: None,
            subagent_tokens: 0,
            tool: None,
            driver: DriverKind::Claude,
        }
    }

    fn task(id: i64, effort: i64, status: TaskStatus, bucket: Option<Bucket>) -> Task {
        Task {
            id: TaskId(id),
            title: format!("task {id}"),
            status,
            p_level: None,
            bucket,
            order: id,
            deps: vec![],
            notes: String::new(),
            pr: None,
            follow_up_of: None,
            coordinator_created: false,
            related: vec![],
            effort: EffortId(effort),
            criterion: None,
        }
    }

    fn effort(id: i64, name: &str, status: EffortStatus) -> Effort {
        Effort {
            build: None,
            id: EffortId(id),
            name: name.into(),
            kind: EffortKind::Feature,
            status,
            question_or_goal: String::new(),
            criteria: vec![],
            where_was_i: WhereWasI::default(),
        }
    }

    fn keys(snap: &Snapshot) -> Vec<RowKey> {
        entries(snap, &HashSet::new())
            .iter()
            .map(Entry::key)
            .collect()
    }

    /// Two open efforts and a closed one; `auth` has a working slice and a finished one, a Now
    /// task waits in `billing`, and Unsorted has a leftover task.
    fn world() -> Snapshot {
        Snapshot {
            efforts: vec![
                effort(2, "auth", EffortStatus::Open),
                effort(3, "billing", EffortStatus::Open),
                effort(4, "old", EffortStatus::Closed),
                effort(UNSORTED_EFFORT.0, "unsorted", EffortStatus::Open),
            ],
            tasks: vec![
                task(10, 2, TaskStatus::InProgress, None),
                task(11, 2, TaskStatus::InProgress, None),
                task(12, 3, TaskStatus::Todo, Some(Bucket::Now)),
                task(13, UNSORTED_EFFORT.0, TaskStatus::Todo, None),
                task(14, UNSORTED_EFFORT.0, TaskStatus::Done, None),
            ],
            agents: vec![
                agent(
                    "coordinator",
                    AgentKind::Coordinator,
                    AgentStatus::Working,
                    None,
                ),
                agent("s10", AgentKind::Slice, AgentStatus::Working, Some(10)),
                agent("s11", AgentKind::Slice, AgentStatus::Idle, Some(11)),
                agent("idle", AgentKind::Slice, AgentStatus::Idle, Some(13)),
            ],
            inbox: vec![InboxItem {
                options: Vec::new(),
                round: None,
                id: InboxId(1),
                agent: AgentId("s11".into()),
                at_ms: 5,
                kind: InboxKind::FinishedTurn {
                    preview: "done".into(),
                },
                title: None,
            }],
            ..Snapshot::default()
        }
    }

    #[test]
    fn rows_land_in_running_queued_and_idle() {
        let snap = world();
        assert_eq!(
            keys(&snap),
            vec![
                RowKey::Header(Section::NeedsYou),
                RowKey::Item(InboxId(1)),
                RowKey::Header(Section::Running),
                RowKey::Effort(EffortId(2)),
                RowKey::Agent(AgentId("s10".into())),
                // A finished turn waiting to be read keeps its agent in Running now.
                RowKey::Agent(AgentId("s11".into())),
                RowKey::Header(Section::Queued),
                RowKey::QueuedTask(TaskId(12)),
                RowKey::Header(Section::Idle),
                // `billing` has only a queued task: nothing runs there. Closed `old` is gone.
                RowKey::IdleEffort(EffortId(3)),
                // An idle slice with nothing to read is not running: its task is a leftover.
                RowKey::IdleUnsorted,
            ]
        );
    }

    #[test]
    fn empty_sections_are_left_out() {
        let mut snap = world();
        snap.inbox.clear();
        snap.tasks.retain(|t| t.id != TaskId(12));
        let keys = keys(&snap);
        assert!(!keys.contains(&RowKey::Header(Section::NeedsYou)));
        assert!(!keys.contains(&RowKey::Header(Section::Queued)));
        assert_eq!(keys[0], RowKey::Header(Section::Running));
        assert!(entries(&Snapshot::default(), &HashSet::new()).is_empty());
    }

    #[test]
    fn the_coordinators_subagents_collapse_into_one_helpers_row() {
        let mut snap = world();
        for (n, status) in [
            AgentStatus::Working,
            AgentStatus::Working,
            AgentStatus::Done,
        ]
        .into_iter()
        .enumerate()
        {
            let mut sub = agent(
                &format!("coordinator:toolu_{n}"),
                AgentKind::Subagent { background: true },
                status,
                None,
            );
            sub.parent = Some(AgentId("coordinator".into()));
            snap.agents.push(sub);
        }
        let rows = entries(&snap, &HashSet::new());
        let helpers: Vec<_> = rows
            .iter()
            .filter_map(|e| match e {
                Entry::Helpers { count, .. } => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(helpers, [2]);
        // Neither the coordinator nor its subagents get rows of their own.
        assert!(!rows.iter().any(|e| matches!(
            e.key(),
            RowKey::Agent(id) if id.0.starts_with("coordinator")
        )));
        let at = rows.iter().position(|e| e.key() == RowKey::Helpers);
        assert_eq!(
            section_of(&rows, at.expect("helpers")),
            Some(Section::Running)
        );
    }

    /// With only helpers running, the heading counts their row, never "Running now 0".
    #[test]
    fn the_helpers_row_counts_in_the_running_heading() {
        let mut snap = world();
        snap.agents.retain(|a| a.kind == AgentKind::Coordinator);
        let mut sub = agent(
            "coordinator:toolu_1",
            AgentKind::Subagent { background: true },
            AgentStatus::Working,
            None,
        );
        sub.parent = Some(AgentId("coordinator".into()));
        snap.agents.push(sub);
        let rows = entries(&snap, &HashSet::new());
        assert!(
            rows.iter()
                .any(|e| matches!(e, Entry::Header(Section::Running, 1))),
            "{:?}",
            rows.iter().map(Entry::key).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_folded_effort_hides_its_agents_but_keeps_its_count() {
        let snap = world();
        let folded = HashSet::from([EffortId(2)]);
        let rows = entries(&snap, &folded);
        assert!(!rows.iter().any(|e| matches!(e, Entry::Agent { .. })));
        assert!(
            rows.iter()
                .any(|e| matches!(e, Entry::Header(Section::Running, 2)))
        );
    }

    #[test]
    fn queued_slices_come_first_and_their_tasks_are_not_listed_twice() {
        let mut snap = world();
        snap.slice_queue = vec![QueuedSlice {
            name: "billing-1".into(),
            task: Some(TaskId(12)),
        }];
        let keys = keys(&snap);
        assert!(keys.contains(&RowKey::QueuedSlice("billing-1".into())));
        assert!(!keys.contains(&RowKey::QueuedTask(TaskId(12))));
    }

    #[test]
    fn claimed_criteria_sort_by_age_with_the_inbox_items() {
        let mut snap = world();
        let claim = |id, at| Criterion {
            claim_title: None,
            claimed_ms: at,
            id: CriterionId(id),
            effort: EffortId(2),
            text: "Login works".into(),
            state: CriterionState::Claimed,
            evidence: Some("PR #3".into()),
        };
        // The item is at 5: one claim is newer, one older, one has no time (oldest).
        snap.efforts[0].criteria = vec![claim(7, Some(9)), claim(8, Some(2)), claim(9, None)];
        let keys = keys(&snap);
        assert_eq!(
            keys[1..5],
            [
                RowKey::Criterion(CriterionId(7)),
                RowKey::Item(InboxId(1)),
                RowKey::Criterion(CriterionId(8)),
                RowKey::Criterion(CriterionId(9)),
            ]
        );
    }
}
