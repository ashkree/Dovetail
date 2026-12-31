//! Reads `/proc`.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::{CommandLines, ProcError, Process};

const PROC_ROOT: &str = "/proc";

/// What `/proc` adds to the path of an executable that was replaced or deleted.
const DELETED: &[u8] = b" (deleted)";

/// `ESRCH`: the process ended while its files were being read.
const ESRCH: i32 = 3;

fn file(pid: u32, name: &str) -> PathBuf {
    Path::new(PROC_ROOT).join(pid.to_string()).join(name)
}

/// `Ok(None)` when the process is gone, an error when `read` failed for another reason.
fn unless_gone<T>(pid: u32, read: io::Result<T>) -> Result<Option<T>, ProcError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(ESRCH) => {
            // Without a mounted `/proc` every process looks gone.
            if Path::new(PROC_ROOT).join("self").exists() {
                Ok(None)
            } else {
                Err(ProcError::List(io::Error::other("/proc is not mounted")))
            }
        }
        Err(source) => Err(ProcError::Unreadable { pid, source }),
    }
}

fn malformed(pid: u32, what: &str) -> ProcError {
    ProcError::Unreadable {
        pid,
        source: io::Error::other(format!("unreadable {what}")),
    }
}

/// Every pid in `/proc`.
fn pids() -> Result<Vec<u32>, ProcError> {
    let mut pids = Vec::new();
    for entry in std::fs::read_dir(PROC_ROOT).map_err(ProcError::List)? {
        let name = entry.map_err(ProcError::List)?.file_name();
        if let Some(pid) = name.to_str().and_then(|n| n.parse().ok()) {
            pids.push(pid);
        }
    }
    Ok(pids)
}

/// What Dovetail needs from a `/proc/<pid>/stat` line.
#[derive(Debug, PartialEq, Eq)]
struct Stat {
    state: char,
    start_ticks: u64,
}

/// Fields 3 and 22 of a stat line. They are counted from the last `)`, as the command name may
/// hold spaces and parentheses.
fn parse_stat(line: &str) -> Option<Stat> {
    let (_, rest) = line.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(Stat {
        state: fields.first()?.chars().next()?,
        start_ticks: fields.get(19)?.parse().ok()?,
    })
}

fn stat(pid: u32) -> Result<Option<Stat>, ProcError> {
    // Bytes, not a string: a command name need not be UTF-8.
    let Some(line) = unless_gone(pid, std::fs::read(file(pid, "stat")))? else {
        return Ok(None);
    };
    parse_stat(&String::from_utf8_lossy(&line))
        .map(Some)
        .ok_or_else(|| malformed(pid, "stat line"))
}

/// `PPid`: the parent, 0 for a process without one.
fn parse_parent(status: &str) -> Option<u32> {
    let line = status.lines().find_map(|l| l.strip_prefix("PPid:"))?;
    line.trim().parse().ok()
}

/// `VmRSS` in bytes; `None` for a process without memory of its own (a kernel thread, a zombie).
fn parse_vm_rss(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024)
}

fn split_args(cmdline: &[u8]) -> Vec<OsString> {
    let args = cmdline.strip_suffix(b"\0").unwrap_or(cmdline);
    if args.is_empty() {
        return Vec::new();
    }
    args.split(|b| *b == 0)
        .map(|arg| OsString::from_vec(arg.to_vec()))
        .collect()
}

/// The path without the mark `/proc` adds once the file is gone.
fn without_deleted_mark(link: PathBuf) -> PathBuf {
    match link.as_os_str().as_bytes().strip_suffix(DELETED) {
        Some(path) if !link.exists() => OsString::from_vec(path.to_vec()).into(),
        _ => link,
    }
}

/// The machine's memory in bytes.
pub(super) fn total_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024)
}

pub(super) fn is_alive(pid: u32) -> Result<bool, ProcError> {
    Ok(unless_gone(pid, std::fs::metadata(file(pid, "")))?.is_some())
}

pub(super) fn start_time(pid: u32) -> Result<Option<u64>, ProcError> {
    Ok(stat(pid)?
        .filter(|s| !matches!(s.state, 'Z' | 'X'))
        .map(|s| s.start_ticks))
}

pub(super) fn executable(pid: u32) -> Result<Option<PathBuf>, ProcError> {
    let link = unless_gone(pid, std::fs::read_link(file(pid, "exe")))?;
    Ok(link.map(without_deleted_mark))
}

pub(super) fn command_line(pid: u32) -> Result<Option<Vec<OsString>>, ProcError> {
    let bytes = unless_gone(pid, std::fs::read(file(pid, "cmdline")))?;
    Ok(bytes.map(|b| split_args(&b)))
}

pub(super) fn resident_bytes(pid: u32) -> Result<Option<u64>, ProcError> {
    let status = unless_gone(pid, std::fs::read(file(pid, "status")))?;
    Ok(status.map(|s| parse_vm_rss(&String::from_utf8_lossy(&s)).unwrap_or(0)))
}

pub(super) fn table() -> Result<Vec<Process>, ProcError> {
    Ok(pids()?
        .into_iter()
        .filter_map(|pid| {
            // `status` holds both facts, so one read per process is enough.
            let status = std::fs::read(file(pid, "status")).ok()?;
            let status = String::from_utf8_lossy(&status);
            Some(Process {
                pid,
                parent: parse_parent(&status)?,
                resident_bytes: Some(parse_vm_rss(&status).unwrap_or(0)),
            })
        })
        .collect())
}

pub(super) fn executables() -> Result<Vec<(u32, PathBuf)>, ProcError> {
    Ok(pids()?
        .into_iter()
        .filter_map(|pid| Some((pid, executable(pid).ok()??)))
        .collect())
}

pub(super) fn command_lines() -> Result<CommandLines, ProcError> {
    let mut lines = CommandLines::default();
    for pid in pids()? {
        sort_in(&mut lines, pid, command_line(pid));
    }
    Ok(lines)
}

/// Adds one process's answer to `lines`.
fn sort_in(lines: &mut CommandLines, pid: u32, answer: Result<Option<Vec<OsString>>, ProcError>) {
    match answer {
        Ok(Some(args)) if !args.is_empty() => lines.known.push((pid, args)),
        // Gone since it was listed, or a process without a command line.
        Ok(_) => {}
        // Another user's: `/proc` mounted with `hidepid=1` lists those but refuses to read them.
        Err(ProcError::Unreadable { source, .. })
            if source.kind() == io::ErrorKind::PermissionDenied => {}
        Err(_) => lines.unreadable.push(pid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_fields_are_counted_from_the_last_parenthesis() {
        let line = "42 (a (b) c) S 7 42 42 0 -1 4194304 1 0 0 0 1 2 0 0 20 0 1 0 98765 1 1";
        assert_eq!(
            parse_stat(line),
            Some(Stat {
                state: 'S',
                start_ticks: 98765
            })
        );
        assert_eq!(parse_stat("42 (cut"), None);
        assert_eq!(parse_stat("42 (cut) S 7"), None);
    }

    #[test]
    fn status_gives_the_parent_and_resident_bytes() {
        let status = "Name:\tx\nPPid:\t7\nVmRSS:\t    2048 kB\n";
        assert_eq!(parse_parent(status), Some(7));
        assert_eq!(parse_vm_rss(status), Some(2048 * 1024));
        assert_eq!(parse_vm_rss("Name:\tkthreadd\n"), None);
    }

    #[test]
    fn arguments_keep_empty_ones_but_not_the_last_separator() {
        assert_eq!(split_args(b"a\0\0b\0"), ["a", "", "b"]);
        assert!(split_args(b"").is_empty());
    }

    #[test]
    fn a_replaced_executable_keeps_its_path() {
        let gone = PathBuf::from("/nonexistent/dovetail (deleted)");
        assert_eq!(
            without_deleted_mark(gone),
            Path::new("/nonexistent/dovetail")
        );
        // A file really named that way.
        let dir = tempfile::tempdir().expect("tempdir");
        let odd = dir.path().join("x (deleted)");
        std::fs::write(&odd, "").expect("write");
        assert_eq!(without_deleted_mark(odd.clone()), odd);
    }

    #[test]
    fn only_a_missing_process_counts_as_gone() {
        let missing: io::Result<()> = Err(io::ErrorKind::NotFound.into());
        assert!(matches!(unless_gone(1, missing), Ok(None)));
        let ended: io::Result<()> = Err(io::Error::from_raw_os_error(ESRCH));
        assert!(matches!(unless_gone(1, ended), Ok(None)));
        let denied: io::Result<()> = Err(io::ErrorKind::PermissionDenied.into());
        assert!(matches!(
            unless_gone(1, denied),
            Err(ProcError::Unreadable { pid: 1, .. })
        ));
    }

    #[test]
    fn a_refused_command_line_is_another_users_and_not_unreadable() {
        let failed = |pid, kind: io::ErrorKind| {
            Err(ProcError::Unreadable {
                pid,
                source: kind.into(),
            })
        };
        let mut lines = CommandLines::default();
        sort_in(&mut lines, 1, failed(1, io::ErrorKind::PermissionDenied));
        sort_in(&mut lines, 2, failed(2, io::ErrorKind::Other));
        sort_in(&mut lines, 3, Ok(None));
        sort_in(&mut lines, 4, Ok(Some(vec!["claude".into()])));
        assert_eq!(lines.unreadable, [2]);
        assert_eq!(lines.known, [(4, vec!["claude".into()])]);
    }
}
