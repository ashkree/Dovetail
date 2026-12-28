//! The client's copy of the core's state, kept current with [`dovetail_api::apply`]. The page has
//! no copy: it gets views made from this one.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dovetail_api::agent::{AgentId, AgentStatus};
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

/// Words count as arriving for this long after the last of them. The core does not say when an
/// answer is complete.
const QUIET: Duration = Duration::from_millis(1500);

/// What the snapshot does not keep about an agent that is working.
#[derive(Debug)]
struct Turn {
    /// When it was first seen working, in Unix milliseconds.
    since_ms: i64,
    /// When words last arrived; `None` once something else has been added to its chat.
    wrote: Option<Instant>,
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
    /// Every agent that is working now.
    turns: BTreeMap<AgentId, Turn>,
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

    /// Since when `agent` has been working, in Unix milliseconds; `None` if it is not.
    pub fn working_since(&self, agent: &AgentId) -> Option<i64> {
        self.turns.get(agent).map(|t| t.since_ms)
    }

    /// Whether words of `agent`'s are arriving at `now`.
    pub fn writing(&self, agent: &AgentId, now: Instant) -> bool {
        let wrote = self.turns.get(agent).and_then(|t| t.wrote);
        wrote.is_some_and(|at| now.saturating_duration_since(at) < QUIET)
    }

    /// When, after `now`, some agent's words next stop counting as arriving. Nothing from the
    /// core says so, so whoever shows it has to look again then.
    pub fn quiet_at(&self, now: Instant) -> Option<Instant> {
        let ends = self.turns.values().filter_map(|t| t.wrote);
        ends.map(|at| at + QUIET).filter(|end| *end > now).min()
    }

    /// Starts a clock for each agent that began working, and drops those of the others.
    fn follow_turns(&mut self) {
        let works = |id: &AgentId| {
            let mut agents = self.snap.agents.iter();
            agents.any(|a| a.id == *id && a.status == AgentStatus::Working)
        };
        self.turns.retain(|id, _| works(id));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let since_ms = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
        for agent in &self.snap.agents {
            if agent.status == AgentStatus::Working {
                let turn = Turn {
                    since_ms,
                    wrote: None,
                };
                self.turns.entry(agent.id.clone()).or_insert(turn);
            }
        }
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
                self.follow_turns();
                Received::Applied
            }
            ServerMsg::Event { seq, event } => {
                let chat = changed_chat(&event);
                let words = matches!(
                    event,
                    Event::Conversation(ConversationEvent::AssistantDelta { .. })
                );
                match apply(&mut self.snap, seq, event) {
                    ApplyResult::Applied => {
                        self.follow_turns();
                        if let Some(agent) = chat {
                            if let Some(turn) = self.turns.get_mut(&agent) {
                                turn.wrote = words.then(Instant::now);
                            }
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
