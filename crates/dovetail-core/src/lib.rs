#![doc = include_str!("../ARCHITECTURE.md")]

pub(crate) mod activity;
pub mod agents;
pub mod app;
pub mod code;
pub mod engine;
pub mod mcp;
pub(crate) mod research;
pub mod sessions;
pub mod settings;
pub mod storage;
pub mod tracking;
pub(crate) mod visual;

// Root re-exports for moved domains/infrastructure kept for crate-internal callers and
// integration tests in `crates/dovetail-core/tests/` (docs/plan/core-by-domain.md, task #59).
pub(crate) use activity::inbox;
pub use agents::attachments::read_picture;
pub(crate) use agents::{attachments, journal, tangents};
pub(crate) use app::clipboard;
pub use app::upgrade;
pub use code::heavy;
pub(crate) use code::{worktree, worktree_info};
pub use engine as service;
pub(crate) use mcp::{socket, tools};
pub(crate) use research::docs;
pub use research::{RebuildError, Rebuilt, rebuild_files};
pub use sessions as session;
pub(crate) use sessions::{foreground, oom};
pub use sessions::{memory, takeover};
pub(crate) use settings::profile;
pub use settings::{config, paths, portable, recipe};
pub use storage as db;
pub(crate) use tracking::project_admin;
pub use tracking::projects;
pub use tracking::relocate;
pub use tracking::{add_repo, merge_project, project_ops, rename_id, rename_repo, working_dir};
pub(crate) use visual::preview;

pub use engine::open::{OpenError, Opened, join, open, open_with};
pub use engine::start::{Launch, StartError, Target, start};
pub use engine::{COORDINATOR, CoreError, CoreHandle, CoreOptions, UpgradeOptions, spawn};
pub use mcp::socket::{AttachError, attach};
pub use sessions::drivers::Drivers;
