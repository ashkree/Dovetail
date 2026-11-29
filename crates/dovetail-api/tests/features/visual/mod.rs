//! Tests for the `visual` domain.

use crate::common::Case;

mod canvas;
mod design;

pub fn cases() -> Vec<Case> {
    [canvas::cases(), design::cases()]
        .into_iter()
        .flatten()
        .collect()
}
