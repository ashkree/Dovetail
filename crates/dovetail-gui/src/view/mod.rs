//! What each part of the screen needs, made from the [`State`](crate::state::State). Each view is
//! made again after every change and sent when it differs, so keep them small and quick to make.

use std::collections::{BTreeMap, BTreeSet};

use dovetail_api::agent::{Agent, AgentId, AgentKind};
use dovetail_api::app::AppEvent;
use dovetail_api::app::Paste;
use dovetail_api::conversation::{Attachment, ConversationEvent, EntryKind};
use dovetail_api::idea::IdeaEvent;
use dovetail_api::inbox::InboxId;
use dovetail_api::project::{ProjectEvent, ProjectKind};
use dovetail_api::{Command, Event, Snapshot};
use serde::Serialize;

use crate::act::{Act, Way};
use crate::format;

pub mod area;
pub mod board;
pub mod build;
pub mod chat;
pub mod file;
pub mod home;
pub mod idea;
pub mod page;
pub mod report;
pub mod round;
pub mod side;
pub mod worker;

/// What the user has open. Only this window knows it, and [`crate::act::perform`] changes it.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The open chat; `None` for the coordinator's.
    pub chat: Option<AgentId>,
    /// The request or question on the page.
    pub page: Option<InboxId>,
    /// The questions that came to the page with the one on it; `None` for a request.
    pub round: Option<Opened>,
    /// The requests and questions that have been on the page: none of them opens by itself again.
    pub seen: BTreeSet<InboxId>,
    /// What `n` went to last.
    pub at: Option<InboxId>,
    /// The answers picked for questions that still wait. They stay when the page closes.
    pub picks: BTreeMap<InboxId, String>,
    /// The question the message box stays about while the page has made way for the chat.
    pub aside: Option<InboxId>,
    /// The questions the user took off the message box.
    pub dropped: BTreeSet<InboxId>,
    /// The research task on the page, or what the message box is about while it made way.
    pub report: Option<report::Reading>,
    /// The worker on the page.
    pub worker: Option<worker::Looking>,
    /// The task, the build, the goals, the usage limits or the settings on the page.
    pub board: Option<board::Looking>,
    /// The pictures beside each message box.
    pub pictures: BTreeMap<AgentId, Pictures>,
    /// The file on the page, over whatever else is on it.
    pub file: Option<file::Looking>,
    /// The page of the idea whose chat is open is closed.
    pub idea_away: bool,
    /// An idea the user started, until it is there.
    pub starting: Option<idea::Starting>,
}

impl Shown {
    /// What the page has to ask the core for now that the snapshot says this.
    pub fn wanted(&mut self, snap: &Snapshot) -> Vec<Command> {
        let report = self.report.as_mut();
        let mut wanted = report.map(|r| r.wanted(snap)).unwrap_or_default();
        wanted.extend(self.worker.as_mut().and_then(|w| w.wanted(snap)));
        wanted.extend(self.board.as_mut().and_then(board::Looking::wanted));
        wanted
    }

    /// Takes what `event` answers, for what is on the page.
    pub fn take_in(&mut self, event: &Event) {
        if let Some(report) = &mut self.report {
            report.take_in(event);
        }
        if let Some(worker) = &mut self.worker {
            worker.take_in(event);
        }
        if let Some(board) = &mut self.board {
            board.take_in(event);
        }
        if let Some(file) = &mut self.file {
            file.take_in(event);
        }
        match event {
            Event::Idea(IdeaEvent::Upserted(idea)) => self.idea_came(Some(idea.id)),
            Event::App(AppEvent::CommandFailed { .. }) => self.idea_came(None),
            Event::App(AppEvent::Pasted {
                agent,
                paste: Paste::Image(picture),
            }) => {
                let pictures = self.pictures.entry(agent.clone()).or_default();
                pictures.there.push(picture.clone());
            }
            // The message has arrived, so its pictures leave the box with its words.
            Event::Conversation(ConversationEvent::Appended { agent, entry })
                if entry.kind == EntryKind::User =>
            {
                if let Some(pictures) = self.pictures.get_mut(agent) {
                    let sent = std::mem::take(&mut pictures.sent);
                    pictures.there.retain(|p| !sent.contains(p));
                }
            }
            _ => {}
        }
    }

    /// The pictures beside `agent`'s message box, for the message that is being sent.
    pub fn send_pictures(&mut self, agent: &AgentId) -> Vec<Attachment> {
        let Some(pictures) = self.pictures.get_mut(agent) else {
            return Vec::new();
        };
        pictures.sent = pictures.there.clone();
        pictures.sent.clone()
    }

    /// Takes away the picture in place `at` beside `agent`'s message box.
    pub fn drop_picture(&mut self, agent: &AgentId, at: u32) {
        let pictures = self.pictures.get_mut(agent);
        if let (Some(pictures), Ok(at)) = (pictures, usize::try_from(at))
            && at < pictures.there.len()
        {
            pictures.there.remove(at);
        }
    }

    /// The core is another one, or lost track: what was asked for may never come. Returns
    /// what to ask at once; the rest follows from [`Shown::wanted`].
    pub fn ask_again(&mut self) -> Option<Command> {
        if let Some(report) = &mut self.report {
            report.ask_again();
        }
        if let Some(worker) = &mut self.worker {
            worker.ask_again();
        }
        if let Some(board) = &mut self.board {
            board.ask_again();
        }
        self.file.as_ref().and_then(file::Looking::ask_again)
    }
}

/// Pictures that go with the next message.
#[derive(Debug, Clone, Default)]
pub struct Pictures {
    /// The ones beside the box.
    pub there: Vec<Attachment>,
    /// The ones of a message that is on its way: they stay until it has arrived.
    sent: Vec<Attachment>,
}

/// Questions as they came to the page, so that one that goes away is said to be gone.
#[derive(Debug, Clone)]
pub struct Opened {
    /// Who asked them.
    pub agent: AgentId,
    /// The questions, in the order they were asked.
    pub items: Vec<InboxId>,
}

/// What came of something the user just did, for events the snapshot does not keep.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    /// It could not be done.
    Failed {
        /// Why, for the user.
        message: String,
    },
    /// The window goes to another place. What it showed is over, whatever comes of it.
    Leaving {
        /// Where to.
        to: Way,
        /// What the user calls it.
        name: String,
    },
    /// A message was not sent and is a draft now: it belongs in the message box of that chat.
    Draft {
        /// The project's id.
        project: String,
        /// Whose chat it is.
        agent: String,
        /// The message.
        text: String,
    },
    /// Text for a message box, at the cursor: what was pasted or dropped is no picture.
    Text {
        /// Whose message box.
        agent: String,
        /// The text.
        text: String,
    },
    /// Files were dropped on the window. The page knows on which message box.
    Dropped {
        /// How far from the left, in the page's pixels.
        x: f64,
        /// How far from the top.
        y: f64,
        /// Where they are.
        paths: Vec<String>,
    },
    /// Something to know that is no failure.
    Note {
        /// What, in a few words.
        title: String,
        /// And what it means.
        text: String,
        /// It waits for the user.
        waits: bool,
    },
    /// It needs the user's yes first.
    Ask {
        /// What to ask.
        question: Question,
    },
}

/// A question with two answers. Yes does [`Question::act`]; no changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Question {
    /// The question itself.
    pub title: String,
    /// What a yes means.
    pub text: String,
    /// The message that a yes sends, whole and ready to insert.
    pub message: Option<String>,
    /// The word on the button for yes.
    pub yes: String,
    /// The word on the button for no.
    pub no: String,
    /// What the page sends for yes.
    pub act: Act,
}

/// The answer in `event`, if it is one.
pub fn answer(event: &Event) -> Option<Answer> {
    match event {
        Event::App(AppEvent::CommandFailed { message }) => Some(Answer::Failed {
            message: in_plain_words(message),
        }),
        Event::App(AppEvent::Pasted { agent, paste }) => match paste {
            Paste::Image(_) => None,
            Paste::Text(text) if !text.trim().is_empty() => Some(Answer::Text {
                agent: agent.0.clone(),
                text: text.clone(),
            }),
            Paste::Text(_) => Some(Answer::Failed {
                message: "There is no picture to paste.".into(),
            }),
            Paste::Refused(why) => Some(Answer::Failed {
                message: in_plain_words(why),
            }),
        },
        Event::Project(ProjectEvent::ConfirmOpen { id, name, prompt }) => Some(Answer::Ask {
            question: Question {
                title: format!("Open {name} and send this?"),
                text: "Your coordinator there gets it as your message and starts on it.".into(),
                message: Some(format::typed(prompt)),
                yes: "Open and send".into(),
                no: "Not now".into(),
                act: Act::OpenWithMessage {
                    id: id.0.clone(),
                    text: prompt.clone(),
                },
            },
        }),
        Event::Project(ProjectEvent::ConfirmCreate { name, kind, path }) => {
            let research = *kind == ProjectKind::Research;
            let path = path.as_ref().map(|p| p.display().to_string());
            let folder = path.as_deref().map(home::short);
            Some(Answer::Ask {
                question: Question {
                    title: format!("Add the project {name}?"),
                    text: match (folder, research) {
                        (Some(folder), false) => format!("It works on the code in {folder}."),
                        (Some(folder), true) => format!("For research only, in {folder}."),
                        (None, false) => "It has no code yet.".into(),
                        (None, true) => "For research only, so it has no code.".into(),
                    },
                    message: None,
                    yes: "Add it".into(),
                    no: "Not now".into(),
                    act: Act::CreateProject {
                        name: name.clone(),
                        research,
                        path,
                    },
                },
            })
        }
        _ => None,
    }
}

/// The core's `message` without the terminal app's keys and the system's numbers.
fn in_plain_words(message: &str) -> String {
    let message = match message.strip_suffix(": <leader>pp opens it") {
        Some(what) => format!("{what}."),
        None => message.to_owned(),
    };
    let message = message.split(" (os error ").next().unwrap_or_default();
    match std::env::var("HOME") {
        Ok(home) if home.len() > 1 => message.replace(&format!("{home}/"), "~/"),
        _ => message.to_owned(),
    }
}

/// The colours of running workers, as `parts/area.ts` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Teal,
    Rose,
    Lime,
    Sand,
    Sky,
    Clay,
}

/// The colour of worker or area `id`; `None` for everybody else. An area keeps its own. Workers take turns in the order they
/// started, counting finished ones, so a colour never changes while its worker runs.
pub fn tone(snap: &Snapshot, id: &AgentId) -> Option<Tone> {
    use Tone::{Clay, Lime, Rose, Sand, Sky, Teal};
    if let Some(tone) = area::tone(snap, id) {
        return Some(tone);
    }
    let mut workers = snap.agents.iter().filter(|a| a.kind == AgentKind::Slice);
    let turn = workers.position(|a| a.id == *id)?;
    [Teal, Rose, Lime, Sand, Sky, Clay].get(turn % 6).copied()
}

/// What a working agent does right now, in a few words: "Reading plan.md", or "Thinking" between
/// tools.
pub fn doing(agent: &Agent) -> String {
    let Some(tool) = &agent.tool else {
        return "Thinking".into();
    };
    let arg = tool.arg.lines().next().unwrap_or_default().trim();
    let file = arg.rsplit('/').next().unwrap_or(arg);
    let (verb, what) = match tool.name.as_str() {
        "Read" => ("Reading", file),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("Changing", file),
        "Write" => ("Writing", file),
        "Bash" => ("Running", arg),
        "Grep" | "Glob" | "LS" => ("Searching for", arg),
        "WebFetch" => ("Reading", arg),
        "WebSearch" => ("Searching the web for", arg),
        "Task" | "Agent" => ("Waiting for a helper", ""),
        "TodoWrite" | "TaskCreate" | "TaskUpdate" => ("Updating its list", ""),
        name => {
            // `mcp__dovetail__core_ask_user`: the last part says it.
            let name = name.rsplit("__").next().unwrap_or(name);
            ("Using", name.strip_prefix("core_").unwrap_or(name))
        }
    };
    format!("{verb} {what}").trim_end().to_owned()
}
