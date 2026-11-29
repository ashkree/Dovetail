//! Tests for the `journal` (coordinator handoff) feature.

use crate::common::{Case, roundtrip};
use dovetail_api::journal::{JournalCommand, JournalEvent, JournalState};
use dovetail_api::{Command, Event, ServerMsg, Snapshot};

pub fn cases() -> Vec<Case> {
    vec![Case::new(
        "journal",
        Snapshot::default(),
        vec![(
            1,
            Event::Journal(JournalEvent::Changed(JournalState { closing: true })),
        )],
    )]
}

#[test]
fn journal_commands_and_events_roundtrip() {
    roundtrip(&ServerMsg::Event {
        seq: 0,
        event: Event::Journal(JournalEvent::Changed(JournalState { closing: true })),
    });

    for command in [
        Command::Journal(JournalCommand::Handoff),
        Command::Journal(JournalCommand::FreshSession),
    ] {
        roundtrip(&command);
    }
}
