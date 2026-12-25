//! The clipboard and the program that opens links.
//!
//! Only macOS has a clipboard API here. On Linux the clipboard is reached through `wl-clipboard`
//! or `xclip`, which the core runs itself (`app/clipboard.rs`): there both functions answer
//! [`ClipboardError::NotBuiltIn`], and the caller goes on to those tools.

#[cfg(target_os = "macos")]
mod macos;

/// The program that opens a URL in the user's browser when `$BROWSER` does not name one.
pub const DEFAULT_OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// What the clipboard held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clipboard {
    /// An image, as the bytes of a PNG file.
    Png(Vec<u8>),
    /// Text, never empty.
    Text(String),
}

/// Why the clipboard could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClipboardError {
    /// This system has no clipboard API: use its command-line tools.
    #[error("this system's clipboard needs a command-line tool")]
    NotBuiltIn,
    /// The clipboard holds neither an image nor text.
    #[error("the clipboard is empty")]
    Empty,
    /// The system refused, or the content could not be converted.
    #[error("{0}")]
    Failed(String),
}

/// Reads the clipboard: an image if it holds one, else its text. A large image takes a moment to
/// convert, so call it off any main loop.
pub fn read_clipboard() -> Result<Clipboard, ClipboardError> {
    #[cfg(target_os = "macos")]
    return macos::read();
    #[cfg(not(target_os = "macos"))]
    Err(ClipboardError::NotBuiltIn)
}

/// Puts `text` on the clipboard.
pub fn write_clipboard(text: &str) -> Result<(), ClipboardError> {
    #[cfg(target_os = "macos")]
    return macos::write(text);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        Err(ClipboardError::NotBuiltIn)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn linux_leaves_the_clipboard_to_its_tools() {
        assert_eq!(read_clipboard(), Err(ClipboardError::NotBuiltIn));
        assert_eq!(write_clipboard("x"), Err(ClipboardError::NotBuiltIn));
        assert_eq!(DEFAULT_OPENER, "xdg-open");
    }
}
