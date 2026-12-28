//! What each part of the screen needs, made from the [`State`](crate::state::State). Each view is
//! made again after every change and sent when it differs, so keep them small and quick to make.

use dovetail_api::Event;
use dovetail_api::agent::AgentId;
use dovetail_api::app::AppEvent;
use serde::Serialize;

pub mod chat;
pub mod home;
pub mod page;
pub mod side;

/// What the user has open. Only this window knows it, and [`crate::act::perform`] changes it.
#[derive(Debug, Default)]
pub struct Shown {
    /// The open chat; `None` for the coordinator's.
    pub chat: Option<AgentId>,
}

/// What came of something the user just did, for events the snapshot does not keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    /// It could not be done.
    Failed {
        /// Why, for the user.
        message: String,
    },
}

/// The answer in `event`, if it is one.
pub fn answer(event: &Event) -> Option<Answer> {
    match event {
        Event::App(AppEvent::CommandFailed { message }) => Some(Answer::Failed {
            message: message.clone(),
        }),
        _ => None,
    }
}
