//! Tools of the `coordination` suite: reports, criterion claims and the end of a stage.

use dovetail_api::area::StageResult;
use dovetail_api::effort::CriterionId;
use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, text};

/// Tools in the `coordination` suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinationTool {
    /// `coordination_report` (ADR 0022): a slice's report to the coordinator.
    Report(Report),
    /// `coordination_claim_criterion` (decided 2026-11-16): say an acceptance criterion is met,
    /// with evidence; only the user approves it.
    ClaimCriterion(ClaimCriterion),
    /// `coordination_finish_stage` (ADR 0040): an area or its reviewer ends its stage of a job.
    FinishStage(FinishStage),
}

impl CoordinationTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            CoordinationTool::Report(_) => "coordination_report",
            CoordinationTool::ClaimCriterion(_) => "coordination_claim_criterion",
            CoordinationTool::FinishStage(_) => "coordination_finish_stage",
        }
    }

    pub(crate) fn validate(&self, role: Role) -> Result<(), ToolError> {
        match self {
            CoordinationTool::Report(r) => {
                if !matches!(role, Role::Slice | Role::Area | Role::EffortLead) {
                    return Err(ToolError::ReportFromNonSlice);
                }
                text("summary", &r.summary)
            }
            CoordinationTool::ClaimCriterion(c) => {
                if !matches!(
                    role,
                    Role::Slice | Role::Area | Role::Coordinator | Role::EffortLead
                ) {
                    return Err(ToolError::ClaimFromOtherRole);
                }
                if c.criterion.0 <= 0 {
                    return Err(ToolError::NotACriterionId);
                }
                text("evidence", &c.evidence)
            }
            CoordinationTool::FinishStage(f) => {
                text("why", &f.why)?;
                match (role, f.result) {
                    (Role::Area, StageResult::Back) => Err(ToolError::BadFinish(
                        "only a reviewer sends work back: end your stage with `pass` or `blocked`",
                    )),
                    (Role::Reviewer, StageResult::Back) if f.page.trim().is_empty() => {
                        Err(ToolError::BadFinish("give what you found in `page`"))
                    }
                    (Role::Area | Role::Reviewer, _) => Ok(()),
                    _ => Err(ToolError::FinishFromOtherRole),
                }
            }
        }
    }
}

/// `coordination_report`: what a slice tells the coordinator about its task (ADR 0022). It
/// goes through Dovetail, never by session name, so it cannot reach another project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Where the work stands.
    pub state: ReportState,
    /// What happened, in a line or two.
    pub summary: String,
    /// The pull request the report is about, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u32>,
}

/// Where a slice says its work stands, in a [`Report`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportState {
    /// Still working; something worth knowing happened.
    Progress,
    /// The work is ready for review.
    Done,
    /// It cannot go on without the coordinator.
    Blocked,
}

impl ReportState {
    /// The word shown in the report line.
    pub fn as_str(self) -> &'static str {
        match self {
            ReportState::Progress => "progress",
            ReportState::Done => "done",
            ReportState::Blocked => "blocked",
        }
    }
}

/// `coordination_claim_criterion`: an agent says an acceptance criterion is met and why. The
/// criterion becomes claimed and waits in the user's inbox; only the user can make it met.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimCriterion {
    /// The criterion's id.
    pub criterion: CriterionId,
    /// What shows it is met: a pull request, a test, a finding.
    pub evidence: String,
    /// The gist the user reads first in Needs you, about 60 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `coordination_finish_stage`: how the caller's stage of its job ended. Dovetail decides what
/// comes next (ADR 0040).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishStage {
    /// How it ended.
    pub result: StageResult,
    /// One line of why.
    pub why: String,
    /// The page it leaves: what was built, what the review found, where it landed.
    #[serde(default)]
    pub page: String,
    /// The area's whole notes now; required with `pass` at the end of a job.
    #[serde(default)]
    pub notes: String,
    /// What the user opens to try it, and what to look for; required with `pass` when the area
    /// has built something the user tries.
    #[serde(default)]
    pub to_try: String,
}
