//! How `area` events change the snapshot.

use super::AreaEvent;
use crate::apply::upsert;
use crate::snapshot::Snapshot;

pub(crate) fn apply(state: &mut Snapshot, event: AreaEvent) {
    match event {
        AreaEvent::Upserted(area) => upsert(&mut state.areas, area, |a| a.id),
        AreaEvent::Removed(id) => state.areas.retain(|a| a.id != id),
    }
}
