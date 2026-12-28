//! One greeter at a time. Every core can run Home's agent on the one chat in `<data>/home/`: a
//! window on Home, and a TUI with a project open that shows Home. The first to write to it holds
//! a file lock until it ends, so the chat never has two processes, or two writers.

use std::fs::TryLockError;

use dovetail_api::Command;
use dovetail_api::agent::{AgentId, HOME_AGENT};
use dovetail_api::agents::journal::JournalCommand;
use dovetail_api::agents::model::ModelCommand;
use dovetail_api::conversation::ConversationCommand;

use crate::engine::Core;
use crate::engine::screens::To;
use crate::sessions::SessionError;

/// Whether `command` changes Home's chat or its session.
fn writes_to_home(command: &Command) -> bool {
    let agent = match command {
        Command::Conversation(
            ConversationCommand::Prompt { agent, .. } | ConversationCommand::RunShell { agent, .. },
        )
        | Command::Journal(
            JournalCommand::HandoffAgent { agent } | JournalCommand::FreshAgent { agent },
        )
        | Command::Model(
            ModelCommand::Set { agent, .. } | ModelCommand::SwitchDriver { agent, .. },
        ) => agent,
        _ => return false,
    };
    agent.0 == HOME_AGENT
}

impl Core {
    /// Before `command` runs: when it is the first here to write to Home's chat, takes the chat
    /// and shows what another core added to it since this one started.
    pub(crate) async fn prepare_greeter(&mut self, command: &Command) -> Result<(), SessionError> {
        if !writes_to_home(command) || !self.take_greeter()? {
            return Ok(());
        }
        let home = AgentId(HOME_AGENT.into());
        let shown = |core: &Core| {
            let row = core.agents.rows.get(&home).map(|r| r.agent.clone());
            (row, core.agents.tails.get(&home).cloned())
        };
        let before = shown(self);
        self.load_home_agent().await;
        if shown(self) != before {
            self.send_snapshot(To::All).await;
        }
        Ok(())
    }

    /// Takes Home's chat for this core, until it ends. `true` when it was not held before.
    pub(crate) fn take_greeter(&mut self) -> Result<bool, SessionError> {
        if self.agents.greeter.is_some() || self.agents.home.is_none() {
            return Ok(false);
        }
        let path = self.paths.home_dir().join("greeter.lock");
        let file = match std::fs::File::create(&path) {
            Ok(file) => file,
            Err(e) => {
                tracing::warn!("locking Home's chat: {}: {e}", path.display());
                return Ok(false);
            }
        };
        match file.try_lock() {
            Ok(()) => {
                self.agents.greeter = Some(file);
                Ok(true)
            }
            Err(TryLockError::WouldBlock) => Err(SessionError::GreeterElsewhere),
            Err(TryLockError::Error(e)) => {
                tracing::warn!("locking Home's chat: {}: {e}", path.display());
                Ok(false)
            }
        }
    }
}
