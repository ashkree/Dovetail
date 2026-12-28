//! Everything the user can do in the page, as one list, and what each one does. Every key and
//! press becomes an [`Act`], and only [`Act::Say`] sends an agent a prompt.

use dovetail_api::agent::{Agent, AgentCommand, AgentId, AgentKind, AgentStatus};
use dovetail_api::app::AppCommand;
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::inbox::{InboxCommand, InboxId, InboxKind, PermissionAnswer};
use dovetail_api::project::{ProjectCommand, ProjectId};
use dovetail_api::{Command, Snapshot};
use serde::{Deserialize, Serialize};

use crate::format::is_web_link;
use crate::host::{HostView, Runner, Target};
use crate::state::State;
use crate::view::{Answer, Question, Shown, page};

/// Something the user did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    /// Send a message to an agent.
    Say {
        /// The agent.
        agent: String,
        /// The message, as typed.
        text: String,
    },
    /// Show an agent's chat.
    OpenChat {
        /// The agent; `None` for the project's coordinator.
        agent: Option<String>,
    },
    /// Load the messages before the ones that are loaded.
    LoadOlder {
        /// Whose chat.
        agent: String,
    },
    /// Open a link from a message in the browser.
    OpenLink {
        /// The address.
        url: String,
    },
    /// Show a permission request on the page.
    OpenRequest {
        /// The inbox item.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
    },
    /// Close the page.
    ClosePage,
    /// Answer a permission request.
    Decide {
        /// The id of the project it was asked in.
        project: String,
        /// The inbox item.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
        /// The answer.
        decision: Decision,
    },
    /// Go to the next thing that waits for an answer.
    Next,
    /// Stop an agent's turn.
    Stop {
        /// The agent.
        agent: String,
    },
    /// Put text on the clipboard.
    Copy {
        /// The text.
        text: String,
    },
    /// Go to Home. Like the next two, it asks first when that would cut off an agent.
    OpenHome,
    /// Open another project in this window.
    OpenProject {
        /// Its id.
        id: String,
    },
    /// Close the window.
    CloseWindow,
    /// The user's yes to the question that one of the three above asked.
    LeaveAnyway {
        /// Where they were going.
        to: Way,
    },
    /// The user's yes to opening a project with a message that Home's agent wrote. They have
    /// seen the text.
    OpenWithMessage {
        /// The project's id.
        id: String,
        /// The message for its coordinator.
        text: String,
    },
    /// Add a folder as a project.
    AddFolder {
        /// The folder, as typed: `~` is the home folder.
        path: String,
    },
    /// Make a new project.
    CreateProject {
        /// Its name.
        name: String,
        /// Only for research: it has no code.
        research: bool,
        /// Its folder, if it has one.
        path: Option<String>,
    },
}

/// The answer to a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Decision {
    /// Yes, this once.
    Allow,
    /// Yes, and add the offered rule.
    Always,
    /// No.
    Deny {
        /// Why, for the agent.
        why: Option<String>,
    },
}

/// A way out of what this window has open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum Way {
    /// To Home.
    Home,
    /// To another project.
    Project {
        /// Its id.
        id: String,
    },
    /// Closing the window.
    Close,
}

/// What an [`Act`] asks for beyond changing what is [`Shown`].
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A command for the core.
    Send(Command),
    /// Another core.
    Open(Target),
    /// A message for the project that [`Effect::Open`] leads to, once it is open.
    SendFirst(FirstMessage),
    /// Something for the page.
    Tell(Answer),
    /// The window closes.
    Close,
}

/// The message a project opens with, on its way there. The loop sends it once, or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstMessage {
    /// The project it is for.
    pub project: ProjectId,
    /// The message, for its coordinator.
    pub text: String,
}

/// Carries out `act`: changes what is shown, and returns the rest. `host`: who would stop with
/// the core.
pub fn perform(act: Act, state: &State, host: &HostView, shown: &mut Shown) -> Vec<Effect> {
    match act {
        Act::Say { agent, text } => vec![Effect::Send(prompt(AgentId(agent), text))],
        Act::OpenChat { agent } => {
            shown.chat = agent.map(AgentId);
            Vec::new()
        }
        Act::OpenRequest { item } => {
            open(InboxId(item), state.snap(), shown);
            Vec::new()
        }
        Act::ClosePage => {
            shown.page = None;
            Vec::new()
        }
        Act::Decide {
            project,
            item,
            decision,
        } => decide(&project, InboxId(item), decision, state.snap(), shown),
        Act::Next => next(state.snap(), shown),
        Act::Stop { agent } => stop(AgentId(agent), state.snap()),
        Act::LoadOlder { agent } => {
            let agent = AgentId(agent);
            let loaded = state.snap().conversations.get(&agent);
            let before = loaded.and_then(|tail| tail.entries.first()).map(|e| e.id);
            vec![Effect::Send(Command::Conversation(
                ConversationCommand::Load { agent, before },
            ))]
        }
        Act::OpenLink { url } if is_web_link(&url) => {
            vec![Effect::Send(Command::App(AppCommand::OpenExternal { url }))]
        }
        Act::OpenLink { .. } => Vec::new(),
        Act::Copy { text } => vec![Effect::Send(Command::App(AppCommand::Copy { text }))],
        Act::OpenHome => leave(Way::Home, state.snap(), host, shown),
        Act::OpenProject { id } => leave(Way::Project { id }, state.snap(), host, shown),
        Act::CloseWindow => leave(Way::Close, state.snap(), host, shown),
        Act::LeaveAnyway { to } => go(to, shown),
        // Home's agent is at work when it asks this, so the yes covers leaving it too.
        Act::OpenWithMessage { id, text } => {
            let project = ProjectId(id.clone());
            let mut effects = go(Way::Project { id }, shown);
            effects.push(Effect::SendFirst(FirstMessage { project, text }));
            effects
        }
        Act::AddFolder { path } => {
            let path = path.trim().into();
            vec![Effect::Send(Command::Project(ProjectCommand::Register {
                path,
            }))]
        }
        Act::CreateProject {
            name,
            research,
            path,
        } => {
            let path = path.map(Into::into);
            let (working_dir, repo) = if research { (path, None) } else { (None, path) };
            vec![Effect::Send(Command::Project(ProjectCommand::Create {
                name,
                account: None,
                working_dir,
                repo,
            }))]
        }
    }
}

fn open(item: InboxId, snap: &Snapshot, shown: &mut Shown) {
    if page::permission(snap, item).is_some() {
        shown.page = Some(item);
        shown.at = Some(item);
        shown.seen.insert(item);
    }
}

/// Answers `item`, and shows the next request of the same agent. One that is gone, or that was
/// asked in another project, gets no answer.
fn decide(
    project: &str,
    item: InboxId,
    decision: Decision,
    snap: &Snapshot,
    shown: &mut Shown,
) -> Vec<Effect> {
    let here = snap.project.as_ref().map_or("", |p| p.id.0.as_str());
    let Some(found) = page::permission(snap, item).filter(|_| here == project) else {
        return vec![Effect::Tell(Answer::Failed {
            message: "That request is gone: it was answered or withdrawn.".into(),
        })];
    };
    let answer = match decision {
        Decision::Allow => PermissionAnswer::Allow,
        Decision::Always => {
            // Without a rule to add, this would quietly be a plain yes.
            let offered = matches!(
                &found.kind,
                InboxKind::Permission { suggestions, .. } if !suggestions.is_empty()
            );
            if !offered {
                return Vec::new();
            }
            PermissionAnswer::AllowAlways
        }
        Decision::Deny { why } => PermissionAnswer::Deny {
            message: why.map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()),
        },
    };
    shown.page = None;
    if let Some(next) = page::next_from(snap, &found.agent, item) {
        open(next, snap, shown);
    }
    vec![Effect::Send(Command::Inbox(
        InboxCommand::AnswerPermission { item, answer },
    ))]
}

/// Goes to what waits after what `n` went to last: a request opens on the page, a question's chat
/// opens.
fn next(snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let note = |title: &str, text: String, waits| {
        vec![Effect::Tell(Answer::Note {
            title: title.into(),
            text,
            waits,
        })]
    };
    let waiting = page::waiting(snap);
    let after = |i: &&&dovetail_api::inbox::InboxItem| shown.at.is_none_or(|at| i.id > at);
    let Some(item) = waiting.iter().find(after).or(waiting.first()).copied() else {
        // On Home, what waits in the projects is on the screen.
        if snap.started_at_home && !snap.cross_project_needs_you.is_empty() {
            return Vec::new();
        }
        return note(
            "Nothing waits for you",
            "No request and no question is open.".into(),
            false,
        );
    };
    if page::permission(snap, item.id).is_some() {
        open(item.id, snap, shown);
        return Vec::new();
    }
    shown.at = Some(item.id);
    shown.page = None;
    shown.chat = Some(item.agent.clone());
    let who = page::name(snap, &item.agent);
    note(
        &format!("{who} asked you a question"),
        "It is in the chat. Answer it by writing there.".into(),
        true,
    )
}

/// Stops `agent`'s turn, if it is in one.
fn stop(agent: AgentId, snap: &Snapshot) -> Vec<Effect> {
    let turn = |a: &Agent| matches!(a.status, AgentStatus::Working | AgentStatus::NeedsYou);
    if !snap.agents.iter().any(|a| a.id == agent && turn(a)) {
        return Vec::new();
    }
    vec![Effect::Send(Command::Agent(AgentCommand::Interrupt {
        agent,
    }))]
}

/// `text` as the user's message to `agent`.
pub fn prompt(agent: AgentId, text: String) -> Command {
    Command::Conversation(ConversationCommand::Prompt {
        agent,
        text,
        attachments: Vec::new(),
        effort: None,
    })
}

/// Leaves for `to`, or asks first: a core that this window runs ends with it, and cuts off
/// whoever is working. A terminal app's core goes on, so leaving that one needs no question.
fn leave(to: Way, snap: &Snapshot, host: &HostView, shown: &mut Shown) -> Vec<Effect> {
    let ours = matches!(host, HostView::Connected { by: Runner::Window });
    // Already there: nothing ends.
    let stays = match &to {
        Way::Home => snap.started_at_home,
        Way::Project { id } => snap.project.as_ref().is_some_and(|p| p.id.0 == *id),
        Way::Close => false,
    };
    let working: Vec<String> = snap
        .agents
        .iter()
        .filter(|a| a.kind.is_session() && a.status == AgentStatus::Working)
        .map(called)
        .collect();
    if !ours || stays || working.is_empty() {
        return go(to, shown);
    }
    vec![Effect::Tell(Answer::Ask {
        question: may_i_leave(to, snap, &working),
    })]
}

fn go(to: Way, shown: &mut Shown) -> Vec<Effect> {
    *shown = Shown::default();
    vec![match to {
        Way::Home => Effect::Open(Target::Home),
        Way::Project { id } => Effect::Open(Target::Project(ProjectId(id))),
        Way::Close => Effect::Close,
    }]
}

/// What the page is told when the window goes to `target`. `snap` is the last project's.
pub fn leaving(target: &Target, snap: &Snapshot) -> Answer {
    let to = match target {
        Target::Project(id) => Way::Project { id: id.0.clone() },
        Target::Home | Target::Mock { .. } => Way::Home,
    };
    let name = name_of(&to, snap);
    Answer::Leaving { to, name }
}

/// What the user calls the place that `way` leads to.
fn name_of(way: &Way, snap: &Snapshot) -> String {
    match way {
        Way::Home => "Home".into(),
        Way::Project { id } => {
            let project = snap.projects.iter().find(|p| p.id.0 == *id);
            project.map_or_else(|| id.clone(), |p| p.name.clone())
        }
        Way::Close => String::new(),
    }
}

/// What the page calls `agent` in a sentence.
fn called(agent: &Agent) -> String {
    match agent.kind {
        AgentKind::Coordinator => "the coordinator".into(),
        AgentKind::Home => "Dovetail".into(),
        _ => agent.name.clone(),
    }
}

fn may_i_leave(to: Way, snap: &Snapshot, working: &[String]) -> Question {
    let (them, it) = match working {
        [one] => (one.clone(), "it"),
        many => (format!("{} agents", many.len()), "them"),
    };
    let (what, yes) = match &to {
        Way::Home => ("Go Home".into(), "go Home"),
        Way::Project { .. } => (format!("Open {}", name_of(&to, snap)), "open it"),
        Way::Close => ("Close the window".into(), "close"),
    };
    let text = match working {
        [_] => "It is working now and stops in the middle. When you come back, it carries on \
                only after you write to it."
            .into(),
        [first @ .., last] => format!(
            "{} and {last} are working now and stop in the middle. When you come back, each \
             carries on only after you write to it.",
            capital(&first.join(", "))
        ),
        [] => String::new(),
    };
    Question {
        title: format!("{what} and stop {them}?"),
        text,
        message: None,
        yes: format!("Stop {it} and {yes}"),
        no: "Stay".into(),
        act: Act::LeaveAnyway { to },
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each. A new act does not compile until it is in here.
    fn every_act() -> Vec<Act> {
        let word = || String::from("x");
        let after = |act: &Act| match act {
            Act::Say { .. } => Some(Act::OpenChat { agent: None }),
            Act::OpenChat { .. } => Some(Act::LoadOlder { agent: word() }),
            Act::LoadOlder { .. } => Some(Act::OpenRequest { item: 1 }),
            Act::OpenRequest { .. } => Some(Act::ClosePage),
            Act::ClosePage => Some(Act::Decide {
                project: word(),
                item: 1,
                decision: Decision::Deny { why: Some(word()) },
            }),
            Act::Decide { .. } => Some(Act::Next),
            Act::Next => Some(Act::Stop { agent: word() }),
            Act::Stop { .. } => Some(Act::OpenLink {
                url: "https://example.com".into(),
            }),
            Act::OpenLink { .. } => Some(Act::Copy { text: word() }),
            Act::Copy { .. } => Some(Act::OpenHome),
            Act::OpenHome => Some(Act::OpenProject { id: word() }),
            Act::OpenProject { .. } => Some(Act::CloseWindow),
            Act::CloseWindow => Some(Act::LeaveAnyway {
                to: Way::Project { id: word() },
            }),
            Act::LeaveAnyway { .. } => Some(Act::OpenWithMessage {
                id: word(),
                text: word(),
            }),
            Act::OpenWithMessage { .. } => Some(Act::AddFolder { path: word() }),
            Act::AddFolder { .. } => Some(Act::CreateProject {
                name: word(),
                research: false,
                path: None,
            }),
            Act::CreateProject { .. } => None,
        };
        let first = Act::Say {
            agent: word(),
            text: word(),
        };
        std::iter::successors(Some(first), after).collect()
    }

    /// Prompts cost money and change what the AI does. The user must see each one as their own
    /// message, so nothing else they press may send one. The exception is `OpenWithMessage`: the
    /// message that Home's agent wrote, after the user saw it and said yes. What may become of
    /// it is tested in `bridge.rs`.
    #[test]
    fn only_say_and_a_confirmed_first_message_send_a_prompt() {
        for act in every_act() {
            let effects = perform(
                act.clone(),
                &State::default(),
                &HostView::Connecting,
                &mut Shown::default(),
            );
            let has = |is: fn(&Effect) -> bool| effects.iter().any(is);
            let prompts = has(|effect| {
                matches!(
                    effect,
                    Effect::Send(
                        Command::Conversation(ConversationCommand::Prompt { .. })
                            | Command::Project(ProjectCommand::Open {
                                prompt: Some(_),
                                ..
                            })
                    )
                )
            });
            let first = has(|effect| matches!(effect, Effect::SendFirst(_)));
            assert_eq!(prompts, matches!(act, Act::Say { .. }), "{act:?}");
            let confirmed = matches!(act, Act::OpenWithMessage { .. });
            assert_eq!(first, confirmed, "{act:?}");
        }
    }

    /// An answer lands on the request the user read, or on nothing: not on the next one, not on
    /// one of another project with the same number, and not twice.
    #[test]
    fn an_answer_goes_to_its_request_and_a_gone_one_gets_none() {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let project = snap.project.as_ref().expect("a project").id.0.clone();
        let agent = snap.agents[0].id.clone();
        let item = |id| dovetail_api::inbox::InboxItem {
            id: InboxId(id),
            agent: agent.clone(),
            at_ms: 0,
            title: None,
            options: Vec::new(),
            round: None,
            kind: InboxKind::Permission {
                tool: "Bash".into(),
                input: serde_json::json!({"command": "ls"}),
                reason: None,
                suggestions: Vec::new(),
            },
        };
        snap.inbox = vec![item(4), item(5)];
        let mut shown = Shown::default();
        let answer = |snap: &Snapshot, shown: &mut Shown, project: &str, id, decision| {
            decide(project, InboxId(id), decision, snap, shown)
        };
        let sent = |effects: &[Effect]| {
            effects
                .iter()
                .filter_map(|e| match e {
                    Effect::Send(command) => Some(command.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let command = |id, answer| {
            Command::Inbox(InboxCommand::AnswerPermission {
                item: InboxId(id),
                answer,
            })
        };

        let effects = answer(&snap, &mut shown, &project, 4, Decision::Allow);
        assert_eq!(sent(&effects), [command(4, PermissionAnswer::Allow)]);
        // The next one of the same agent is on the page now.
        assert_eq!(shown.page, Some(InboxId(5)));

        // No rule was offered, so "always" is no answer at all.
        let effects = answer(&snap, &mut shown, &project, 5, Decision::Always);
        assert!(sent(&effects).is_empty());
        let effects = answer(&snap, &mut shown, "elsewhere", 5, Decision::Allow);
        assert!(sent(&effects).is_empty());

        snap.inbox.clear();
        let effects = answer(&snap, &mut shown, &project, 5, Decision::Allow);
        assert!(sent(&effects).is_empty());
        assert!(matches!(effects[..], [Effect::Tell(Answer::Failed { .. })]));
    }
}
