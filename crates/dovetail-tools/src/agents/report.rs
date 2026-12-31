//! Tools of the `core` suite (the `report` feature): questions, status, and the decision log.

use dovetail_api::decision::{Alternative, DecisionId};
use dovetail_api::inbox::{InboxId, OptionMark, QuestionOption};
use dovetail_api::task::TaskId;
use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, task_id, text};

/// Tools in the `core` suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTool {
    /// `core_ask_user`.
    AskUser(AskUser),
    /// `core_add_option`.
    AddOption(AddOption),
    /// `core_withdraw_question`.
    WithdrawQuestion(WithdrawQuestion),
    /// `core_report_status`.
    ReportStatus(ReportStatus),
    /// `core_log_decision`.
    LogDecision(LogDecision),
}

impl ReportTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            ReportTool::AskUser(_) => "core_ask_user",
            ReportTool::AddOption(_) => "core_add_option",
            ReportTool::WithdrawQuestion(_) => "core_withdraw_question",
            ReportTool::ReportStatus(_) => "core_report_status",
            ReportTool::LogDecision(_) => "core_log_decision",
        }
    }

    pub(crate) fn validate(&self, role: Role) -> Result<(), ToolError> {
        match self {
            ReportTool::AskUser(a) => a.validate(),
            ReportTool::AddOption(a) => {
                text("label", &a.label)?;
                text("why", &a.why)
            }
            ReportTool::WithdrawQuestion(_) => Ok(()),
            ReportTool::ReportStatus(r) => text("status", &r.status),
            ReportTool::LogDecision(_) if role == Role::Ideate => Err(ToolError::DecisionOfIdea),
            ReportTool::LogDecision(d) => {
                match (role, d.task) {
                    // Coordinators, effort leads, side chats, and Home have no task to default to.
                    (
                        Role::Coordinator
                        | Role::EffortLead
                        | Role::Reviewer
                        | Role::SideChat
                        | Role::Ideate
                        | Role::Ask
                        | Role::Home,
                        None,
                    ) => {
                        return Err(ToolError::DecisionNeedsTask);
                    }
                    (_, Some(task)) => task_id("task", task)?,
                    (Role::Slice | Role::Area, None) => {}
                }
                text("decision", &d.decision)
            }
        }
    }
}

/// `core_ask_user`: a question for the user's inbox. It never blocks: the call returns at once and the
/// answer arrives as a user message (ADR 0007). An old caller's `blocking` field is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUser {
    /// The question, self-contained; empty when `questions` asks a round.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub question: String,
    /// A short gist of what the user is asked, about 60 characters, shown in the side panel's
    /// Needs you list (task #69). Left out, the panel uses the first sentence instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The answers `question` offers, the recommended one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    /// Several questions asked together as one round, instead of `question` and `options`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<AskQuestion>,
}

/// One question of a round.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestion {
    /// The question, self-contained.
    pub question: String,
    /// Its own gist; left out, the panel uses the first sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The answers it offers, the recommended one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
}

impl AskUser {
    /// The questions asked, in order: the round, or the one question.
    pub fn into_questions(self) -> Vec<AskQuestion> {
        if self.questions.is_empty() {
            vec![AskQuestion {
                question: self.question,
                title: self.title,
                options: self.options,
            }]
        } else {
            self.questions
        }
    }

    fn validate(&self) -> Result<(), ToolError> {
        let single = !self.question.trim().is_empty() || !self.options.is_empty();
        if single && !self.questions.is_empty() {
            return Err(ToolError::OneQuestionOrARound);
        }
        for q in self.clone().into_questions() {
            text("question", &q.question)?;
            for option in &q.options {
                text("label", &option.label)?;
            }
        }
        Ok(())
    }
}

/// `core_add_option`: one more answer on an open question the same agent asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddOption {
    /// The question's number, as `core_ask_user` returned it.
    pub question: InboxId,
    /// The answer, in a few words.
    pub label: String,
    /// One line on why, or what it means.
    pub why: String,
    /// Whether it is the agent's idea or the user's own.
    pub mark: OptionMark,
}

/// `core_withdraw_question`: takes back an open question the same agent asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawQuestion {
    /// The question's number, as `core_ask_user` returned it.
    pub question: InboxId,
}

/// `core_report_status`: the agent's one-line status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportStatus {
    /// One line; the core cuts it at 120 characters.
    pub status: String,
}

/// `core_log_decision`: an entry in a task's decision log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogDecision {
    /// The task; required for the coordinator, a slice's own task by default.
    pub task: Option<TaskId>,
    /// The decision, one line.
    pub decision: String,
    /// The reason.
    pub why: Option<String>,
    /// Options considered and rejected.
    #[serde(default)]
    pub alternatives: Vec<Alternative>,
    /// The earlier entry it replaces.
    pub supersedes: Option<DecisionId>,
}
