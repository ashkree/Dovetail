//! What an inbox item says and how it is answered, shared by the overview's Needs you
//! section and the inbox detail.

use dovetail_api::{
    Command, Snapshot,
    activity::inbox::{
        CLOSE_EFFORT_PERMISSION, CONFIG_CHANGE_PERMISSION, InboxId, InboxItem, InboxKind,
        PLAN_PERMISSION, PermissionAnswer, RELEASE_TAKEOVER_PERMISSION, REMOVE_WORKTREE_PERMISSION,
        REOPEN_EFFORT_PERMISSION, START_JOB_PERMISSION, START_SLICE_PERMISSION,
        TASK_DONE_PERMISSION, UPGRADE_READY_PERMISSION,
    },
    agents::agent::AgentId,
    agents::conversation::EntryKind,
};
use dovetail_api::{activity::inbox::InboxCommand, research::ProposalKind};

use super::super::{Effect, InputTarget};
use crate::fmt;
use crate::keymap::action::Action;
use crate::overlay::switcher::TANGENT_MARKER;

pub(crate) fn last_message(snap: &Snapshot, agent: &AgentId) -> Option<String> {
    snap.conversations
        .get(agent)?
        .entries
        .iter()
        .rev()
        .find(|e| e.kind == EntryKind::Assistant && !e.text.trim().is_empty())
        .map(|e| e.text.trim().to_string())
}

/// What a permission request is about, in full: a command, a path or the raw input.
pub(crate) fn input_summary(snap: &Snapshot, tool: &str, input: &serde_json::Value) -> String {
    let field = |name: &str| input.get(name).and_then(|v| v.as_str());
    match tool {
        "Bash" => field("command").map(str::to_string),
        "Edit" | "Write" | "Read" | "MultiEdit" => field("file_path").map(str::to_string),
        START_SLICE_PERMISSION => Some(start_summary("start slice", snap, input)),
        START_JOB_PERMISSION => Some(start_summary("job for", snap, input)),
        REMOVE_WORKTREE_PERMISSION => Some(remove_worktree_summary(input)),
        UPGRADE_READY_PERMISSION => Some(upgrade_summary(input)),
        // `demo-effort · All criteria met`
        CLOSE_EFFORT_PERMISSION | REOPEN_EFFORT_PERMISSION => field("name").map(|n| {
            [Some(n), field("why")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        }),
        PLAN_PERMISSION => {
            let line = field("plan").and_then(|p| p.lines().find(|l| !l.trim().is_empty()));
            field("name").map(|n| match line {
                Some(line) => format!("{n} · {line}"),
                None => n.to_owned(),
            })
        }
        // `#4 Fix the login · PR #12 merged`
        TASK_DONE_PERMISSION => input.get("task").and_then(|v| v.as_i64()).map(|id| {
            let mut text = format!("#{id}");
            for part in [field("title"), field("evidence")].into_iter().flatten() {
                text.push_str(" · ");
                text.push_str(part);
            }
            text
        }),
        // `memory.slice_gb, max_slices · More room for the refactor`
        CONFIG_CHANGE_PERMISSION => {
            let keys: Vec<&str> = input
                .get("changes")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|c| c.get("key").and_then(|k| k.as_str()))
                        .collect()
                })
                .unwrap_or_default();
            Some(
                [Some(keys.join(", ").as_str()), field("why")]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
            )
        }
        // `slice-4 · could not list processes: …`
        RELEASE_TAKEOVER_PERMISSION => field("session").map(|s| match field("reason") {
            Some(why) => format!("{s} · {why}"),
            None => s.to_string(),
        }),
        _ => None,
    }
    .unwrap_or_else(|| input.to_string())
}

/// `abc1234 · y: restart once every agent is idle · d: install at the next quit`, plus the
/// agents `y` waits for and the installed prompts, skills and recipe it does not overwrite
/// (ADR 0014).
fn upgrade_summary(input: &serde_json::Value) -> String {
    let names = |key: &str| -> Vec<&str> {
        input
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default()
    };
    let source = input.get("source").and_then(|v| v.as_str()).unwrap_or("?");
    let waiting = names("waiting");
    let mut text = if input.get("restarting").and_then(|v| v.as_bool()) == Some(true) {
        if waiting.is_empty() {
            format!("{source} · restarting")
        } else {
            format!(
                "{source} · restarts once these are idle: {} · d: stop waiting",
                waiting.join(", ")
            )
        }
    } else {
        format!("{source} · y: restart once every agent is idle · d: install at the next quit")
    };
    let differing = names("differing");
    if !differing.is_empty() {
        text.push_str(&format!(
            " · installed copies differ: {} (scripts/bootstrap.sh updates them and keeps the ones you edited)",
            differing.join(", ")
        ));
    }
    text
}

/// `start slice demo-1 on #1 demo`.
fn start_summary(what: &str, snap: &Snapshot, input: &serde_json::Value) -> String {
    let name = input.get("name").and_then(|v| v.as_str()).unwrap_or("?");
    let task = input.get("task").and_then(|v| v.as_i64());
    match task {
        Some(id) => {
            let title = snap
                .tasks
                .iter()
                .find(|t| t.id.0 == id)
                .map(|t| format!(" {}", t.title))
                .unwrap_or_default();
            format!("{what} {name} on #{id}{title}")
        }
        None => format!("{what} {name}"),
    }
}

/// `dovetail/demo-1 · 1 unpushed commit · no uncommitted changes`.
fn remove_worktree_summary(input: &serde_json::Value) -> String {
    let branch = input
        .get("branch")
        .and_then(|v| v.as_str())
        .unwrap_or("the worktree");
    let unpushed = input
        .get("unpushed_commits")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let uncommitted = input
        .get("uncommitted")
        .and_then(|v| v.as_array())
        .map_or(0, Vec::len);
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let unpushed = match unpushed {
        0 => "nothing unpushed".to_owned(),
        n => plural(n as usize, "unpushed commit", "unpushed commits"),
    };
    let uncommitted = match uncommitted {
        0 => "no uncommitted changes".to_owned(),
        n => plural(n, "uncommitted change", "uncommitted changes"),
    };
    // A folder that is not a git worktree: what `y` would delete is its files.
    if let Some(files) = input.get("files").and_then(|v| v.as_u64()) {
        let folder = input
            .get("worktree")
            .and_then(|v| v.as_str())
            .unwrap_or("the folder");
        let files = plural(files as usize, "file", "files");
        return format!("{folder} · not a git worktree · {files}");
    }
    format!("{branch} · {unpushed} · {uncommitted}")
}

/// The item's glyph and what kind of thing it is, as the detail heading says it.
pub(crate) fn item_label(item: &InboxItem) -> (&'static str, String) {
    match &item.kind {
        InboxKind::Permission { tool, .. } if tool == START_SLICE_PERMISSION => {
            ("⚠", "Start slice".into())
        }
        InboxKind::Permission { tool, .. } if tool == START_JOB_PERMISSION => {
            ("⚠", "Start job".into())
        }
        InboxKind::Permission { tool, .. } if tool == PLAN_PERMISSION => {
            ("⚑", "Plan, waits for your go".into())
        }
        InboxKind::Permission { tool, .. } => ("⚠", tool.clone()),
        InboxKind::Question { .. } => ("?", "Question".into()),
        InboxKind::Proposal { kind, .. } => ("⚑", format!("Proposed {}", kind.as_str())),
        InboxKind::UnfiledFinding { .. } => ("⚑", "Unfiled finding".into()),
        InboxKind::NewTangents { .. } => (TANGENT_MARKER, "New tangents".into()),
        InboxKind::FinishedTurn { .. } => ("✓", "Finished turn".into()),
        InboxKind::Error { .. } => ("✗", "Error".into()),
    }
}

/// The agent's display name.
pub(crate) fn source_name<'a>(snap: &'a Snapshot, item: &'a InboxItem) -> &'a str {
    snap.agents
        .iter()
        .find(|a| a.id == item.agent)
        .map_or(item.agent.0.as_str(), |a| a.name.as_str())
}

/// The colour of an item's glyph and source.
pub(crate) fn kind_color(item: &InboxItem, theme: &crate::theme::Theme) -> ratatui::style::Color {
    match &item.kind {
        InboxKind::Permission { .. }
        | InboxKind::Question { .. }
        | InboxKind::Proposal { .. }
        | InboxKind::UnfiledFinding { .. }
        | InboxKind::NewTangents { .. } => theme.needs_you,
        InboxKind::FinishedTurn { .. } => theme.ok,
        InboxKind::Error { .. } => theme.error,
    }
}

/// The short title of a row: what a permission request is for, or the first sentence of a
/// question, finished turn or error. The row cuts it to fit; the detail shows it all.
pub(crate) fn row_title(snap: &Snapshot, item: &InboxItem) -> String {
    match &item.kind {
        InboxKind::Permission { tool, input, .. } => {
            let summary = input_summary(snap, tool, input);
            let summary = fmt::first_line(summary.trim());
            if tool == START_SLICE_PERMISSION || tool == START_JOB_PERMISSION {
                summary.to_string()
            } else {
                format!("{tool} · {summary}")
            }
        }
        InboxKind::Question { text }
        | InboxKind::FinishedTurn { preview: text }
        | InboxKind::Proposal { text, .. }
        | InboxKind::Error { text } => first_sentence(text),
        InboxKind::UnfiledFinding { .. } => unfiled_title(&item.kind),
        InboxKind::NewTangents { count } => tangents_title(*count),
    }
}

/// `2 new tangents` (ADR 0017): the morning's item; opening it lists them for triage.
pub(crate) fn tangents_title(count: u32) -> String {
    format!(
        "{count} new tangent{} · ⏎ triage",
        if count == 1 { "" } else { "s" }
    )
}

/// `Unfiled finding: 'pricing pages' (3 sources)`.
pub(crate) fn unfiled_title(kind: &InboxKind) -> String {
    match kind {
        InboxKind::UnfiledFinding { label, sources, .. } => format!(
            "Unfiled finding: '{label}' ({sources} source{})",
            if *sources == 1 { "" } else { "s" }
        ),
        _ => String::new(),
    }
}

/// The first non-blank line of `text`, cut after its first sentence, without markdown heading
/// or list markers.
pub(crate) fn first_sentence(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line
        .trim_start_matches('#')
        .trim_start_matches(['-', '*', '>'])
        .trim();
    let end = line
        .char_indices()
        .find(|&(i, c)| {
            matches!(c, '.' | '?' | '!')
                && line[i + c.len_utf8()..].starts_with(char::is_whitespace)
        })
        .map_or(line.len(), |(i, c)| i + c.len_utf8());
    line[..end].to_string()
}

/// What `y`, `A`, `d`, `D`, `r` and `x` do to an item, from the inbox or its detail. Returns
/// whether the action was one of them.
pub(crate) fn answer_action(action: Action, item: &InboxItem, effects: &mut Vec<Effect>) -> bool {
    match (action, &item.kind) {
        (Action::InboxAllow, InboxKind::Permission { .. }) => {
            effects.push(answer(item.id, PermissionAnswer::Allow));
        }
        (Action::InboxAllowAlways, InboxKind::Permission { suggestions, .. }) => {
            if suggestions.is_empty() {
                // Plan B21.
                effects.push(Effect::Note("no rule was offered to always allow".into()));
            } else {
                effects.push(answer(item.id, PermissionAnswer::AllowAlways));
            }
        }
        (Action::InboxDeny, InboxKind::Permission { .. }) => {
            effects.push(answer(item.id, PermissionAnswer::Deny { message: None }));
        }
        (Action::InboxDenyWithReason, InboxKind::Permission { .. }) => {
            effects.push(Effect::StartInput {
                target: InputTarget::Reason(item.id),
                initial: String::new(),
            });
        }
        // A research proposal (ADR 0015): `y` accepts, `d` drops; for an idea `A` accepts it as
        // a new round instead of a follow-up task.
        (Action::InboxAllow, InboxKind::Proposal { .. }) => {
            effects.push(answer(item.id, PermissionAnswer::Allow));
        }
        (Action::InboxDeny, InboxKind::Proposal { .. }) => {
            effects.push(answer(item.id, PermissionAnswer::Deny { message: None }));
        }
        (Action::InboxAllowAlways, InboxKind::Proposal { kind, .. }) => {
            if *kind == ProposalKind::Idea {
                effects.push(answer(item.id, PermissionAnswer::AllowAlways));
            } else {
                effects.push(Effect::Note(
                    "A opens a new round; it applies to ideas".into(),
                ));
            }
        }
        // An unfiled finding: `y` (or Enter) picks the task to file it under, `d` deletes it.
        (Action::InboxAllow | Action::InboxOpen, InboxKind::UnfiledFinding { .. }) => {
            effects.push(Effect::PickFileTarget(item.id));
        }
        (Action::InboxDeny, InboxKind::UnfiledFinding { .. }) => {
            effects.push(Effect::Command(Command::Inbox(InboxCommand::Dismiss {
                item: item.id,
            })));
        }
        // New tangents (ADR 0017): `y` (or Enter) lists them for triage, `d` or `x` puts the
        // item away; they stay in Tangents and `:tangents` lists them any time.
        (Action::InboxAllow | Action::InboxOpen, InboxKind::NewTangents { .. }) => {
            effects.push(Effect::OpenTangents);
        }
        (Action::InboxDeny | Action::InboxDismiss, InboxKind::NewTangents { .. }) => {
            effects.push(Effect::Command(Command::Inbox(InboxCommand::Dismiss {
                item: item.id,
            })));
        }
        (Action::InboxAllow | Action::InboxAllowAlways | Action::InboxDeny, _)
        | (Action::InboxDenyWithReason, _) => {
            effects.push(Effect::Note("that item is not a permission request".into()))
        }
        (Action::InboxReply, InboxKind::Question { .. }) => effects.push(Effect::StartInput {
            target: InputTarget::Reply(item.id),
            initial: String::new(),
        }),
        // Plan B22: replying to a finished turn sends the agent a normal prompt.
        (Action::InboxReply, InboxKind::FinishedTurn { .. }) => {
            effects.push(Effect::StartInput {
                target: InputTarget::Prompt(item.agent.clone()),
                initial: String::new(),
            });
        }
        (Action::InboxReply, _) => effects.push(Effect::Note(
            "only questions and finished turns take a reply".into(),
        )),
        (Action::InboxDismiss, InboxKind::FinishedTurn { .. } | InboxKind::Error { .. }) => {
            effects.push(Effect::Command(Command::Inbox(InboxCommand::Dismiss {
                item: item.id,
            })));
        }
        (Action::InboxDismiss, _) => {
            effects.push(Effect::Note(
                "answer permission requests and questions; x dismisses finished turns and errors"
                    .into(),
            ));
        }
        _ => return false,
    }
    true
}

/// What `Enter` on an item does: a finished turn opens its conversation (which clears it,
/// ADR 0001), an unfiled finding asks where to file it, new tangents list them, anything else
/// shows the item in full.
pub(crate) fn open_effect(item: &InboxItem) -> Effect {
    match &item.kind {
        InboxKind::FinishedTurn { .. } => Effect::OpenAgent(item.agent.clone()),
        InboxKind::UnfiledFinding { .. } => Effect::PickFileTarget(item.id),
        InboxKind::NewTangents { .. } => Effect::OpenTangents,
        _ => Effect::OpenInboxItem(item.id),
    }
}

fn answer(item: InboxId, answer: PermissionAnswer) -> Effect {
    Effect::Command(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer,
    }))
}
