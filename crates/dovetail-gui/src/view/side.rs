//! The sidebar.

use dovetail_api::agent::AgentStatus;
use serde::Serialize;

use super::Shown;
use crate::state::State;

/// The sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Side {
    /// The open project's name; `None` on Home.
    pub project: Option<String>,
    /// Its agents.
    pub agents: Vec<AgentRow>,
}

/// One agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AgentRow {
    /// Its id, for `chat_slice` and `Act`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// It is in the middle of a turn.
    pub working: bool,
}

/// The sidebar for `state`.
pub fn side(state: &State, _shown: &Shown) -> Side {
    let snap = state.snap();
    Side {
        project: snap.project.as_ref().map(|p| p.name.clone()),
        agents: snap
            .agents
            .iter()
            .map(|a| AgentRow {
                id: a.id.0.clone(),
                name: a.name.clone(),
                working: a.status == AgentStatus::Working,
            })
            .collect(),
    }
}
