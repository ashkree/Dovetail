//! Everything the user can do in the page, as one list, and what each one does. Every key and
//! press becomes an [`Act`], and only [`Act::Say`] sends an agent a prompt.

use dovetail_api::Command;
use dovetail_api::agent::AgentId;
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::project::ProjectId;
use serde::Deserialize;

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
        /// The agent.
        agent: String,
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
pub fn perform(act: Act, _state: &State, shown: &mut Shown) -> Vec<Effect> {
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
            shown.chat = Some(AgentId(agent));
            Vec::new()
        }
        Act::OpenHome => vec![Effect::Open(Target::Home)],
        Act::OpenProject { id } => vec![Effect::Open(Target::Project(ProjectId(id)))],
    }
}
