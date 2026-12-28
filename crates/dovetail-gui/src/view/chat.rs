//! The open chat. The page holds only the messages near the screen: [`Chat`] says whose chat it
//! is and when it changed, and [`slice`] hands out the rows around one of them.
//!
//! Rows are named by their entry's id, never by a number counted from the top: older messages
//! load above, and the oldest are dropped, while the user reads.

use dovetail_api::agent::{AgentId, AgentKind, AgentStatus, HOME_AGENT};
use dovetail_api::conversation::{ConversationEntry, ConversationTail, EntryKind};
use serde::Serialize;

use super::{Shown, Tone, doing, tone};
use crate::format;
use crate::state::State;

/// The most rows the page may hold.
const MOST: usize = 48;

/// The open chat, without its messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Chat {
    /// The open project's id; empty on Home. With `agent` it names the chat: every project has
    /// a coordinator.
    pub project: String,
    /// Whose chat it is.
    pub agent: String,
    /// Their name.
    pub name: String,
    /// The colour of a worker; `None` for the coordinator and on Home.
    pub tone: Option<Tone>,
    /// Changes whenever a message does: ask for the rows on screen again.
    pub revision: u32,
    /// What the agent does while it writes nothing, such as "Thinking".
    pub wait: Option<String>,
    /// The user's last message: a new one means that what they sent has arrived.
    pub last_mine: Option<String>,
    /// There are older messages that are not loaded yet.
    pub older: bool,
}

/// Some rows of a chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Slice {
    /// Oldest first.
    pub rows: Vec<Row>,
    /// There are rows before these.
    pub above: bool,
    /// There are rows after these.
    pub below: bool,
}

/// One message, or a line between messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Row {
    /// Stays the same while the message grows or older ones load above it. Unique in its chat.
    pub id: u32,
    /// Who it is from.
    pub from: Who,
    /// The row before it is from somebody else, so this one shows the name.
    pub starts: bool,
    /// The row after it is from the same, so the two sit close together.
    pub goes_on: bool,
    /// What it says while folded; the message shows when the user opens it.
    pub fold: Option<String>,
    /// The message, ready to insert.
    pub html: String,
}

/// Who a [`Row`] is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// The user.
    Me,
    /// The agent whose chat it is.
    Them,
    /// Nobody in the chat: something that happened, or a message from another agent.
    Note,
}

/// The open chat in `state`.
pub fn chat(state: &State, shown: &Shown) -> Chat {
    let snap = state.snap();
    // A worker that was closed takes its chat along.
    let there = |id: &AgentId| snap.agents.iter().any(|a| a.id == *id);
    let home = AgentId(HOME_AGENT.into());
    let id = shown.chat.clone().filter(there).unwrap_or_else(|| {
        // Home's core has a coordinator too, but nobody to talk to in it.
        if snap.started_at_home {
            return home;
        }
        let coordinator = snap
            .agents
            .iter()
            .find(|a| a.kind == AgentKind::Coordinator);
        coordinator.map_or(home, |a| a.id.clone())
    });
    let agent = snap.agents.iter().find(|a| a.id == id);
    let tail = snap.conversations.get(&id);
    let last = tail.and_then(|t| t.entries.last());
    let mine = tail.and_then(|t| t.entries.iter().rfind(|e| from(e) == Who::Me));
    // While words arrive they say enough by themselves.
    let writing =
        |e: &ConversationEntry| e.kind == EntryKind::Assistant && !e.text.trim().is_empty();
    let wait = agent
        .filter(|a| a.status == AgentStatus::Working)
        .filter(|a| a.tool.is_some() || !last.is_some_and(writing))
        .map(doing);
    let name = match agent.map(|a| a.kind) {
        Some(AgentKind::Coordinator) => "Coordinator".into(),
        None | Some(AgentKind::Home) => "Dovetail".into(),
        Some(_) => agent.map_or_else(String::new, |a| a.name.clone()),
    };
    Chat {
        project: snap
            .project
            .as_ref()
            .map_or_else(String::new, |p| p.id.0.clone()),
        name,
        tone: tone(snap, &id),
        revision: state.chat_revision(&id),
        wait,
        last_mine: mine.map(|e| e.id.0.to_string()),
        older: tail.is_some_and(|t| t.has_more),
        agent: id.0,
    }
}

/// Up to `count` rows of `agent`'s chat, with the row `around` in the middle; the newest ones
/// when `around` is past the end.
pub fn slice(state: &State, agent: &AgentId, around: u32, count: u32) -> Slice {
    match state.snap().conversations.get(agent) {
        Some(tail) => rows(tail, around, count),
        None => Slice::default(),
    }
}

fn rows(tail: &ConversationTail, around: u32, count: u32) -> Slice {
    let shown: Vec<_> = tail.entries.iter().filter(|e| shows(e)).collect();
    let count = (count as usize).min(MOST).min(shown.len());
    // A message that is gone again leaves the place where it was.
    let middle = shown
        .iter()
        .position(|e| row_id(e) == around)
        .unwrap_or_else(|| shown.partition_point(|e| row_id(e) < around));
    let first = middle
        .saturating_sub(count / 2)
        .min(shown.len().saturating_sub(count));
    let is_from =
        |i: Option<usize>, who| i.and_then(|i| shown.get(i)).is_some_and(|e| from(e) == who);
    let row = |(i, entry): (usize, &&ConversationEntry)| {
        let from = from(entry);
        let (fold, html) = words(entry);
        Row {
            id: row_id(entry),
            from,
            starts: !is_from(i.checked_sub(1), from),
            goes_on: is_from(Some(i + 1), from),
            fold,
            html,
        }
    };
    Slice {
        above: first > 0,
        below: first + count < shown.len(),
        rows: shown
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(row)
            .collect(),
    }
}

/// A chat would need four billion entries to run out of these.
fn row_id(entry: &ConversationEntry) -> u32 {
    entry.id.0.try_into().unwrap_or(u32::MAX)
}

/// Whether an entry gets a row. What Dovetail tells an agent is not for the user. An answer starts
/// empty, and stays so if it is stopped before its first word.
fn shows(entry: &ConversationEntry) -> bool {
    let has_words = !entry.text.trim().is_empty() || !entry.attachments.is_empty();
    has_words && entry.kind != EntryKind::ToAgent
}

fn from(entry: &ConversationEntry) -> Who {
    match entry.kind {
        EntryKind::User => Who::Me,
        EntryKind::Assistant | EntryKind::ToolSummary => Who::Them,
        EntryKind::Notice | EntryKind::ToAgent | EntryKind::AgentMessage | EntryKind::Shell => {
            Who::Note
        }
    }
}

/// What a row says while folded, if it folds, and its message.
fn words(entry: &ConversationEntry) -> (Option<String>, String) {
    match entry.kind {
        EntryKind::User => {
            let pictures = match entry.attachments.len() {
                0 => String::new(),
                1 => "<p>1 picture</p>".into(),
                n => format!("<p>{n} pictures</p>"),
            };
            (None, pictures + &format::typed(&entry.text))
        }
        EntryKind::Assistant => (None, format::markdown(&entry.text)),
        EntryKind::ToolSummary => {
            let tools: Vec<_> = entry.text.split(" · ").collect();
            let items = tools
                .iter()
                .map(|t| format!("<li>{}</li>", format::plain(t)));
            let list = format!("<ul>{}</ul>", items.collect::<String>());
            (Some(looked_at(&tools)), list)
        }
        EntryKind::Notice | EntryKind::ToAgent => (None, format::typed(&entry.text)),
        EntryKind::AgentMessage => match entry.agent_message() {
            Some(message) => {
                let title = if message.subagent {
                    format!("{} is done", message.from)
                } else {
                    format!("Message from {}", message.from)
                };
                (Some(title), format::markdown(message.body))
            }
            None => (None, format::markdown(&entry.text)),
        },
        EntryKind::Shell => {
            let (command, output) = entry.text.split_once('\n').unwrap_or((&entry.text, ""));
            (None, format::code(command, output))
        }
    }
}

/// "Looked at 3 things" for `tools`, each a name with "×2" behind it when used twice.
fn looked_at(tools: &[&str]) -> String {
    const LOOKS: [&str; 6] = ["Read", "Grep", "Glob", "LS", "WebFetch", "WebSearch"];
    let times = |tool: &&str| -> u32 {
        let times = tool.rsplit_once(" ×").and_then(|(_, n)| n.parse().ok());
        times.unwrap_or(1)
    };
    let only_looked = tools
        .iter()
        .all(|tool| LOOKS.contains(&tool.split(' ').next().unwrap_or_default()));
    match (only_looked, tools.iter().map(times).sum::<u32>()) {
        (true, 1) => "Looked at 1 thing".into(),
        (true, n) => format!("Looked at {n} things"),
        (false, 1) => "Took 1 step".into(),
        (false, n) => format!("Took {n} steps"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::conversation::EntryId;

    fn chat_of(entries: u64) -> ConversationTail {
        let entry = |id| ConversationEntry {
            id: EntryId(id),
            at_ms: 0,
            kind: match id % 3 {
                0 => EntryKind::User,
                1 => EntryKind::ToolSummary,
                _ => EntryKind::Assistant,
            },
            text: format!("message {id}"),
            attachments: Vec::new(),
            effort: None,
        };
        ConversationTail {
            // Ids have gaps: every agent's entries share one counter.
            entries: (1..=entries).map(|n| entry(n * 7)).collect(),
            has_more: false,
        }
    }

    /// The page shows exactly the rows it was last given, so this is all it ever holds. Reading
    /// up through the chat, from the top row each time, must reach the start without a gap.
    #[test]
    fn the_page_holds_a_few_rows_of_a_long_chat() {
        let tail = chat_of(2_000);
        assert_eq!(rows(&tail, u32::MAX, 2_000).rows.len(), MOST);

        let mut now = rows(&tail, u32::MAX, 16);
        assert_eq!(now.rows.last().map(|r| r.id), Some(14_000));
        assert!(!now.below);
        let mut seen = 16;
        while now.above {
            let top = now.rows[0].id;
            now = rows(&tail, top, 16);
            assert_eq!(now.rows.len(), 16);
            let again = now.rows.iter().position(|r| r.id == top);
            seen += again.expect("the row being read stays in the page");
        }
        assert_eq!(seen, 2_000);
    }
}
