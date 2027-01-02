//! The settings the user changes in the app. They are part of `config.toml`; the rest of that file
//! is changed in an editor. Which program runs, which account is billed and what sessions may do
//! is left out on purpose: nothing here can name it.

use serde::{Deserialize, Serialize};

/// The settings as they are now, defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Where the file is, for the settings that are not here.
    pub file: String,
    /// The model of new sessions; `None` leaves it to Claude Code.
    pub default_model: Option<String>,
    /// The model of side chats.
    pub side_chat_model: Option<String>,
    /// The model of Home's agent; `None` is `default_model`.
    pub home_model: Option<String>,
    /// Most areas and helpers with a job under way at once.
    pub areas_on: u32,
    /// How many running efforts are fine; more only warns.
    pub max_efforts: u32,
    /// The coordinator's memory cap, in gigabytes.
    pub coordinator_gb: u32,
    /// Each slice's memory cap, in gigabytes.
    pub slice_gb: u32,
    /// The Claude accounts a project can run under, by profile name.
    pub accounts: Vec<String>,
}

/// One setting and what it should be; `None` goes back to the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    /// [`Settings::default_model`].
    DefaultModel(Option<String>),
    /// [`Settings::side_chat_model`].
    SideChatModel(Option<String>),
    /// [`Settings::home_model`].
    HomeModel(Option<String>),
    /// [`Settings::areas_on`], at least 1.
    AreasOn(u32),
    /// [`Settings::max_efforts`], at least 1.
    MaxEfforts(u32),
    /// [`Settings::coordinator_gb`], at least 1.
    CoordinatorGb(u32),
    /// [`Settings::slice_gb`], at least 1.
    SliceGb(u32),
}
