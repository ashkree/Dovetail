//! Everything the user can do in the page, as one list, and what each one does. Every key and
//! press becomes an [`Act`], and only [`Act::Say`] sends an agent a prompt.

use dovetail_api::agent::{Agent, AgentId, AgentKind, AgentStatus};
use dovetail_api::app::AppCommand;
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::project::{ProjectCommand, ProjectId};
use dovetail_api::{Command, Snapshot};
use serde::{Deserialize, Serialize};

use crate::format::is_web_link;
use crate::host::{HostView, Runner, Target};
use crate::state::State;
use crate::view::{Answer, Question, Shown};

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
    /// Send the first message that Home's agent wrote for a project, once that is open. Only
    /// after the user saw it and said yes ([`Question::then`]).
    SendFirst {
        /// The project it is for.
        project: String,
        /// The message.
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
    /// Something for the page.
    Tell(Answer),
    /// The window closes.
    Close,
}

/// Carries out `act`: changes what is shown, and returns the rest. `host`: who would stop with
/// the core.
pub fn perform(act: Act, state: &State, host: &HostView, shown: &mut Shown) -> Vec<Effect> {
    match act {
        Act::Say { agent, text } => say(AgentId(agent), text),
        Act::OpenChat { agent } => {
            shown.chat = agent.map(AgentId);
            Vec::new()
        }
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
        Act::LeaveAnyway { to } => go(to, state.snap(), shown),
        Act::SendFirst { project, text } => first_message(&project, text, state.snap()),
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

fn say(agent: AgentId, text: String) -> Vec<Effect> {
    vec![Effect::Send(Command::Conversation(
        ConversationCommand::Prompt {
            agent,
            text,
            attachments: Vec::new(),
            effort: None,
        },
    ))]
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
        return go(to, snap, shown);
    }
    vec![Effect::Tell(Answer::Ask {
        question: may_i_leave(to, snap, &working),
    })]
}

fn go(to: Way, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let target = match &to {
        Way::Home => Target::Home,
        Way::Project { id } => Target::Project(ProjectId(id.clone())),
        Way::Close => return vec![Effect::Close],
    };
    *shown = Shown::default();
    let name = name_of(&to, snap);
    // First, so that the page puts the last project away before anything of the next arrives.
    vec![
        Effect::Tell(Answer::Leaving { to, name }),
        Effect::Open(target),
    ]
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

/// `text` for the coordinator of `project`, if that is what is open now.
fn first_message(project: &str, text: String, snap: &Snapshot) -> Vec<Effect> {
    let open = snap.project.as_ref().is_some_and(|p| p.id.0 == project);
    let coordinator = snap
        .agents
        .iter()
        .find(|a| open && a.kind == AgentKind::Coordinator);
    let Some(coordinator) = coordinator else {
        return Vec::new();
    };
    say(coordinator.id.clone(), text)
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
        then: None,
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
    use dovetail_api::ServerMsg;

    use super::*;

    /// One of each. A new act does not compile until it is in here. `here` is the open project.
    fn every_act(here: &str) -> Vec<Act> {
        let word = || String::from("x");
        let after = |act: &Act| match act {
            Act::Say { .. } => Some(Act::OpenChat { agent: None }),
            Act::OpenChat { .. } => Some(Act::LoadOlder { agent: word() }),
            Act::LoadOlder { .. } => Some(Act::OpenLink {
                url: "https://example.com".into(),
            }),
            Act::OpenLink { .. } => Some(Act::Copy { text: word() }),
            Act::Copy { .. } => Some(Act::OpenHome),
            Act::OpenHome => Some(Act::OpenProject { id: word() }),
            Act::OpenProject { .. } => Some(Act::CloseWindow),
            Act::CloseWindow => Some(Act::LeaveAnyway {
                to: Way::Project { id: word() },
            }),
            Act::LeaveAnyway { .. } => Some(Act::SendFirst {
                project: here.into(),
                text: word(),
            }),
            Act::SendFirst { .. } => Some(Act::AddFolder { path: word() }),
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
    /// message, so nothing else they press may send one. The exception is `SendFirst`: the
    /// message that Home's agent wrote, after the user saw it and said yes. It reaches the
    /// project it was meant for, and no other.
    #[test]
    fn only_say_and_a_confirmed_first_message_send_a_prompt() {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let snap = mock.state().clone();
        let here = snap.project.as_ref().expect("an open project").id.0.clone();
        let mut state = State::default();
        state.receive(ServerMsg::Snapshot(snap));
        let prompts = |act: &Act| {
            let mut shown = Shown::default();
            let effects = perform(act.clone(), &state, &HostView::Connecting, &mut shown);
            let is_prompt = |effect: &&Effect| {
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
            };
            effects.iter().filter(is_prompt).count()
        };
        for act in every_act(&here) {
            let may = matches!(act, Act::Say { .. } | Act::SendFirst { .. });
            assert_eq!(prompts(&act), usize::from(may), "{act:?}");
        }
        let elsewhere = Act::SendFirst {
            project: "another".into(),
            text: "x".into(),
        };
        assert_eq!(prompts(&elsewhere), 0);
    }
}
