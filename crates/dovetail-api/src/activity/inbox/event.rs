//! The `inbox` feature's events.

use crate::inbox::{InboxId, InboxItem};
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, or an answer, in the feature `inbox`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
// An item is the point of the event; boxing it would only add an allocation to each.
#[allow(clippy::large_enum_variant)]
pub enum InboxEvent {
    /// An item arrived in Needs you, or an existing one changed.
    Upserted(InboxItem),
    /// An item left Needs you.
    Resolved {
        /// The item.
        id: InboxId,
    },
}
