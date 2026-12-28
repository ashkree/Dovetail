//! The client's copy of the core's state, kept current with [`dovetail_api::apply`]. The page has
//! no copy: it gets views made from this one.

use std::collections::BTreeMap;

use dovetail_api::agent::AgentId;
use dovetail_api::conversation::ConversationEvent;
use dovetail_api::{ApplyResult, Event, ServerMsg, Snapshot, apply};

/// What a message from the core did to the [`State`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Received {
    /// It was folded in.
    Applied,
    /// Nothing changed.
    Ignored,
    /// Events were missed: ask the core for a fresh snapshot. Said once per gap.
    Resync,
}

/// The snapshot, and how often each chat changed.
#[derive(Debug, Default)]
pub struct State {
    snap: Snapshot,
    /// A first snapshot has arrived.
    ready: bool,
    /// Events were missed and the fresh snapshot is not here yet.
    resyncing: bool,
    /// Counts every change to any chat.
    changes: u32,
    /// `changes` at each chat's last change.
    chats: BTreeMap<AgentId, u32>,
    /// `changes` at the last snapshot, which may have changed every chat.
    all_chats: u32,
}

impl State {
    /// Forgets everything, for another project. Keeps counting, so a chat there never has the
    /// revision that the page last saw here.
    pub fn clear(&mut self) {
        *self = Self {
            changes: self.changes,
            ..Self::default()
        };
    }

    /// The state as last received.
    pub fn snap(&self) -> &Snapshot {
        &self.snap
    }

    /// Whether there is anything to show yet.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// A number that changes whenever `agent`'s chat does. Cheaper than comparing the messages.
    pub fn chat_revision(&self, agent: &AgentId) -> u32 {
        self.chats.get(agent).copied().unwrap_or(self.all_chats)
    }

    /// Folds in one message from the core.
    pub fn receive(&mut self, msg: ServerMsg) -> Received {
        match msg {
            ServerMsg::Hello { .. } => Received::Ignored,
            ServerMsg::Snapshot(snap) => {
                self.snap = snap;
                self.ready = true;
                self.resyncing = false;
                self.changes = self.changes.wrapping_add(1);
                self.all_chats = self.changes;
                self.chats.clear();
                Received::Applied
            }
            ServerMsg::Event { seq, event } => {
                let chat = changed_chat(&event);
                match apply(&mut self.snap, seq, event) {
                    ApplyResult::Applied => {
                        if let Some(agent) = chat {
                            self.changes = self.changes.wrapping_add(1);
                            self.chats.insert(agent, self.changes);
                        }
                        Received::Applied
                    }
                    ApplyResult::Stale => Received::Ignored,
                    ApplyResult::Gap { .. } if self.resyncing => Received::Ignored,
                    ApplyResult::Gap { expected, got } => {
                        tracing::warn!(expected, got, "event gap; asking for a resync");
                        self.resyncing = true;
                        Received::Resync
                    }
                }
            }
        }
    }
}

/// The agent whose messages `event` changes.
fn changed_chat(event: &Event) -> Option<AgentId> {
    match event {
        Event::Conversation(
            ConversationEvent::Appended { agent, .. }
            | ConversationEvent::AssistantDelta { agent, .. }
            | ConversationEvent::Page { agent, .. },
        ) => Some(agent.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::app::AppEvent;

    fn building(seq: u64, on: bool) -> ServerMsg {
        ServerMsg::Event {
            seq,
            event: Event::App(AppEvent::UpgradeBuilding(on)),
        }
    }

    #[test]
    fn a_missed_event_asks_once_and_the_fresh_snapshot_carries_on() {
        let mut state = State::default();
        assert!(!state.is_ready());
        state.receive(ServerMsg::Snapshot(Snapshot {
            seq: 4,
            ..Snapshot::default()
        }));
        assert_eq!(state.receive(building(5, true)), Received::Applied);

        // 6 is lost. Nothing after it may be folded in, and one request is enough.
        assert_eq!(state.receive(building(7, false)), Received::Resync);
        assert_eq!(state.receive(building(8, false)), Received::Ignored);
        assert!(state.snap().upgrade_building);

        state.receive(ServerMsg::Snapshot(Snapshot {
            seq: 8,
            ..Snapshot::default()
        }));
        assert_eq!(state.receive(building(9, true)), Received::Applied);
        assert!(state.snap().upgrade_building);
        // A second gap asks again.
        assert_eq!(state.receive(building(11, false)), Received::Resync);
    }
}
