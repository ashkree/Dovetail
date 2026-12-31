//! The `area` feature's events.

use super::{Area, AreaId};
use serde::{Deserialize, Serialize};

/// A change to the client's snapshot, in the feature `area`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaEvent {
    /// An area, or one of its jobs, was made or changed.
    Upserted(Area),
    /// An area was closed.
    Removed(AreaId),
}
