//! Reading one file for a screen ([`super::WorktreeCommand::LoadFile`]).

use serde::{Deserialize, Serialize};

/// The largest file [`super::WorktreeCommand::LoadFile`] reads, in bytes.
pub const MAX_VIEWED_BYTES: u64 = 1024 * 1024;

/// Why a file is not shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileError {
    /// There is no such file.
    Missing,
    /// It is not inside the project's repos, worktrees, working directory or research folder,
    /// after links and `..` are resolved.
    Outside,
    /// A folder, a socket or another thing that is not a regular file.
    NotAFile,
    /// Larger than [`MAX_VIEWED_BYTES`].
    TooLarge {
        /// Its size.
        bytes: u64,
    },
    /// It holds binary data.
    NotText,
    /// It could not be read.
    Failed {
        /// What went wrong, in words for the user.
        reason: String,
    },
}
