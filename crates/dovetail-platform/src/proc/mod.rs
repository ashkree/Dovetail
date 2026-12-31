//! Facts about running processes: from `/proc` on Linux, through `sysinfo` on macOS.
//!
//! Questions about one process answer `Ok(None)` (or `Ok(false)`) only when it is certain that
//! the process is not running. Anything that could not be read is an error, never "not running":
//! the take-over check releases a session only when its native `claude` has really ended.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as os;

/// Why nothing can be said about processes.
#[derive(Debug, thiserror::Error)]
pub enum ProcError {
    /// The process may be running, but this fact about it could not be read.
    #[error("could not read process {pid}: {source}")]
    Unreadable {
        /// The process.
        pid: u32,
        /// Why.
        source: io::Error,
    },
    /// The processes could not be listed.
    #[error("could not list processes: {0}")]
    List(io::Error),
}

/// One process in a [`table`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Process {
    /// Its pid.
    pub pid: u32,
    /// Its parent's pid, or 0 when it has none.
    pub parent: u32,
    /// Its resident memory in bytes (0 for a kernel thread or a zombie), or `None` if it could
    /// not be read, as for other users' processes on macOS.
    pub resident_bytes: Option<u64>,
}

/// The command lines of all processes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandLines {
    /// Each process with its arguments, the program first. Kernel threads and zombies, which
    /// have no command line, are left out.
    pub known: Vec<(u32, Vec<OsString>)>,
    /// Processes of this user whose command line could not be read. While there are any, a
    /// process missing from `known` may still be running.
    pub unreadable: Vec<u32>,
}

/// This machine's memory in whole gigabytes, rounded up: a part of what is built in is never
/// reported. `None` when it cannot be read.
pub fn total_memory_gb() -> Option<u64> {
    static TOTAL: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *TOTAL.get_or_init(|| Some(os::total_memory()?.div_ceil(1 << 30)))
}

/// Whether a process `pid` exists. One that ended but was not yet reaped still exists.
pub fn is_alive(pid: u32) -> Result<bool, ProcError> {
    os::is_alive(pid)
}

/// When process `pid` started, or `None` if it is not running (or is a zombie). Only for telling
/// a process from a later one with the same pid: the number is clock ticks since boot on Linux
/// and seconds since 1970 on macOS.
pub fn start_time(pid: u32) -> Result<Option<u64>, ProcError> {
    os::start_time(pid)
}

/// The executable process `pid` runs, with symlinks resolved, or `None` if it is not running. If
/// the file was replaced or deleted since, this is the path it had.
pub fn executable(pid: u32) -> Result<Option<PathBuf>, ProcError> {
    os::executable(pid)
}

/// The arguments of process `pid`, the program first, or `None` if it is not running. Empty for
/// a kernel thread or a zombie on Linux.
pub fn command_line(pid: u32) -> Result<Option<Vec<OsString>>, ProcError> {
    os::command_line(pid)
}

/// The resident memory of process `pid` in bytes, or `None` if it is not running.
pub fn resident_bytes(pid: u32) -> Result<Option<u64>, ProcError> {
    os::resident_bytes(pid)
}

/// Every process with its parent and memory, from one pass over the process table.
pub fn table() -> Result<Vec<Process>, ProcError> {
    os::table()
}

/// Every process whose executable can be read, as in [`executable`]. Other users' processes are
/// mostly missing.
pub fn executables() -> Result<Vec<(u32, PathBuf)>, ProcError> {
    os::executables()
}

/// The command line of every process.
pub fn command_lines() -> Result<CommandLines, ProcError> {
    os::command_lines()
}
