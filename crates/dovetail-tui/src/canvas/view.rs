//! Terminal cell pixel dimensions for sizing kitty graphics figures.

/// One terminal cell in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPx {
    /// Width.
    pub w: u16,
    /// Height.
    pub h: u16,
}
