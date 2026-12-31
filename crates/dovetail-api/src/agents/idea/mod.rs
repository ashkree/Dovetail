//! The `idea` feature: thinking something through in a chat that does not see the code (ADR 0040).
//!
//! An idea is a chat and the one page it writes. No other agent reads the page before the user
//! sends it to the coordinator.

mod apply;
mod command;
mod event;
pub(crate) use apply::apply;
pub use command::IdeaCommand;
pub use event::IdeaEvent;

use crate::agent::AgentId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Most characters of an idea's page that clients get. The file may be longer.
pub const IDEA_PAGE_MAX: usize = 40_000;

/// An idea's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IdeaId(pub i64);

/// Something the user thinks through, until they close it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Idea {
    /// Its id.
    pub id: IdeaId,
    /// What it is about, from the user's first words.
    pub title: String,
    /// The file its page is in.
    pub file: PathBuf,
    /// The page as last read, cut at [`IDEA_PAGE_MAX`]; empty until the chat has written it.
    pub page: String,
    /// When the user last sent the page to the coordinator, in Unix milliseconds.
    pub sent_ms: Option<i64>,
    /// The page says something else than when it was sent.
    pub changed: bool,
}

/// The agent whose chat idea `id` is.
pub fn idea_agent(id: IdeaId) -> AgentId {
    AgentId(format!("idea-{}", id.0))
}

/// The idea that `agent` is the chat of. Only for agents of kind
/// [`Ideate`](crate::agent::AgentKind::Ideate): others may have such a name.
pub fn agent_idea(agent: &AgentId) -> Option<IdeaId> {
    Some(IdeaId(agent.0.strip_prefix("idea-")?.parse().ok()?))
}
