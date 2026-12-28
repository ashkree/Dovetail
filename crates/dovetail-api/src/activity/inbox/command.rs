//! The `inbox` feature's commands.

use crate::conversation::Attachment;
use crate::inbox::InboxId;
use serde::{Deserialize, Serialize};

/// Needs you: what the UI asks the core to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxCommand {
    /// Answer a permission request.
    AnswerPermission {
        /// The inbox item.
        item: InboxId,
        /// The answer.
        answer: PermissionAnswer,
    },
    /// Answer a question.
    AnswerQuestion {
        /// The inbox item.
        item: InboxId,
        /// The answer.
        text: String,
    },
    /// Answer several questions of one agent at once, such as a round: the agent gets one
    /// message with all the answers. Questions left out stay open.
    AnswerRound {
        /// One answer for each question.
        answers: Vec<QuestionAnswer>,
    },
    /// The user's words about an open question, which stays open. The agent that asked gets the
    /// question, its options and these words; its chat shows them as "About ..." the question.
    TalkAbout {
        /// The question.
        item: InboxId,
        /// The user's words; may be empty when images are attached.
        text: String,
        /// Images to send with them, as with
        /// [`crate::conversation::ConversationCommand::Prompt`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<Attachment>,
    },
    /// Remove an inbox item without answering it.
    Dismiss {
        /// The inbox item.
        item: InboxId,
    },
}

/// The user's answer to a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionAnswer {
    /// Allow this once.
    Allow,
    /// Allow, and add the offered rule.
    AllowAlways,
    /// Deny, optionally telling Claude why.
    Deny {
        /// Reason passed back to Claude.
        message: Option<String>,
    },
}

/// The answer to one question of [`InboxCommand::AnswerRound`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswer {
    /// The question.
    pub item: InboxId,
    /// The answer: an option's label, or the user's own words.
    pub text: String,
}
