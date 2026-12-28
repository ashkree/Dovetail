//! The open chat. The page holds only the messages near the screen: [`Chat`] says how many there
//! are, and [`slice`] hands out some of them.

use dovetail_api::agent::{AgentId, AgentKind, HOME_AGENT};
use dovetail_api::conversation::EntryKind;
use serde::Serialize;

use super::Shown;
use crate::format;
use crate::state::State;

/// The open chat, without its messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Chat {
    /// Whose chat it is.
    pub agent: String,
    /// How many rows it has.
    pub total: u32,
    /// Changes whenever a message does: ask for the rows on screen again.
    pub revision: u32,
}

/// Some rows of a chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Slice {
    /// How many rows the chat has.
    pub total: u32,
    /// The rows asked for; fewer at the end of the chat.
    pub rows: Vec<Row>,
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Row {
    /// Stays the same while the message grows or older ones load above it. Unique in its chat.
    pub id: String,
    /// The user wrote it.
    pub mine: bool,
    /// The message, ready to insert.
    pub html: String,
}

/// The open chat in `state`.
pub fn chat(state: &State, shown: &Shown) -> Chat {
    let snap = state.snap();
    let agent = shown.chat.clone().unwrap_or_else(|| {
        let coordinator = snap
            .agents
            .iter()
            .find(|a| a.kind == AgentKind::Coordinator);
        coordinator.map_or_else(|| AgentId(HOME_AGENT.into()), |a| a.id.clone())
    });
    let total = snap
        .conversations
        .get(&agent)
        .map_or(0, |tail| tail.entries.len());
    Chat {
        total: total.try_into().unwrap_or(u32::MAX),
        revision: state.chat_revision(&agent),
        agent: agent.0,
    }
}

/// Up to `count` rows of `agent`'s chat, from row `from` on.
pub fn slice(state: &State, agent: &AgentId, from: u32, count: u32) -> Slice {
    let Some(tail) = state.snap().conversations.get(agent) else {
        return Slice::default();
    };
    let rows = tail.entries.iter().skip(from as usize).take(count as usize);
    Slice {
        total: tail.entries.len().try_into().unwrap_or(u32::MAX),
        rows: rows
            .map(|entry| Row {
                id: entry.id.0.to_string(),
                mine: entry.kind == EntryKind::User,
                html: format::plain(&entry.text),
            })
            .collect(),
    }
}
