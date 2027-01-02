//! Tests for the `area` feature.

use dovetail_api::area::{
    Area, AreaEvent, AreaId, AreaPath, Job, JobId, JobState, PassedStage, Stage, StageResult,
};
use dovetail_api::effort::BuildId;
use dovetail_api::task::TaskId;
use dovetail_api::{Event, Snapshot};

use crate::common::Case;

pub fn area() -> Area {
    Area {
        id: AreaId(3),
        name: "core".into(),
        paths: vec![AreaPath {
            repo: Some("shop-api".into()),
            path: "src/pay/**".into(),
        }],
        notes: "Mind the lock order.".into(),
        colour: 2,
        last_on_ms: Some(1_700_000_000_000),
        helper: false,
        jobs: vec![Job {
            id: JobId(9),
            area: AreaId(3),
            task: TaskId(1),
            build: Some(BuildId(4)),
            brief: "Make it retry".into(),
            state: JobState::Running,
            stages: vec![Stage::Build, Stage::Review, Stage::Land],
            stage: Some(Stage::Review),
            branch: Some("dovetail/core-9".into()),
            summary: String::new(),
            passed: vec![PassedStage {
                stage: Stage::Build,
                result: StageResult::Pass,
                why: "it retries".into(),
                page: "What was built".into(),
                commit: Some("abc123".into()),
                at_ms: 1_700_000_000_000,
            }],
            created_ms: 1_700_000_000_000,
            finished_ms: None,
        }],
    }
}

pub fn cases() -> Vec<Case> {
    let other = Area {
        id: AreaId(4),
        jobs: Vec::new(),
        ..area()
    };
    let events = [
        AreaEvent::Upserted(area()),
        AreaEvent::Upserted(other),
        AreaEvent::Upserted(Area {
            notes: "Newer".into(),
            ..area()
        }),
        AreaEvent::Removed(AreaId(4)),
    ];
    let events = events.into_iter().map(Event::Area);
    vec![Case::new(
        "area",
        Snapshot::default(),
        (1..).zip(events).collect(),
    )]
}
