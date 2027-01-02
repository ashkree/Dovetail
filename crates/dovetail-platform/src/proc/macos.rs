//! Asks `sysinfo`, and `kill(pid, 0)` for whether a process exists.
//!
//! `sysinfo` hides failures: a process it cannot read is left out, and a fact it cannot read is
//! zero or empty. So each of those is checked here before it counts as an answer.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use rustix::process::{Pid as RawPid, getuid, test_kill_process};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::{CommandLines, ProcError, Process};

fn unreadable(pid: u32, what: &str) -> ProcError {
    ProcError::Unreadable {
        pid,
        source: io::Error::other(format!("macOS does not say {what}")),
    }
}

/// The processes in `which`, with the facts in `kind`.
fn read(which: ProcessesToUpdate<'_>, kind: ProcessRefreshKind) -> Result<System, ProcError> {
    let mut system = System::new().map_err(|e| ProcError::List(io::Error::other(e.to_string())))?;
    system.refresh_processes_specifics(which, true, kind);
    Ok(system)
}

fn read_all(kind: ProcessRefreshKind) -> Result<System, ProcError> {
    let system = read(ProcessesToUpdate::All, kind)?;
    // This process at least is always there.
    if system.processes().is_empty() {
        return Err(ProcError::List(io::Error::other("macOS listed none")));
    }
    Ok(system)
}

/// One fact about `pid`. `fact` returns `None` when `sysinfo` has no answer for a process it
/// lists; `what` names the fact.
fn ask<T>(
    pid: u32,
    kind: ProcessRefreshKind,
    what: &str,
    fact: impl FnOnce(&sysinfo::Process) -> Option<T>,
) -> Result<Option<T>, ProcError> {
    let key = Pid::from_u32(pid);
    let system = read(ProcessesToUpdate::Some(&[key]), kind)?;
    if let Some(value) = system.process(key).and_then(fact) {
        return Ok(Some(value));
    }
    // Not listed or not readable: gone only if the kernel says so.
    if is_alive(pid)? {
        Err(unreadable(pid, what))
    } else {
        Ok(None)
    }
}

fn exe_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::Always)
        .with_cwd(UpdateKind::Always)
}

/// The executable with symlinks resolved. macOS keeps the path as it was started: through a
/// symlink (`dvtl`), or relative to the folder it was started in.
fn exe_of(process: &sysinfo::Process) -> Option<PathBuf> {
    let started = process.exe().filter(|p| !p.as_os_str().is_empty())?;
    let path = if started.is_absolute() {
        started.to_owned()
    } else {
        process.cwd()?.join(started)
    };
    Some(resolve(&path))
}

/// `path` with symlinks resolved; if the file is gone, only its folder is.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    match (path.parent().map(Path::canonicalize), path.file_name()) {
        (Some(Ok(dir)), Some(name)) => dir.join(name),
        _ => path.to_owned(),
    }
}

fn cmd_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always)
}

fn args_of(process: &sysinfo::Process) -> Option<Vec<OsString>> {
    Some(process.cmd().to_vec()).filter(|args| !args.is_empty())
}

fn memory_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().with_memory()
}

fn memory_of(process: &sysinfo::Process) -> Option<u64> {
    Some(process.memory()).filter(|bytes| *bytes > 0)
}

/// The machine's memory in bytes.
pub(super) fn total_memory() -> Option<u64> {
    let mut system = System::new().ok()?;
    system.refresh_memory();
    Some(system.total_memory()).filter(|bytes| *bytes > 0)
}

pub(super) fn is_alive(pid: u32) -> Result<bool, ProcError> {
    let Some(raw) = i32::try_from(pid).ok().and_then(RawPid::from_raw) else {
        return Ok(false);
    };
    match test_kill_process(raw) {
        // Another user's process exists too.
        Ok(()) | Err(rustix::io::Errno::PERM) => Ok(true),
        Err(rustix::io::Errno::SRCH) => Ok(false),
        Err(e) => Err(ProcError::Unreadable {
            pid,
            source: e.into(),
        }),
    }
}

pub(super) fn start_time(pid: u32) -> Result<Option<u64>, ProcError> {
    ask(pid, ProcessRefreshKind::nothing(), "when it started", |p| {
        Some(p.start_time()).filter(|t| *t > 0)
    })
}

pub(super) fn executable(pid: u32) -> Result<Option<PathBuf>, ProcError> {
    ask(pid, exe_kind(), "what it runs", exe_of)
}

pub(super) fn command_line(pid: u32) -> Result<Option<Vec<OsString>>, ProcError> {
    ask(pid, cmd_kind(), "its command line", args_of)
}

pub(super) fn resident_bytes(pid: u32) -> Result<Option<u64>, ProcError> {
    ask(pid, memory_kind(), "its memory", memory_of)
}

pub(super) fn table() -> Result<Vec<Process>, ProcError> {
    let system = read_all(memory_kind())?;
    Ok(system
        .processes()
        .iter()
        .map(|(pid, p)| Process {
            pid: pid.as_u32(),
            parent: p.parent().map_or(0, Pid::as_u32),
            resident_bytes: memory_of(p),
        })
        .collect())
}

pub(super) fn executables() -> Result<Vec<(u32, PathBuf)>, ProcError> {
    let system = read_all(exe_kind())?;
    Ok(system
        .processes()
        .iter()
        .filter_map(|(pid, p)| Some((pid.as_u32(), exe_of(p)?)))
        .collect())
}

pub(super) fn command_lines() -> Result<CommandLines, ProcError> {
    let system = read_all(cmd_kind())?;
    let me = getuid().as_raw();
    let mut lines = CommandLines::default();
    for (pid, process) in system.processes() {
        match args_of(process) {
            Some(args) => lines.known.push((pid.as_u32(), args)),
            // macOS hides other users' command lines, so only this user's are missed.
            None if process.effective_user_id().is_none_or(|uid| **uid == me) => {
                lines.unreadable.push(pid.as_u32());
            }
            None => {}
        }
    }
    Ok(lines)
}
