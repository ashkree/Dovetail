//! The sidebar: who is working and on what, what comes next, and what is finished.

use std::collections::BTreeSet;

use dovetail_api::Snapshot;
use dovetail_api::agent::{Agent, AgentId, AgentKind, AgentStatus, TodoStatus};
use dovetail_api::inbox::{InboxItem, InboxKind};
use dovetail_api::task::{Task, TaskId, TaskStatus};
use serde::Serialize;

use super::{Shown, Tone, area, board, build, doing, idea, page, report, tone};
use crate::state::State;

/// The most rows of a section that only grows. The rest is for the finder.
const MOST: usize = 60;

/// The sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Side {
    /// The open project's name; `None` on Home.
    pub project: Option<String>,
    /// The running workers, in the order they started.
    pub workers: Vec<Worker>,
    /// The areas that have a job.
    pub areas: Vec<Worker>,
    /// The areas that are off.
    pub off: Vec<Worker>,
    /// Tasks that are started and have no worker now.
    pub started: Vec<Started>,
    /// Work that waits to be tried, or to be merged.
    pub trials: Vec<build::Trial>,
    /// The questions being researched.
    pub research: Vec<Study>,
    /// How many things about the goals wait for the user's yes.
    pub claims: u32,
    /// The ideas being worked out, the newest first.
    pub ideas: Vec<idea::IdeaRow>,
    /// Builds waiting for their turn, the next one first, then workers waiting for a free place.
    pub queue: Vec<Queued>,
    /// Tasks not started yet, in the order the user gave them.
    pub planned: Vec<TaskRow>,
    /// Finished tasks and reports, newest first.
    pub finished: Vec<Finished>,
}

/// A running worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Worker {
    /// Its id, for `Act`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its colour.
    pub tone: Tone,
    /// Whether it works.
    pub state: WorkerState,
    /// What it does right now, in a few words.
    pub now: String,
    /// Its job; while it waits for the user, what it asks.
    pub job: String,
    /// Its to-do list.
    pub steps: Vec<Step>,
    /// The request it cannot go on without, for `Act`.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub asks: Option<u64>,
}

/// Whether a worker works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    /// It works.
    Run,
    /// It waits for the user.
    Need,
    /// It has nothing to do.
    Idle,
    /// It stopped with an error.
    Bad,
}

/// One item of a to-do list, as `parts/ProgressStrip.tsx` draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Finished.
    Done,
    /// Being worked on.
    Run,
    /// Begun, and waiting for the user.
    Held,
    /// To come.
    Next,
}

/// A task that is started and has no worker now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Started {
    /// The task's number.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its title.
    pub title: String,
    /// Where it stands, in a few words.
    pub note: String,
    /// An area does it by its plan, so no worker starts on it.
    pub planned: bool,
}

/// A question being researched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Study {
    /// Its task's number.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// The question.
    pub title: String,
    /// What was found so far.
    pub findings: u32,
    /// It is being worked on, rather than waiting for its turn.
    pub running: bool,
    /// Something about it waits for the user's yes.
    pub waits: bool,
}

/// A worker waiting for a free place, or a build waiting for its turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Queued {
    /// Its name; for a build, the areas it needs.
    pub name: String,
    /// Its job, when it has a task.
    pub job: Option<String>,
    /// The task's number.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub task: Option<i64>,
    /// The build's id, for `Act`.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub build: Option<i64>,
}

/// A task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskRow {
    /// Its number.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its title.
    pub title: String,
    /// Where its plan stands, when there is one.
    pub note: Option<String>,
    /// An area does it by its plan, so no worker starts on it.
    pub planned: bool,
    /// The request for a go on its plan, for `Act`.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub asks: Option<u64>,
}

/// A finished task, or a finished report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Finished {
    /// The task's number.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its title.
    pub title: String,
    /// There is a report to read.
    pub report: bool,
    /// Something about it waits for the user's yes.
    pub waits: bool,
}

/// The sidebar for `state`.
pub fn side(state: &State, _shown: &Shown) -> Side {
    let snap = state.snap();
    let running = || {
        snap.agents
            .iter()
            .filter(|a| a.kind == AgentKind::Slice && a.status != AgentStatus::Done)
    };
    let studied = |t: &Task| snap.research.iter().find(|r| r.task == t.id);
    let being_studied = |t: &Task| {
        studied(t).is_some_and(|r| r.open_round().is_some() || r.queued_rounds().next().is_some())
    };
    // A task shows once: with its worker, in the queue, as research or to try, before anywhere else.
    let taken: BTreeSet<TaskId> = running()
        .filter_map(|a| a.task)
        .chain(snap.slice_queue.iter().filter_map(|q| q.task))
        .chain(
            snap.areas
                .iter()
                .flat_map(|a| &a.jobs)
                .filter(|j| j.state.is_open())
                .map(|j| j.task),
        )
        .chain(snap.tasks.iter().filter(|t| being_studied(t)).map(|t| t.id))
        .chain(build::tasks(snap))
        .collect();
    let free = || snap.tasks.iter().filter(|t| !taken.contains(&t.id));

    let has_report = |t: &Task| studied(t).is_some_and(|r| r.report_ms.is_some());
    let waits = |t: &Task| report::proposals(snap, t.id).next().is_some();
    let is_finished = |t: &Task| {
        t.status == TaskStatus::Done || (t.status != TaskStatus::Archived && has_report(t))
    };
    // The core does not say when a task was finished; its number is the closest there is.
    let mut finished: Vec<_> = free().filter(|t| is_finished(t)).collect();
    finished.sort_by_key(|t| std::cmp::Reverse(t.id));
    let mut planned: Vec<_> = free()
        .filter(|t| t.status == TaskStatus::Todo && !is_finished(t))
        .collect();
    planned.sort_by_key(|t| {
        (
            build::asks_go(snap, t.id).is_none(),
            t.bucket.is_none(),
            t.bucket,
            t.order,
        )
    });

    let (busy, off): (Vec<_>, Vec<_>) = snap.areas.iter().partition(|a| area::is_busy(snap, a));
    let rows = |areas: Vec<_>| areas.into_iter().map(|a| area::row(snap, a)).collect();
    Side {
        project: snap.project.as_ref().map(|p| p.name.clone()),
        workers: running().filter_map(|a| worker(snap, a)).collect(),
        areas: rows(busy),
        off: rows(off),
        started: free()
            .filter(|t| matches!(t.status, TaskStatus::InProgress | TaskStatus::Review))
            .filter(|t| !is_finished(t))
            .map(|t| Started {
                id: t.id.0,
                title: t.title.clone(),
                note: match (build::stands(snap, t.id), t.status) {
                    (Some(stands), _) => stands,
                    (None, TaskStatus::Review) => "Waits to be checked",
                    (None, _) => "Begun, and nobody works on it now",
                }
                .into(),
                planned: build::stands(snap, t.id).is_some(),
            })
            .collect(),
        trials: build::rows(snap),
        research: snap
            .tasks
            .iter()
            .filter(|t| being_studied(t))
            .filter_map(|t| {
                let research = studied(t)?;
                Some(Study {
                    id: t.id.0,
                    title: t.title.clone(),
                    findings: research.findings,
                    running: research.open_round().is_some(),
                    waits: waits(t),
                })
            })
            .collect(),
        claims: board::claims(snap).try_into().unwrap_or(u32::MAX),
        ideas: idea::rows(snap),
        queue: build::queue(snap)
            .chain(snap.slice_queue.iter().map(|q| Queued {
                name: q.name.clone(),
                job: q.task.and_then(|id| title(snap, id)),
                task: q.task.map(|id| id.0),
                build: None,
            }))
            .collect(),
        planned: planned
            .into_iter()
            .take(MOST)
            .map(|t| TaskRow {
                id: t.id.0,
                title: t.title.clone(),
                note: build::stands(snap, t.id).map(Into::into),
                planned: build::stands(snap, t.id).is_some(),
                asks: build::asks_go(snap, t.id),
            })
            .collect(),
        finished: finished
            .into_iter()
            .take(MOST)
            .map(|t| Finished {
                id: t.id.0,
                title: t.title.clone(),
                report: has_report(t),
                waits: waits(t),
            })
            .collect(),
    }
}

pub(super) fn title(snap: &Snapshot, id: TaskId) -> Option<String> {
    let task = snap.tasks.iter().find(|t| t.id == id)?;
    Some(task.title.clone())
}

/// Whether `agent` works, and what it does right now; `None` once it is closed.
pub fn at_work(agent: &Agent) -> Option<(WorkerState, String)> {
    let said = agent.status_line.trim();
    Some(match agent.status {
        AgentStatus::SettingUp => (WorkerState::Run, "Getting ready".into()),
        // Its own words change less often than its tools, and say more.
        AgentStatus::Working if said.is_empty() => (WorkerState::Run, doing(agent)),
        AgentStatus::Working => (WorkerState::Run, said.to_owned()),
        AgentStatus::NeedsYou => (WorkerState::Need, "needs you".into()),
        AgentStatus::Idle => (WorkerState::Idle, "idle".into()),
        AgentStatus::Error => (WorkerState::Bad, "went wrong".into()),
        AgentStatus::Done => return None,
    })
}

/// The row of `agent`, not an area's (`area::row`); `None` once it is closed.
pub fn worker(snap: &Snapshot, agent: &Agent) -> Option<Worker> {
    let (state, now) = at_work(agent)?;
    let said = agent.status_line.trim();
    let or_said = |text: &str| if said.is_empty() { text } else { said }.to_owned();
    let job = match state {
        WorkerState::Need => asks(snap, &agent.id).unwrap_or_else(|| or_said("Asks you something")),
        WorkerState::Bad => or_said("It stopped with an error"),
        WorkerState::Run | WorkerState::Idle => agent
            .task
            .and_then(|id| title(snap, id))
            .unwrap_or_default(),
    };
    let todos = snap
        .todos
        .iter()
        .filter(|t| t.created_by.as_ref() == Some(&agent.id));
    let steps = todos.map(|t| step(t.status, Some(state)));
    Some(Worker {
        id: agent.id.0.clone(),
        name: agent.name.clone(),
        tone: tone(snap, &agent.id)?,
        state,
        now,
        job,
        steps: steps.collect(),
        asks: page::asks(snap, &agent.id),
    })
}

/// How a to-do item of a worker in `state` shows. Nothing moves unless its worker does.
pub fn step(status: TodoStatus, state: Option<WorkerState>) -> Step {
    match (status, state) {
        (TodoStatus::Completed, _) => Step::Done,
        (TodoStatus::InProgress, Some(WorkerState::Run)) => Step::Run,
        (TodoStatus::InProgress, Some(WorkerState::Need)) => Step::Held,
        (TodoStatus::InProgress | TodoStatus::Pending, _) => Step::Next,
    }
}

/// What `agent` waits for, in one line.
fn asks(snap: &Snapshot, agent: &AgentId) -> Option<String> {
    let mut items: Vec<_> = snap.inbox.iter().filter(|i| i.agent == *agent).collect();
    // What it cannot go on without comes before "I am done".
    items.sort_by_key(|i| matches!(i.kind, InboxKind::FinishedTurn { .. }));
    let first_line = |text: &str| {
        let line = text.lines().next().unwrap_or_default();
        line.trim_start_matches(['#', ' ']).replace(['`', '*'], "")
    };
    Some(match items.first()? {
        InboxItem {
            title: Some(title), ..
        } => title.clone(),
        InboxItem {
            kind: InboxKind::Permission { tool, input, .. },
            ..
        } => {
            // The command itself is what the user must judge.
            let command = input.get("command").and_then(|c| c.as_str());
            match command.and_then(|c| c.lines().next()) {
                Some(command) => format!("May it run {command}?"),
                None => format!("May it use {tool}?"),
            }
        }
        InboxItem {
            kind: InboxKind::Question { text } | InboxKind::Error { text },
            ..
        } => first_line(text),
        InboxItem {
            kind: InboxKind::FinishedTurn { .. },
            ..
        } => "It is done, and waits for you".into(),
        _ => return None,
    })
}
