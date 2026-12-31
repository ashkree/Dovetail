//! The open chat. The page holds only the messages near the screen: [`Chat`] says whose chat it
//! is and when it changed, and [`slice`] hands out the rows around one of them.
//!
//! Rows are named by their entry's id, never by a number counted from the top: older messages
//! load above, and the oldest are dropped, while the user reads.

use std::time::Instant;

use dovetail_api::Snapshot;
use dovetail_api::agent::{Agent, AgentId, AgentKind, AgentStatus, HOME_AGENT};
use dovetail_api::conversation::{
    Attachment, ConversationEntry, ConversationTail, EntryKind, ImageType, size_text,
};
use dovetail_api::inbox::{InboxItem, InboxKind};
use dovetail_api::status::Warning;
use serde::Serialize;

use super::{Shown, Tone, board, doing, idea, page, report, round, tone};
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
    /// What the line above the message box says; `None` while the agent is idle.
    pub now: Option<Now>,
    /// The user's last message: a new one means that what they sent has arrived.
    pub last_mine: Option<String>,
    /// There are older messages that are not loaded yet.
    pub older: bool,
    /// The request this agent cannot go on without, for `Act`.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub asks: Option<u64>,
    /// Questions of this agent that wait and are not on the page.
    pub questions: Option<Unseen>,
    /// The question that what is written here is about.
    pub about: Option<About>,
    /// The report that what is written here is about.
    pub report: Option<AboutReport>,
    /// Claude Code is not logged in, so no agent here can answer; or else a mistake in the
    /// pipeline file.
    pub trouble: Option<Trouble>,
    /// Something, here or elsewhere in the project, waits for an answer.
    pub waiting: bool,
    /// The idea it is the chat of.
    pub idea: Option<idea::AboutIdea>,
    /// Its model, effort and permission mode, and what they can be.
    pub runs: Option<board::Runs>,
    /// The pictures that go with the next message.
    pub pictures: Vec<Picture>,
}

/// A picture beside a message box or in a message. Only what it is called: the page asks for the
/// picture itself (`picture.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Picture {
    /// Its file in Dovetail's `attachments/`, without the folder.
    pub name: String,
    /// "PNG, 240 KB".
    pub what: String,
}

/// Questions that wait, to open them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Unseen {
    /// The first of them, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub item: u64,
    /// How many there are.
    pub count: u32,
}

/// The question the message box is about: what is sent from it reaches the agent as words on
/// that question, which stays open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct About {
    /// The question, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub item: u64,
    /// The question in a few words.
    pub what: String,
    /// It is not on the page: the page made way for the chat.
    pub away: bool,
}

/// The report the message box is about. The words go to the coordinator as any others do,
/// with [`AboutReport::lead`] before them, where the user reads it in the chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AboutReport {
    /// The research task, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub task: i64,
    /// The line that names it, to send with the words.
    pub lead: String,
    /// It is not on the page: the page made way for the chat.
    pub away: bool,
}

/// Something the user has to put right: a missing login, or a mistake in the pipeline file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Trouble {
    /// What is wrong.
    pub title: String,
    /// What to do.
    pub text: String,
}

/// Whether the agent is at work, or waits for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Now {
    /// What it does, such as "Reading plan.md", or that it waits for you.
    pub what: String,
    /// Since when it has been working, in Unix milliseconds; `None` while it waits for you.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub since_ms: Option<i64>,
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
    /// The pictures sent with it.
    pub pictures: Vec<Picture>,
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

/// The chat on the page of the worker that is open there, at `now`; `None` once it is closed.
pub fn beside(state: &State, shown: &Shown, now: Instant) -> Option<Chat> {
    let id = &shown.worker.as_ref()?.agent;
    let there = state.snap().agents.iter().any(|a| a.id == *id);
    there.then(|| chat_of(id.clone(), state, shown, now))
}

/// The open chat in `state`, at `now`.
pub fn chat(state: &State, shown: &Shown, now: Instant) -> Chat {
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
    chat_of(id, state, shown, now)
}

fn chat_of(id: AgentId, state: &State, shown: &Shown, now: Instant) -> Chat {
    let snap = state.snap();
    let agent = snap.agents.iter().find(|a| a.id == id);
    let tail = snap.conversations.get(&id);
    let mine = tail.and_then(|t| t.entries.iter().rfind(|e| from(e) == Who::Me));
    let name = match agent.map(|a| a.kind) {
        Some(AgentKind::Coordinator) => "Coordinator".into(),
        None | Some(AgentKind::Home) => "Dovetail".into(),
        Some(AgentKind::Ideate) => "Idea".into(),
        Some(_) => agent.map_or_else(String::new, |a| a.name.clone()),
    };
    let asked = |item: &&InboxItem| item.agent == id;
    let on_page = round::current(snap, shown);
    let about = on_page
        .or_else(|| shown.aside.and_then(|item| round::question(snap, item)))
        .filter(asked)
        .filter(|q| !shown.dropped.contains(&q.id))
        .map(|q| About {
            item: q.id.0,
            what: format::visible(q.gist()),
            away: on_page.is_none(),
        });
    let unseen: Vec<_> = page::waiting(snap)
        .into_iter()
        .filter(asked)
        .filter(|i| matches!(i.kind, InboxKind::Question { .. }))
        .flat_map(|i| round::together(snap, i))
        .collect();
    let shows_them = on_page.filter(asked).is_some() || about.as_ref().is_some_and(|a| a.away);
    let questions = unseen.first().filter(|_| !shows_them).map(|first| Unseen {
        item: round::unanswered(snap, &shown.picks, first).id.0,
        count: unseen.len().try_into().unwrap_or(u32::MAX),
    });
    // The words go to whoever's chat is open, so only the coordinator's is about a report.
    let talks = agent.is_some_and(|a| a.kind == AgentKind::Coordinator);
    let report = shown
        .report
        .as_ref()
        .filter(|r| talks && r.about && shown.file.is_none())
        .filter(|r| report::summary(snap, r.task).is_some_and(|s| s.report_ms.is_some()))
        .map(|r| {
            let title = report::title(snap, r.task);
            let short: String = title.chars().take(80).collect();
            AboutReport {
                task: r.task.0,
                lead: format!("About the report “{short}” (task #{}):\n", r.task.0),
                away: r.away,
            }
        });
    let pictures = shown.pictures.get(&id).into_iter().flat_map(|p| &p.there);
    Chat {
        questions,
        about,
        report,
        trouble: trouble(snap),
        project: snap
            .project
            .as_ref()
            .map_or_else(String::new, |p| p.id.0.clone()),
        name,
        tone: tone(snap, &id),
        revision: state.chat_revision(&id),
        now: agent.and_then(|a| at_work(state, a, now)),
        last_mine: mine.map(|e| e.id.0.to_string()),
        idea: idea::about(snap, shown, &id),
        older: tail.is_some_and(|t| t.has_more),
        asks: page::asks(snap, &id),
        waiting: !page::waiting(snap).is_empty() || board::claims(snap) > 0,
        runs: agent.and_then(|a| board::runs(snap, a)),
        pictures: pictures.map(picture).collect(),
        agent: id.0,
    }
}

fn picture(picture: &Attachment) -> Picture {
    let kind = match picture.media_type {
        ImageType::Png => "PNG",
        ImageType::Jpeg => "JPEG",
        ImageType::Gif => "GIF",
        ImageType::Webp => "WebP",
    };
    let name = picture.path.file_name().unwrap_or_default();
    Picture {
        name: name.to_string_lossy().into_owned(),
        what: format!("{kind}, {}", size_text(picture.size)),
    }
}

/// The core's warning, its first sentence as the heading and the rest as what to do. It is
/// written with Markdown's backticks, which mean nothing here.
fn trouble(snap: &Snapshot) -> Option<Trouble> {
    let first = |is: fn(&Warning) -> bool| snap.warnings.iter().find(|w| is(w));
    let warning = first(Warning::is_login).or_else(|| first(Warning::is_pipeline))?;
    let words = warning.text.replace('`', "");
    let (title, text) = words.split_once(". ").unwrap_or((&words, ""));
    Some(Trouble {
        title: title.into(),
        text: text.into(),
    })
}

fn at_work(state: &State, agent: &Agent, now: Instant) -> Option<Now> {
    let what = match agent.status {
        AgentStatus::Working if agent.tool.is_none() && state.writing(&agent.id, now) => {
            "Writing".into()
        }
        AgentStatus::Working => doing(agent),
        AgentStatus::NeedsYou => "Waiting for you".into(),
        _ => return None,
    };
    Some(Now {
        what,
        since_ms: state.working_since(&agent.id),
    })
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
            pictures: entry.attachments.iter().map(picture).collect(),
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
        EntryKind::User | EntryKind::Notice | EntryKind::ToAgent => {
            (None, format::typed(&entry.text))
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
    use std::time::Duration;

    use dovetail_api::agent::RunningTool;
    use dovetail_api::conversation::{ConversationEvent, EntryId};
    use dovetail_api::{Event, ServerMsg};

    #[test]
    fn a_missing_login_goes_before_a_mistake_in_the_pipeline() {
        let warning = |id: &str, text: &str| Warning {
            id: dovetail_api::status::WarningId(id.into()),
            text: text.into(),
        };
        let mut snap = Snapshot::default();
        snap.warnings.push(warning("other", "Not for here."));
        assert!(trouble(&snap).is_none());
        let mistake = "The last good ones stay. pipeline.toml, line 3: no `build`";
        snap.warnings.push(warning("pipeline-mistake", mistake));
        let shown = trouble(&snap).unwrap();
        assert_eq!(shown.title, "The last good ones stay");
        assert_eq!(shown.text, "pipeline.toml, line 3: no build");
        snap.warnings.push(warning("login", "Log in. Now"));
        assert_eq!(trouble(&snap).unwrap().title, "Log in");
    }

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

    /// The one line that says whether anybody is at work. The user goes by it alone.
    #[test]
    fn the_line_says_what_the_agent_does_for_the_whole_turn() {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let agent = &mut snap.agents[0];
        assert_eq!(agent.kind, AgentKind::Coordinator);
        let id = agent.id.clone();
        agent.status = AgentStatus::Working;
        agent.tool = None;
        let mut state = State::default();
        let shown = Shown::default();
        let mut seq = snap.seq;
        state.receive(ServerMsg::Snapshot(snap.clone()));
        let line = |state: &State, later: u64| {
            let at = Instant::now() + Duration::from_secs(later);
            chat(state, &shown, at).now
        };
        let what = |state: &State, later| line(state, later).map(|now| now.what);
        let mut send = |state: &mut State, event| {
            seq += 1;
            state.receive(ServerMsg::Event {
                seq,
                event: Event::Conversation(event),
            });
        };
        assert_eq!(what(&state, 0).as_deref(), Some("Thinking"));
        let since = line(&state, 0).and_then(|now| now.since_ms);
        assert!(since.is_some());

        let entry = ConversationEntry {
            id: EntryId(u64::from(u32::MAX)),
            at_ms: 0,
            kind: EntryKind::Assistant,
            text: String::new(),
            attachments: Vec::new(),
            effort: None,
        };
        let appended = ConversationEvent::Appended {
            agent: id.clone(),
            entry: entry.clone(),
        };
        send(&mut state, appended);
        let words = ConversationEvent::AssistantDelta {
            agent: id.clone(),
            entry: entry.id,
            text: "Let me look.".into(),
        };
        send(&mut state, words);
        assert_eq!(what(&state, 0).as_deref(), Some("Writing"));
        assert!(state.quiet_at(Instant::now()).is_some());
        // The words stop and the turn goes on, on the same clock.
        assert_eq!(what(&state, 5).as_deref(), Some("Thinking"));
        assert_eq!(line(&state, 5).and_then(|now| now.since_ms), since);

        let mut again = |status, tool| {
            let agent = &mut snap.agents[0];
            (agent.status, agent.tool) = (status, tool);
            state.receive(ServerMsg::Snapshot(snap.clone()));
            line(&state, 0)
        };
        let read = RunningTool {
            name: "Read".into(),
            arg: "/repo/plan.md".into(),
        };
        let now = again(AgentStatus::Working, Some(read)).expect("working");
        assert_eq!(now.what, "Reading plan.md");
        let waits = again(AgentStatus::NeedsYou, None).expect("waits");
        assert_eq!(
            (waits.what.as_str(), waits.since_ms),
            ("Waiting for you", None)
        );
        assert_eq!(again(AgentStatus::Idle, None), None);
    }
}
