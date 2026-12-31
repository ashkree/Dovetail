//! The `inbox` feature: Needs you, everything waiting on the user, and how the user answers.

mod apply;
mod command;
mod event;
pub(crate) use apply::apply;
pub use command::{InboxCommand, PermissionAnswer, QuestionAnswer};
pub use event::InboxEvent;

use crate::agent::AgentId;
use crate::decision::Alternative;
use crate::research::{Evidence, ProposalKind};
use crate::task::TaskId;
use serde::{Deserialize, Serialize};

/// Identifies an inbox item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InboxId(pub u64);

/// An entry in Needs you.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboxItem {
    /// Item id.
    pub id: InboxId,
    /// The agent it came from.
    pub agent: AgentId,
    /// When it arrived, in Unix milliseconds.
    pub at_ms: i64,
    /// What it asks for.
    pub kind: InboxKind,
    /// A short gist (about 60 characters) the raising agent wrote for the side panel's Needs you
    /// list (task #69). `None` for items raised without one: Claude Code's own permission
    /// requests, finished turns, errors and rows from before it existed; those fall back to the
    /// first sentence of what the item says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The answers a question offers, the recommended one first; empty for a question without
    /// options and for every other kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    /// The round this question belongs to: the id of its first question, the same for all of
    /// them. `None` for a question asked alone and for every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<InboxId>,
}

/// One answer a question offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    /// The answer, in a few words. Picking it sends exactly this as the answer.
    pub label: String,
    /// One line on why, or what it means.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// How it got there, when it was added after the question was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<OptionMark>,
}

/// Why an option was added to an open question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionMark {
    /// Another idea from the agent.
    New,
    /// The user's own idea, from talking about the question.
    Yours,
}

impl OptionMark {
    /// The word shown beside the option.
    pub fn word(self) -> &'static str {
        match self {
            OptionMark::New => "new",
            OptionMark::Yours => "yours",
        }
    }
}

/// `options` as numbered lines, one each: the number picks it. The first is the recommended one.
pub fn numbered_options(options: &[QuestionOption]) -> String {
    let lines = options.iter().enumerate().map(|(i, o)| {
        let note = match o.mark {
            Some(mark) => format!(" ({})", mark.word()),
            None if i == 0 => " (recommended)".to_owned(),
            None => String::new(),
        };
        let why = match o.why.as_str() {
            "" => String::new(),
            why => format!(": {why}"),
        };
        format!("{}. {}{note}{why}", i + 1, o.label)
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// What the chat shows for the user's `words` about the question `gist` names.
pub fn about_question(gist: &str, words: &str) -> String {
    format!("About \"{gist}\"\n\n{words}")
}

/// What the chat shows for answers sent together, each given with its question's gist: one
/// answer alone as it is, several as a list.
pub fn shown_answers(answers: &[(&str, &str)]) -> String {
    if let [(_, answer)] = answers {
        return (*answer).to_owned();
    }
    let lines = answers
        .iter()
        .map(|(gist, answer)| format!("- {gist}: {answer}"));
    lines.collect::<Vec<_>>().join("\n")
}

impl InboxItem {
    /// The answer that `input` stands for: the number of an option means its label, anything
    /// else is the user's own words.
    pub fn answer_from(&self, input: &str) -> String {
        input
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| self.options.get(n.checked_sub(1)?))
            .map_or_else(|| input.to_owned(), |o| o.label.clone())
    }

    /// What a question is about, in one line: its title, or else its first line.
    pub fn gist(&self) -> &str {
        match (&self.title, &self.kind) {
            (Some(title), _) => title,
            (None, InboxKind::Question { text }) => text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or_default(),
            (None, _) => "",
        }
    }
}

/// Longest inbox title kept, in characters; the core cuts longer ones.
pub const TITLE_MAX: usize = 80;

/// An agent-written inbox title, trimmed to one line and cut at [`TITLE_MAX`] characters;
/// `None` when blank.
pub fn clean_title(title: Option<&str>) -> Option<String> {
    let line = title?.lines().map(str::trim).find(|l| !l.is_empty())?;
    if line.chars().count() <= TITLE_MAX {
        return Some(line.to_owned());
    }
    let cut: String = line.chars().take(TITLE_MAX - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

/// What an inbox item asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// Allow or deny a tool use.
    Permission {
        /// Tool name.
        tool: String,
        /// Tool input as sent by Claude Code.
        input: serde_json::Value,
        /// Why it was escalated, when given.
        reason: Option<String>,
        /// Rules offered for "always allow".
        suggestions: Vec<RuleSuggestion>,
    },
    /// A `core_ask_user` question.
    Question {
        /// The question.
        text: String,
    },
    /// The agent's turn ended; at most one per agent (ADR 0001).
    FinishedTurn {
        /// Start of its last message.
        preview: String,
    },
    /// A driver error, crash or memory kill.
    Error {
        /// What went wrong.
        text: String,
    },
    /// A research finding of a coordinator subagent that ran with no round open, stored with no
    /// task until the user files it (`y`) or drops it (`d`).
    UnfiledFinding {
        /// The stored finding (its own id sequence until it is filed).
        finding: i64,
        /// Its label, from the subagent's description.
        label: String,
        /// How many sources it fetched or read.
        sources: u32,
    },
    /// Tangents has tangents nobody has triaged yet: raised on the first open of a day (ADR
    /// 0012's morning path). Opening it lists them, to file into a project, start a task from,
    /// or drop (ADR 0017).
    NewTangents {
        /// How many.
        count: u32,
    },
    /// A `research_propose` call: an idea or a decision the coordinator wants the user to accept
    /// (ADR 0015). Nothing is written until `y`.
    Proposal {
        /// The research task (the question).
        task: TaskId,
        /// Idea or decision.
        kind: ProposalKind,
        /// The idea, or the decision in one line.
        text: String,
        /// The findings and sources behind it; never empty for a decision.
        evidence: Vec<Evidence>,
        /// Why, if given.
        #[serde(default)]
        why: Option<String>,
        /// Options considered and not taken (decisions).
        #[serde(default)]
        alternatives: Vec<Alternative>,
    },
}

/// The `tool` of the Permission item Dovetail raises itself for a `project_start_slice` that needs
/// approval (ADR 0004). Its input is `{task, name, brief}`.
pub const START_SLICE_PERMISSION: &str = "start_slice";

/// The `tool` of the Permission item Dovetail raises itself for an `areas_start_job` that needs
/// approval (ADR 0040). Its input is `{area, task, name, brief, size, repo, model, effort}`.
pub const START_JOB_PERMISSION: &str = "start_job";

/// The `tool` of the Permission item with a build's plan, raised by `efforts_propose_plan` (ADR
/// 0040): `y` is the user's go, `d` with a message asks for a change. Its input is `{build, effort,
/// name, plan}`; how the build is now is in [`crate::effort::Effort::build`].
pub const PLAN_PERMISSION: &str = "Plan";

/// The `tool` of the Permission item that asks before removing a slice worktree with unsaved
/// work. Its input is `{worktree, branch, uncommitted: [..], unpushed_commits}`.
pub const REMOVE_WORKTREE_PERMISSION: &str = "Remove worktree";

/// The `tool` of the Permission item raised at open when a session's take-over lock was left by
/// a crash and Dovetail cannot tell whether its native `claude` still runs (M14). `y` releases
/// the lock, `d` keeps it. Its input is `{session, reason}`.
pub const RELEASE_TAKEOVER_PERMISSION: &str = "Release take-over lock";

/// The `tool` of the Permission item raised when an upgrade build is staged (ADR 0014): `y`
/// restarts once every agent is idle, `d` leaves the build for the next ordinary quit. Its input
/// is `{source, differing: [..], waiting: [..], restarting}`: where the build came from, the role
/// prompts, skill files and recipe whose installed copy differs (never overwritten), the agents
/// `y` still waits for, and whether `y` was pressed.
pub const UPGRADE_READY_PERMISSION: &str = "Upgrade ready";

/// The `tool` of the Permission item raised by `efforts_propose_close` (or by the user approving an
/// effort's last criterion): `y` closes the effort, `d` keeps it open. Its input is
/// `{effort, name, why}`.
pub const CLOSE_EFFORT_PERMISSION: &str = "Close effort";

/// The `tool` of the Permission item raised by `efforts_propose_close` with `reopen`: `y` reopens
/// the effort. Its input is `{effort, name, why}`.
pub const REOPEN_EFFORT_PERMISSION: &str = "Reopen effort";

/// The `tool` of the Permission item raised by `tasks_propose_done`: `y` marks the task done.
/// Its input is `{task, title, evidence}`.
pub const TASK_DONE_PERMISSION: &str = "Mark task done";

/// The `tool` of the Permission item raised by `config_propose` (task #59): `y` writes the
/// changes to `config.toml` and reloads it, `d` leaves the file. Its input is `{why, diff,
/// changes: [{key, before, after, applies}], cautions: [..]}`: the changed lines (`- old`,
/// `+ new`), each change and how it takes effect, and the warnings to read first.
pub const CONFIG_CHANGE_PERMISSION: &str = "Change config";

/// A permission rule Claude Code offers for "always allow".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSuggestion {
    /// Short human-readable form, such as `Bash(cargo test:*)`.
    pub label: String,
    /// The suggestion as Claude Code sent it, to echo back.
    pub raw: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_trimmed_to_its_first_line() {
        assert_eq!(
            clean_title(Some("  Merge it?  \nmore")).as_deref(),
            Some("Merge it?")
        );
        assert_eq!(
            clean_title(Some("\n  \nSecond line")).as_deref(),
            Some("Second line")
        );
    }

    #[test]
    fn a_number_picks_an_option_and_anything_else_is_the_users_own_answer() {
        let option = |label: &str| QuestionOption {
            label: label.into(),
            why: String::new(),
            mark: None,
        };
        let item = InboxItem {
            id: InboxId(1),
            agent: AgentId("coordinator".into()),
            at_ms: 0,
            kind: InboxKind::Question { text: "?".into() },
            title: None,
            options: vec![option("One"), option("Several")],
            round: None,
        };
        assert_eq!(item.answer_from(" 2 "), "Several");
        for own in ["0", "3", "both"] {
            assert_eq!(item.answer_from(own), own);
        }
    }

    #[test]
    fn a_blank_or_missing_title_is_none() {
        assert_eq!(clean_title(None), None);
        assert_eq!(clean_title(Some("   \n\t ")), None);
    }

    #[test]
    fn a_long_title_is_cut_at_the_limit_with_an_ellipsis() {
        let exact = "x".repeat(TITLE_MAX);
        assert_eq!(clean_title(Some(&exact)), Some(exact.clone()));
        let long = "é".repeat(TITLE_MAX + 20);
        let cut = clean_title(Some(&long)).unwrap();
        assert_eq!(cut.chars().count(), TITLE_MAX);
        assert!(cut.ends_with('…'));
    }
}
