//! Tools of the `efforts` suite: list, create, update efforts, manage criteria, and update
//! "where was I" cards. Closing/reopening efforts and approving criteria remain user-only: an
//! agent can only propose a close, which waits in Needs you.

use dovetail_api::area::JobSize;
use dovetail_api::effort::{CriterionId, EffortId, EffortKind};
use dovetail_api::task::TaskId;
use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, criterion_id, effort_id, task_id, text};

/// Tools in the `efforts` suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffortTool {
    /// `efforts_list`: list efforts with criteria, "where was I" card and non-archived tasks.
    List(ListEfforts),
    /// `efforts_create`: create an effort.
    Create(CreateEffort),
    /// `efforts_update`: update an effort's name, kind or question/goal.
    Update(UpdateEffort),
    /// `efforts_add_criterion`: add an acceptance criterion to an effort.
    AddCriterion(AddCriterion),
    /// `efforts_update_criterion`: reword an acceptance criterion.
    UpdateCriterion(UpdateCriterion),
    /// `efforts_remove_criterion`: remove an open or claimed acceptance criterion.
    RemoveCriterion(RemoveCriterion),
    /// `efforts_set_where_was_i`: partially update an effort's "where was I" card.
    SetWhereWasI(SetWhereWasI),
    /// `efforts_propose_close`: ask the user to close (or reopen) an effort.
    ProposeClose(ProposeClose),
    /// `efforts_propose_plan`: show the user a plan for their go.
    ProposePlan(ProposePlan),
}

impl EffortTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            EffortTool::List(_) => "efforts_list",
            EffortTool::Create(_) => "efforts_create",
            EffortTool::Update(_) => "efforts_update",
            EffortTool::AddCriterion(_) => "efforts_add_criterion",
            EffortTool::UpdateCriterion(_) => "efforts_update_criterion",
            EffortTool::RemoveCriterion(_) => "efforts_remove_criterion",
            EffortTool::SetWhereWasI(_) => "efforts_set_where_was_i",
            EffortTool::ProposeClose(_) => "efforts_propose_close",
            EffortTool::ProposePlan(_) => "efforts_propose_plan",
        }
    }

    pub(crate) fn validate(&self, _role: Role) -> Result<(), ToolError> {
        match self {
            EffortTool::List(_) => Ok(()),
            EffortTool::Create(c) => text("name", &c.name),
            EffortTool::Update(u) => {
                effort_id("id", u.id)?;
                if let Some(name) = &u.name {
                    text("name", name)?;
                }
                if u.name.is_none() && u.kind.is_none() && u.question_or_goal.is_none() {
                    return Err(ToolError::NothingToUpdateEffort);
                }
                Ok(())
            }
            EffortTool::AddCriterion(a) => {
                effort_id("effort", a.effort)?;
                text("text", &a.text)
            }
            EffortTool::UpdateCriterion(u) => {
                criterion_id(u.id)?;
                text("text", &u.text)
            }
            EffortTool::RemoveCriterion(r) => criterion_id(r.id),
            EffortTool::ProposeClose(p) => {
                effort_id("effort", p.effort)?;
                text("why", &p.why)
            }
            EffortTool::ProposePlan(p) => {
                effort_id("effort", p.effort)?;
                if p.jobs.is_empty() {
                    return Err(ToolError::Empty("jobs"));
                }
                for job in &p.jobs {
                    task_id("task", job.task)?;
                    text("area", &job.area)?;
                }
                text("plan", &p.plan)
            }
            EffortTool::SetWhereWasI(s) => {
                effort_id("effort", s.effort)?;
                if s.last_done.is_none() && s.waits_on_you.is_none() && s.next_step.is_none() {
                    return Err(ToolError::NothingToUpdateWhereWasI);
                }
                Ok(())
            }
        }
    }
}

/// `efforts_list`: list the project's efforts, their criteria, "where was I" cards and tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListEfforts {
    /// Also include closed efforts.
    pub include_closed: bool,
}

/// `efforts_create`: create a new effort.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateEffort {
    /// Name; converted to lower kebab case and must be unique in the project.
    pub name: String,
    /// What sort of work it is.
    pub kind: EffortKind,
    /// The question it answers or the goal it reaches.
    #[serde(default)]
    pub question_or_goal: String,
}

/// `efforts_update`: change an effort's name, kind or question/goal. Closing or reopening stays
/// user-only, so there is no `status` field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateEffort {
    /// The effort.
    pub id: EffortId,
    /// New name; converted to lower kebab case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<EffortKind>,
    /// New question or goal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_or_goal: Option<String>,
}

/// `efforts_add_criterion`: add an open acceptance criterion to an effort.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddCriterion {
    /// The effort.
    pub effort: EffortId,
    /// What must be true.
    pub text: String,
}

/// `efforts_update_criterion`: reword an acceptance criterion, keeping its state and evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCriterion {
    /// The criterion.
    pub id: CriterionId,
    /// The new wording.
    pub text: String,
}

/// `efforts_remove_criterion`: remove an open or claimed criterion, clearing any tasks linked to
/// it. Refused for a `met` criterion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveCriterion {
    /// The criterion.
    pub id: CriterionId,
}

/// `efforts_set_where_was_i`: partially update an effort's "where was I" card. Omitted fields
/// keep their current value; an empty string clears that field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetWhereWasI {
    /// The effort.
    pub effort: EffortId,
    /// The last thing that got done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_done: Option<String>,
    /// What is waiting on the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_on_you: Option<String>,
    /// What comes next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
}

/// `efforts_propose_close`: ask the user to close an effort, or with `reopen` to reopen it. It
/// waits in Needs you; the effort changes only on the user's yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposeClose {
    /// The effort.
    pub effort: EffortId,
    /// Why it should be closed (or reopened), specific enough for the user to decide.
    pub why: String,
    /// Propose reopening a closed effort instead.
    #[serde(default)]
    pub reopen: bool,
    /// A short gist of what the user is asked, about 60 characters, shown in the side panel's
    /// Needs you list (task #69). Left out, the panel uses the first sentence instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// One job of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanJob {
    /// The task that is done, one of the effort's.
    pub task: TaskId,
    /// The area that does it, by name.
    pub area: String,
    /// The tasks of the same plan whose jobs have to be finished first.
    #[serde(default)]
    pub after: Vec<TaskId>,
}

/// `efforts_propose_plan`: the plan of an effort's next build. It waits for the user's go; nothing
/// of it starts before that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposePlan {
    /// The effort.
    pub effort: EffortId,
    /// Its jobs, one for each task. More than one only when each is really big.
    pub jobs: Vec<PlanJob>,
    /// The repo, by name; left out, the repo of the areas' paths, or the project's only one.
    #[serde(default)]
    pub repo: Option<String>,
    /// How big it is; left out, as before, or medium, or large when it has several jobs.
    #[serde(default)]
    pub size: Option<JobSize>,
    /// The plan: at most one page.
    pub plan: String,
}
