//! The `area` feature's commands.

use super::{AreaId, JobId};
use crate::task::TaskId;
use serde::{Deserialize, Serialize};

/// Areas: what the UI asks the core to do. Areas are made by the coordinator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaCommand {
    /// Replace an area's notes. Refused over [`super::NOTES_MAX`] characters.
    SetNotes {
        /// The area.
        area: AreaId,
        /// The notes now.
        notes: String,
        /// The notes they were written from. Refused when the area has others by now.
        from: String,
    },
    /// Give up a job that is not finished. Its branch stays.
    StopJob {
        /// The job.
        job: JobId,
    },
    /// Give a fresh worker a small job. It is closed when the job is over.
    StartHelper {
        /// The task it works on. Left out, one is made from `name` and `brief`.
        task: Option<TaskId>,
        /// The title of that new task.
        name: String,
        /// What to do.
        brief: String,
        /// The repo it works in, by name. May be left out when the project has one.
        #[serde(default)]
        repo: Option<String>,
    },
    /// Close an area for good. Refused while it has a job.
    Close {
        /// The area.
        area: AreaId,
    },
}
