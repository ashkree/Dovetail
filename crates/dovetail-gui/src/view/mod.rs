//! What each part of the screen needs, made from the [`State`](crate::state::State). Each view is
//! made again after every change and sent when it differs, so keep them small and quick to make.

use dovetail_api::agent::{Agent, AgentId, AgentKind};
use dovetail_api::app::AppEvent;
use dovetail_api::{Event, Snapshot};
use serde::Serialize;

pub mod chat;
pub mod home;
pub mod page;
pub mod side;

/// What the user has open. Only this window knows it, and [`crate::act::perform`] changes it.
#[derive(Debug, Default)]
pub struct Shown {
    /// The open chat; `None` for the coordinator's.
    pub chat: Option<AgentId>,
}

/// What came of something the user just did, for events the snapshot does not keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    /// It could not be done.
    Failed {
        /// Why, for the user.
        message: String,
    },
}

/// The answer in `event`, if it is one.
pub fn answer(event: &Event) -> Option<Answer> {
    match event {
        Event::App(AppEvent::CommandFailed { message }) => Some(Answer::Failed {
            message: message.clone(),
        }),
        _ => None,
    }
}

/// The colours of running workers, as `parts/area.ts` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Teal,
    Rose,
    Lime,
    Sand,
    Sky,
    Clay,
}

/// The colour of worker `id`; `None` for everybody else. Workers take turns in the order they
/// started, counting finished ones, so a colour never changes while its worker runs.
pub fn tone(snap: &Snapshot, id: &AgentId) -> Option<Tone> {
    use Tone::{Clay, Lime, Rose, Sand, Sky, Teal};
    let mut workers = snap.agents.iter().filter(|a| a.kind == AgentKind::Slice);
    let turn = workers.position(|a| a.id == *id)?;
    [Teal, Rose, Lime, Sand, Sky, Clay].get(turn % 6).copied()
}

/// What a working agent does right now, in a few words: "Reading plan.md", or "Thinking" between
/// tools.
pub fn doing(agent: &Agent) -> String {
    let Some(tool) = &agent.tool else {
        return "Thinking".into();
    };
    let arg = tool.arg.lines().next().unwrap_or_default().trim();
    let file = arg.rsplit('/').next().unwrap_or(arg);
    let (verb, what) = match tool.name.as_str() {
        "Read" => ("Reading", file),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("Changing", file),
        "Write" => ("Writing", file),
        "Bash" => ("Running", arg),
        "Grep" | "Glob" | "LS" => ("Searching for", arg),
        "WebFetch" => ("Reading", arg),
        "WebSearch" => ("Searching the web for", arg),
        "Task" | "Agent" => ("Waiting for a helper", ""),
        "TodoWrite" | "TaskCreate" | "TaskUpdate" => ("Updating its list", ""),
        name => {
            // `mcp__dovetail__core_ask_user`: the last part says it.
            let name = name.rsplit("__").next().unwrap_or(name);
            ("Using", name.strip_prefix("core_").unwrap_or(name))
        }
    };
    format!("{verb} {what}").trim_end().to_owned()
}
