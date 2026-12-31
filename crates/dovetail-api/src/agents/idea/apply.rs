//! How `idea` events change the snapshot.

use super::IdeaEvent;
use crate::apply::upsert;
use crate::snapshot::Snapshot;

pub(crate) fn apply(state: &mut Snapshot, event: IdeaEvent) {
    match event {
        IdeaEvent::Upserted(idea) => upsert(&mut state.ideas, idea, |i| i.id),
        IdeaEvent::Removed(id) => state.ideas.retain(|i| i.id != id),
    }
}
