//! What is open beside the chat: a question, a worker, a report, a file.

use serde::Serialize;

use super::Shown;
use crate::state::State;

/// What is open beside the chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Page {
    /// Nothing.
    Closed,
}

/// The page that `shown` names.
pub fn page(_state: &State, _shown: &Shown) -> Page {
    Page::Closed
}
