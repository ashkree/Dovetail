//! The `effort` feature's commands.

use crate::area::JobSize;
use crate::effort::{BuildId, CriterionId, EffortChange, EffortId, NewEffort, WhereWasI};
use serde::{Deserialize, Serialize};

/// Efforts: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffortCommand {
    /// Create an effort. The core converts the name to lower kebab case
    /// ([`super::effort_name`]) and refuses an empty one or one already taken. It answers with
    /// [`super::EffortEvent::Upserted`].
    Create(NewEffort),
    /// Rename an effort; the name is converted as for [`EffortCommand::Create`]. Refused for
    /// Unsorted.
    Rename {
        /// The effort.
        id: EffortId,
        /// The new name, as typed.
        name: String,
    },
    /// Change fields of an effort. Closing Unsorted is refused.
    Update {
        /// The effort.
        id: EffortId,
        /// Changes, applied in order.
        patch: Vec<EffortChange>,
    },
    /// Replace an effort's "where was I" card.
    SetWhereWasI {
        /// The effort.
        id: EffortId,
        /// The card.
        where_was_i: WhereWasI,
    },
    /// Add an acceptance criterion to an effort; it starts open.
    AddCriterion {
        /// The effort.
        effort: EffortId,
        /// What must be true.
        text: String,
    },
    /// Reword a criterion; it keeps its state and evidence.
    UpdateCriterion {
        /// The criterion.
        id: CriterionId,
        /// What must be true.
        text: String,
    },
    /// Take a criterion away; tasks that served it serve none. Refused for a met one.
    RemoveCriterion {
        /// The criterion.
        id: CriterionId,
    },
    /// Say a criterion is met, with evidence: it becomes claimed and waits for the user.
    /// Refused for one already met.
    ClaimCriterion {
        /// The criterion.
        id: CriterionId,
        /// What the claim rests on.
        evidence: String,
    },
    /// Approve a criterion: it becomes met. Only the user can do this; there is no agent tool
    /// for it.
    ApproveCriterion {
        /// The criterion.
        id: CriterionId,
    },
    /// Send a claimed (or met) criterion back: it becomes open again and keeps its evidence. The
    /// coordinator is told, with `reason`.
    ReturnCriterion {
        /// The criterion.
        id: CriterionId,
        /// Why, for the coordinator.
        reason: Option<String>,
    },
    /// Move a build one place in the queue ([`crate::Snapshot::build_queue`]).
    MoveBuild {
        /// The build.
        build: BuildId,
        /// Towards the front.
        up: bool,
    },
    /// Change how big a build is, before its go.
    SetBuildSize {
        /// The build.
        build: BuildId,
        /// The size.
        size: JobSize,
    },
    /// The user tried a build and it is good: it is finished, or may land now. For one that is
    /// landing with no job left, that it has landed.
    Good {
        /// The build.
        build: BuildId,
    },
    /// The user tried a build and wants something changed: one more job in the area that did it.
    ChangeBuild {
        /// The build.
        build: BuildId,
        /// What, in the user's words.
        words: String,
    },
    /// Run the recipe's `try` command on a build, in the project's code copy.
    TryBuild {
        /// The build.
        build: BuildId,
    },
    /// End what [`EffortCommand::TryBuild`] started.
    StopTrying,
}
