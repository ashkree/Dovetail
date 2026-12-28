//! Everything the user can do in the page, as one list, and what each one does. Every key and
//! press becomes an [`Act`], and only [`Act::Say`] sends an agent a prompt.

use dovetail_api::Command;
use dovetail_api::agent::AgentId;
use dovetail_api::app::AppCommand;
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::project::ProjectId;
use serde::Deserialize;

use crate::format::is_web_link;
use crate::host::Target;
use crate::state::State;
use crate::view::Shown;

/// Something the user did.
#[derive(Debug, Clone, PartialEq, Deserialize)]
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
    /// Go to Home.
    OpenHome,
    /// Open another project in this window.
    OpenProject {
        /// Its id.
        id: String,
    },
}

/// What an [`Act`] asks for beyond changing what is [`Shown`].
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A command for the core.
    Send(Command),
    /// Another core.
    Open(Target),
}

/// Carries out `act`: changes what is shown, and returns the rest.
pub fn perform(act: Act, state: &State, shown: &mut Shown) -> Vec<Effect> {
    match act {
        Act::Say { agent, text } => {
            vec![Effect::Send(Command::Conversation(
                ConversationCommand::Prompt {
                    agent: AgentId(agent),
                    text,
                    attachments: Vec::new(),
                    effort: None,
                },
            ))]
        }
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
        Act::OpenHome => {
            *shown = Shown::default();
            vec![Effect::Open(Target::Home)]
        }
        Act::OpenProject { id } => {
            *shown = Shown::default();
            vec![Effect::Open(Target::Project(ProjectId(id)))]
        }
    }
}

#[cfg(test)]
mod tests {
    use dovetail_api::project::ProjectCommand;

    use super::*;

    /// One of each. A new act does not compile until it is in here.
    fn every_act() -> Vec<Act> {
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
            Act::OpenProject { .. } => None,
        };
        let first = Act::Say {
            agent: word(),
            text: word(),
        };
        std::iter::successors(Some(first), after).collect()
    }

    /// Prompts cost money and change what the AI does. The user must see each one as their own
    /// message, so nothing else they press may send one.
    #[test]
    fn only_say_sends_a_prompt() {
        for act in every_act() {
            let says = matches!(act, Act::Say { .. });
            let effects = perform(act.clone(), &State::default(), &mut Shown::default());
            let prompts = effects.iter().any(|effect| {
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
            assert_eq!(prompts, says, "{act:?}");
        }
    }
}
