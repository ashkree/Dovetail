//! Tools of the `areas` suite (ADR 0038, ADR 0040): the coordinator's areas and their jobs.

use dovetail_api::area::{AreaPath, JobId, JobSize};
use dovetail_api::model::{DriverKind, ReasoningEffort};
use dovetail_api::task::TaskId;
use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, task_id, text};

/// Tools in the `areas` suite. Areas are named, not numbered: names are unique.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaTool {
    /// `areas_list`.
    List(ListAreas),
    /// `areas_create`.
    Create(CreateArea),
    /// `areas_update`.
    Update(UpdateArea),
    /// `areas_close`.
    Close(CloseArea),
    /// `areas_start_job`.
    StartJob(StartJob),
    /// `areas_decide_job`.
    DecideJob(DecideJob),
}

impl AreaTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            AreaTool::List(_) => "areas_list",
            AreaTool::Create(_) => "areas_create",
            AreaTool::Update(_) => "areas_update",
            AreaTool::Close(_) => "areas_close",
            AreaTool::StartJob(_) => "areas_start_job",
            AreaTool::DecideJob(_) => "areas_decide_job",
        }
    }

    pub(crate) fn validate(&self, _role: Role) -> Result<(), ToolError> {
        match self {
            AreaTool::List(_) => Ok(()),
            AreaTool::Create(a) => text("name", &a.name),
            AreaTool::Update(a) => {
                text("area", &a.area)?;
                if a.name.is_none() && a.paths.is_none() && a.notes.is_none() {
                    return Err(ToolError::NothingToUpdateArea);
                }
                a.name.as_deref().map_or(Ok(()), |n| text("name", n))
            }
            AreaTool::Close(a) => text("area", &a.area),
            AreaTool::StartJob(j) => {
                j.area.as_deref().map_or(Ok(()), |a| text("area", a))?;
                task_id("task", j.task)?;
                text("brief", &j.brief)?;
                j.model.as_deref().map_or(Ok(()), |m| text("model", m))
            }
            AreaTool::DecideJob(d) => match d.decision {
                JobDecision::Continue => text("message", &d.message),
                JobDecision::Drop => Ok(()),
            },
        }
    }
}

/// `areas_list`: every open area, on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListAreas {}

/// `areas_create`: a new area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateArea {
    /// Its name, one or two plain words.
    pub name: String,
    /// The files it looks after.
    #[serde(default)]
    pub paths: Vec<AreaPath>,
    /// Its first notes.
    #[serde(default)]
    pub notes: String,
}

/// `areas_update`: change an area's name, paths or notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateArea {
    /// The area, by name.
    pub area: String,
    /// Its new name.
    #[serde(default)]
    pub name: Option<String>,
    /// All its paths now.
    #[serde(default)]
    pub paths: Option<Vec<AreaPath>>,
    /// Its whole notes now.
    #[serde(default)]
    pub notes: Option<String>,
}

/// `areas_close`: close an area, or merge it into another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseArea {
    /// The area, by name.
    pub area: String,
    /// The area that gets its paths and notes.
    #[serde(default)]
    pub into: Option<String>,
}

/// `areas_start_job`: give an area, or a helper, a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartJob {
    /// The area, by name. Left out, a helper is made for the job.
    #[serde(default)]
    pub area: Option<String>,
    /// The gist the user reads first when the start waits for approval.
    #[serde(default)]
    pub title: Option<String>,
    /// An existing task.
    pub task: TaskId,
    /// What to do, complete in itself.
    pub brief: String,
    /// Small work is not reviewed.
    #[serde(default)]
    pub size: JobSize,
    /// The repo, by name; left out, the repo of the area's paths, or the project's only one.
    #[serde(default)]
    pub repo: Option<String>,
    /// The model; left out, `sonnet`.
    #[serde(default)]
    pub model: Option<String>,
    /// The effort; left out, Claude Code's default.
    #[serde(default)]
    pub effort: Option<ReasoningEffort>,
    /// What a helper runs on; left out, Claude Code. Areas always run on that.
    #[serde(default)]
    pub driver: Option<DriverKind>,
}

/// `areas_decide_job`: answer a job that stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecideJob {
    /// The job.
    pub job: JobId,
    /// Go on, or give up.
    pub decision: JobDecision,
    /// What the area is told; required to go on.
    #[serde(default)]
    pub message: String,
}

/// What becomes of a job that stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobDecision {
    /// It goes on in the stage it stopped in, with the message.
    Continue,
    /// It is given up; its branch stays.
    Drop,
}
