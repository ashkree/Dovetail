//! Tests for the `idea` feature.

use dovetail_api::agent::AgentId;
use dovetail_api::idea::{Idea, IdeaEvent, IdeaId, agent_idea, idea_agent};
use dovetail_api::{Event, Snapshot};

use crate::common::Case;

pub fn idea() -> Idea {
    Idea {
        id: IdeaId(5),
        title: "Undo for tasks".into(),
        file: "/home/you/shop/.dovetail/ideas/undo-for-tasks.md".into(),
        page: "**Why:** things go missing".into(),
        sent_ms: Some(1_700_000_000_000),
        changed: true,
    }
}

pub fn cases() -> Vec<Case> {
    let other = Idea {
        id: IdeaId(6),
        page: String::new(),
        sent_ms: None,
        changed: false,
        ..idea()
    };
    let events = [
        IdeaEvent::Upserted(idea()),
        IdeaEvent::Upserted(other),
        IdeaEvent::Upserted(Idea {
            changed: false,
            ..idea()
        }),
        IdeaEvent::Removed(IdeaId(6)),
    ];
    let events = events.into_iter().map(Event::Idea);
    vec![Case::new(
        "idea",
        Snapshot::default(),
        (1..).zip(events).collect(),
    )]
}

#[test]
fn an_idea_and_its_chat_name_each_other() {
    assert_eq!(agent_idea(&idea_agent(IdeaId(5))), Some(IdeaId(5)));
    assert_eq!(agent_idea(&AgentId("idea-box".into())), None);
}
