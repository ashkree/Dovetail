//! Settings domain: user configuration, worktree recipes, Claude profiles, and filesystem paths.

pub mod builtin_skills;
pub mod config;
pub mod edit;
pub(crate) mod live;
mod live_pipeline;
pub mod paths;
pub mod pipeline;
pub mod portable;
pub mod profile;
pub mod recipe;
