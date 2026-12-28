//! What differs between the operating systems Dovetail runs on (ADR 0037): the base folders
//! ([`dirs`]), facts about running processes ([`proc`]), and the clipboard and link opener
//! ([`desktop`]). Also what the window's environment has that other programs must not get
//! ([`window`]).
//!
//! A leaf crate: it depends on no other workspace crate. Each module has one public API; the
//! code for each system sits in its own file behind it, so callers need no `cfg` of their own.

pub mod desktop;
pub mod dirs;
pub mod proc;
pub mod window;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("Dovetail runs on Linux and macOS only (docs/plan/native-platform.md)");
