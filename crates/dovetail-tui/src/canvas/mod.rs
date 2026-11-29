//! Kitty graphics support for reading-mode figures (`detect`, `kitty`, `view`).
//!
//! [`kitty`] writes the escape sequences; [`detect`] decides whether the terminal can show
//! images at all. Without them figures fall back to text.

pub mod detect;
pub mod kitty;
pub mod view;
