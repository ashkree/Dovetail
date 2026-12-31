//! The `idea` feature's events.

use super::{Idea, IdeaId};
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, in the feature `idea`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeaEvent {
    /// An idea was started, or its page changed or was sent.
    Upserted(Idea),
    /// An idea was closed. Its page stays on disk.
    Removed(IdeaId),
}
