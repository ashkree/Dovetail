//! A worktree's changes since its branch began, in a form a screen can draw without parsing a
//! diff: the answer to [`super::WorktreeCommand::LoadChanges`].
//!
//! Paths and lines are the repo's own bytes read as UTF-8 (anything else is replaced), and may
//! hold any character: a screen shows them as text, never as markup.

use serde::{Deserialize, Serialize};

/// Most files listed; the rest are only counted ([`WorktreeDiff::files_omitted`]).
pub const MAX_CHANGED_FILES: usize = 500;
/// Most untracked files read; git takes quadratically longer with more. The rest are only
/// counted ([`WorktreeDiff::files_omitted`]).
pub const MAX_UNTRACKED_FILES: usize = 2000;
/// Most lines sent for one file, context lines included.
pub const MAX_FILE_LINES: usize = 1000;
/// Most lines sent for all files together.
pub const MAX_TOTAL_LINES: usize = 5000;
/// Most bytes of one line; a longer one is cut ([`DiffLine::cut`]).
pub const MAX_LINE_BYTES: usize = 1000;
/// Most bytes of line text for all files together, so that the answer always fits what may
/// wait for a joined screen.
pub const MAX_TOTAL_BYTES: usize = 1024 * 1024;
/// A file this big or bigger is listed without its lines ([`FileContent::TooLarge`]).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// What a worktree holds that the point its branch began does not: committed, uncommitted
/// and untracked files, without the ignored ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeDiff {
    /// The branch compared with ([`super::WorktreeInfo::base`]); the changes are those since
    /// the merge base with it and with its `origin` branch.
    pub base: String,
    /// The changed files, in git's order, at most [`MAX_CHANGED_FILES`].
    pub files: Vec<FileChange>,
    /// How many more files changed than are listed. Untracked files past
    /// [`MAX_UNTRACKED_FILES`] are only counted here.
    pub files_omitted: u32,
    /// Lines added in all changed files, listed or not, without the untracked files past the
    /// limit. Binary and too large files count none.
    pub added: u32,
    /// Lines removed, counted as `added` is.
    pub removed: u32,
}

/// Why a worker's changes could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangesError {
    /// The agent has no worktree, or its folder is gone.
    NoWorktree,
    /// Git or a file could not be read.
    Failed {
        /// What went wrong, in words for the user.
        reason: String,
    },
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// Its path, relative to the worktree (the old one for a deleted file).
    pub path: String,
    /// Where it was before, for a renamed file.
    pub old_path: Option<String>,
    /// What happened to it.
    pub kind: ChangeKind,
    /// Lines added; 0 for a file without lines.
    pub added: u32,
    /// Lines removed; 0 for a file without lines.
    pub removed: u32,
    /// Its changed lines, or why there are none.
    pub content: FileContent,
}

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// New, tracked or not.
    Added,
    /// Changed, in content or mode. A file with merge conflicts shows its conflict markers.
    Modified,
    /// Gone.
    Deleted,
    /// Moved, and perhaps changed too.
    Renamed,
    /// Turned into another kind of file, such as a symlink.
    TypeChanged,
}

/// The lines of one changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileContent {
    /// The changed stretches; empty when only the name or mode changed, or the file is empty.
    Lines {
        /// In file order.
        hunks: Vec<Hunk>,
        /// Lines were left out after these, by [`MAX_FILE_LINES`] or a total limit.
        cut: bool,
    },
    /// Not text. A file that was [`MAX_FILE_BYTES`] or more and is now smaller or gone reads
    /// as this too.
    Binary,
    /// [`MAX_FILE_BYTES`] or more.
    TooLarge,
    /// The total limits were used up by the files before this one.
    Omitted,
}

/// A stretch of changed lines with the lines around them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// Line number of its first line in the old file, from 1 (0 when there is none).
    pub old_start: u32,
    /// The same in the new file.
    pub new_start: u32,
    /// The lines. Each takes the next number of the file or files it is in.
    pub lines: Vec<DiffLine>,
}

/// One line of a hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Which file it is in.
    pub kind: LineKind,
    /// Its text, without the line ending.
    pub text: String,
    /// The text stops at [`MAX_LINE_BYTES`].
    pub cut: bool,
}

/// Which side of a change a line is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    /// In both files.
    Context,
    /// Only in the new one.
    Added,
    /// Only in the old one.
    Removed,
}
