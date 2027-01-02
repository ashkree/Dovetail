//! `dovetail heavy -- <command>`: a check that needs much memory or time waits for its turn on the
//! machine and runs under a limit of its own (ADR 0040, `docs/research/checks-and-limits.md`).
//!
//! The turn is a lock on one file, for every project. The command gets that file, which is at its
//! end and so reads as empty, as its input: when `dovetail heavy` is killed while the command goes
//! on, the command still holds the turn. When it ends in the ordinary way the turn is given back
//! at once, whatever it left running.
//!
//! A check does not outlive the session that runs it: [`stop_those_of`].

use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use dovetail_tools::env;

use crate::config::Config;
use crate::memory::{self, Scopes};
use crate::paths::Paths;

/// How often the command is looked at.
const LOOK: Duration = Duration::from_millis(100);

/// Why a heavy check could not run.
#[derive(Debug, thiserror::Error)]
pub enum HeavyError {
    /// The file with the turn.
    #[error("could not use the lock {path}")]
    Lock {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The command did not start.
    #[error("could not start {command}")]
    Start {
        /// The program.
        command: String,
        /// The cause.
        source: std::io::Error,
    },
    /// Dovetail's own work around the command failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// What a session is told through its environment, so that a check in it takes its turn with
/// those of the app that runs it, whatever folders the project's recipe points a dev build at.
pub(crate) fn session_env(paths: &Paths, config: &Config, session: &str) -> [(String, String); 3] {
    let lock = paths.heavy_lock().to_string_lossy().into_owned();
    [
        (env::HEAVY_LOCK.into(), lock),
        (env::HEAVY_GB.into(), config.limits().heavy_gb.to_string()),
        (env::HEAVY_OWNER.into(), session.to_owned()),
    ]
}

/// Ends the heavy checks of a session that has ended, also one that waits for its turn: each has a
/// memory scope of its own, so nothing else reaches it, and the code copy may be another's next.
/// They are found by their environment in `/proc`; without one, as on a Mac, they run to their end.
pub(crate) fn stop_those_of(session: &str) {
    use rustix::process::{Pid, Signal, kill_process};
    // Again while there are any: a process may have started another one meanwhile.
    for _ in 0..5 {
        let found = processes_of(Path::new("/proc"), session);
        if found.is_empty() {
            return;
        }
        for pid in found.into_iter().filter_map(Pid::from_raw) {
            // One that has just ended is fine.
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

/// The processes of a session's heavy checks: `dovetail heavy` itself, and what it runs.
fn processes_of(proc: &Path, session: &str) -> Vec<i32> {
    let owner = format!("{}={session}", env::HEAVY_OWNER);
    let run = format!("{}={session}", env::HEAVY_RUN);
    let has = |file: PathBuf, text: &str| {
        let all = std::fs::read(file).unwrap_or_default();
        all.split(|b| *b == 0).any(|part| part == text.as_bytes())
    };
    let entries = std::fs::read_dir(proc).into_iter().flatten().flatten();
    entries
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path())))
        .filter(|(_, dir)| {
            let environ = dir.join("environ");
            has(environ.clone(), &run)
                || has(environ, &owner) && {
                    let words = std::fs::read(dir.join("cmdline")).unwrap_or_default();
                    words.split(|b| *b == 0).nth(1) == Some(b"heavy".as_slice())
                }
        })
        .map(|(pid, _)| pid)
        .collect()
}

/// What a worker is told about the heavy checks of its repo. `exe`: this `dovetail`.
pub(crate) fn about(heavy: &[String], exe: &Path) -> Option<String> {
    let commands = heavy.iter().map(|c| c.trim()).filter(|c| !c.is_empty());
    let program = program(exe);
    let lines: Vec<String> = commands
        .map(|c| format!("- `{program} heavy -- {}`", as_words(c)))
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "# Heavy checks\n\nThese need much memory or time. Run each exactly as written here, \
             once, when your work is done, and not after every edit. One runs at a time on this \
             machine, so yours may wait for its turn, and then take long: run it in the \
             background, or with the longest time limit you can give it, and wait for its result. \
             Everything else, such as formatting, simple lint rules and the tests of what you \
             changed, you run as it is.\n\n{}\n",
            lines.join("\n")
        )
    })
}

/// `dovetail` where a shell finds this binary by that name, otherwise its path.
fn program(exe: &Path) -> String {
    let same = |a: &Path| a.canonicalize().ok() == exe.canonicalize().ok();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|dir| dir.join("dovetail"))
        .find(|p| p.is_file());
    match found {
        Some(found) if same(&found) => "dovetail".to_owned(),
        _ => crate::session::launch::shell_quote(&exe.to_string_lossy()),
    }
}

/// A command as it stands after `--`: as it is when it is only words, otherwise through a shell,
/// so that none of it runs outside the turn.
fn as_words(command: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || " _-./:@,+%".contains(c);
    if command.chars().all(plain) {
        command.to_owned()
    } else {
        format!("sh -c {}", crate::session::launch::shell_quote(command))
    }
}

/// Waits for its turn, runs `command` and returns its exit code. What the user or the agent should
/// know goes to standard error.
pub fn run(command: &[OsString]) -> Result<i32, HeavyError> {
    let Some((program, args)) = command.split_first() else {
        return Ok(0);
    };
    let (lock, cap_gb) = turn_and_cap();
    let what = command
        .iter()
        .map(|w| w.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let turn = take_turn(&lock, &what)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let scopes = runtime.block_on(memory::probe());
    let unit = format!("dovetail-heavy-{}", std::process::id());
    let mut cmd = match scopes.scope(&unit, memory::cap_bytes(cap_gb)) {
        Some(scope) => {
            let mut cmd = Command::new("systemd-run");
            cmd.args(scope.args());
            cmd.args(command.iter().map(|w| scope.escape(&w.to_string_lossy())));
            cmd
        }
        None => {
            if let Scopes::Unavailable(why) = &scopes {
                eprintln!("dovetail heavy: no memory limit: {why}");
            }
            let mut cmd = Command::new(program);
            cmd.args(args);
            cmd
        }
    };
    if let Some(owner) = std::env::var_os(env::HEAVY_OWNER) {
        cmd.env(env::HEAVY_RUN, owner);
    }
    let mut child = cmd
        .stdin(Stdio::from(turn.try_clone()?))
        .spawn()
        .map_err(|source| HeavyError::Start {
            command: program.to_string_lossy().into_owned(),
            source,
        })?;
    let cgroup = scopes.cgroup(&unit);
    let mut killed = 0;
    let status = loop {
        // Its count is gone with the scope.
        if let Some(seen) = cgroup.as_deref().and_then(memory::read_oom_kills) {
            killed = seen;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(LOOK);
    };
    // On every copy of the file: one that something in the background still has too.
    if let Err(e) = turn.unlock() {
        eprintln!("dovetail heavy: giving the turn back: {e}");
    }
    if let Some(why) = stopped_by_limit(status, killed, cgroup.is_some(), cap_gb) {
        eprintln!("dovetail heavy: {why}");
    }
    Ok(code(status))
}

/// The lock and the limit: those of the app whose session this is, otherwise this user's own.
fn turn_and_cap() -> (PathBuf, u32) {
    let given = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let paths = Paths::from_env();
    let lock = given(env::HEAVY_LOCK).map_or_else(|| paths.heavy_lock(), PathBuf::from);
    let cap = given(env::HEAVY_GB).and_then(|v| v.to_str()?.parse().ok());
    let cap = cap.filter(|gb| *gb > 0).unwrap_or_else(|| {
        let config = Config::load(&paths).unwrap_or_else(|e| {
            eprintln!("dovetail heavy: {e}; the memory limit is what fits this machine");
            Config::default()
        });
        config.limits().heavy_gb
    });
    (lock, cap)
}

/// Waits until no other heavy check runs. The turn lasts until the file is unlocked, or nobody
/// has it open any more.
fn take_turn(path: &Path, what: &str) -> Result<File, HeavyError> {
    let failed = |source| HeavyError::Lock {
        path: path.to_owned(),
        source,
    };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(failed)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            // Who has the turn wrote down what it runs.
            let other = std::fs::read_to_string(path).unwrap_or_default();
            let other = match other.trim() {
                "" => String::new(),
                other => format!(" ({other})"),
            };
            eprintln!("dovetail heavy: waiting for its turn; another heavy check runs{other}");
            file.lock().map_err(failed)?;
            eprintln!("dovetail heavy: its turn now");
        }
        Err(TryLockError::Error(source)) => return Err(failed(source)),
    }
    file.set_len(0).map_err(failed)?;
    file.seek(SeekFrom::Start(0)).map_err(failed)?;
    file.write_all(what.as_bytes()).map_err(failed)?;
    Ok(file)
}

/// What to say when the limit ended the command, or something in it.
fn stopped_by_limit(status: ExitStatus, killed: u64, capped: bool, cap_gb: u32) -> Option<String> {
    let advice = "A check that needs more cannot run here as it is: run it in parts, or leave it \
                  to the project's CI, and say so in your page. The limit is `[memory] heavy_gb` \
                  in config.toml.";
    if status.success() || !capped {
        return None;
    }
    if killed > 0 {
        return Some(format!(
            "it wanted more than the {cap_gb} GB a heavy check may use and was stopped. {advice}"
        ));
    }
    let sigkill = memory::SIGKILL;
    let gone = status.signal() == Some(sigkill) || status.code() == Some(128 + sigkill);
    gone.then(|| {
        format!(
            "it was killed, most likely because it wanted more than the {cap_gb} GB a heavy check \
             may use. {advice}"
        )
    })
}

/// The exit code a shell would give.
fn code(status: ExitStatus) -> i32 {
    let signal = status.signal().map(|s| 128 + s);
    status.code().or(signal).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heavy_check_waits_until_the_one_before_it_gives_its_turn_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run").join("heavy.lock");
        let first = take_turn(&path, "npm run typecheck").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "npm run typecheck");

        // Its command has the same file: it keeps the turn when `first` is gone, and reads nothing.
        let mut left = Command::new("sh")
            .args(["-c", "cat; exec sleep 60"])
            .stdin(Stdio::from(first.try_clone().unwrap()))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let other = File::open(&path).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));

        // The turn is given back also when something still has the file.
        first.unlock().unwrap();
        drop(other);
        let second = take_turn(&path, "ls").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ls");
        drop(second);
        left.kill().unwrap();
        let out = left.wait_with_output().unwrap();
        assert!(out.stdout.is_empty(), "{out:?}");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_checks_of_a_session_end_with_it_and_others_go_on() {
        let start = |key: &str, session: &str, script: &str, arg: &str| {
            Command::new("sh")
                .args(["-c", script, arg])
                .env(key, session)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        };
        // The background process holds the output open until it ends too.
        let forks = "sleep 60 & wait";
        let mut mine = start(env::HEAVY_RUN, "ended", forks, "x");
        let mut other = start(env::HEAVY_RUN, "goes-on", forks, "x");
        let mut shell = start(env::HEAVY_OWNER, "ended", "exec sleep 60", "x");
        while processes_of(Path::new("/proc"), "ended").len() < 2
            || processes_of(Path::new("/proc"), "goes-on").len() < 2
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop_those_of("ended");
        assert_eq!(mine.wait().unwrap().signal(), Some(9));
        let mut out = mine.stdout.take().unwrap();
        std::io::Read::read_to_end(&mut out, &mut Vec::new()).unwrap();
        // Only its heavy checks: what else a session started is not Dovetail's to end.
        assert!(shell.try_wait().unwrap().is_none());
        assert!(other.try_wait().unwrap().is_none());
        stop_those_of("goes-on");
        other.wait().unwrap();
        shell.kill().unwrap();
        shell.wait().unwrap();
    }

    #[test]
    fn a_command_with_more_than_words_goes_through_a_shell() {
        assert_eq!(as_words("npm run typecheck"), "npm run typecheck");
        assert_eq!(as_words("cd web && tsc"), "sh -c 'cd web && tsc'");
        assert_eq!(as_words("A=1 tsc"), "sh -c 'A=1 tsc'");
        assert_eq!(about(&[" ".into()], Path::new("/x/dovetail")), None);
        let about = about(&["cargo test".into()], Path::new("/x/dovetail")).unwrap();
        assert!(
            about.contains("- `'/x/dovetail' heavy -- cargo test`"),
            "{about}"
        );
    }

    #[test]
    fn what_the_limit_stopped_is_said() {
        let status = |raw| ExitStatus::from_raw(raw);
        let (fine, failed, killed) = (status(0), status(1 << 8), status(9));
        assert_eq!(stopped_by_limit(fine, 1, true, 8), None);
        assert_eq!(stopped_by_limit(failed, 0, true, 8), None);
        assert_eq!(stopped_by_limit(killed, 0, false, 8), None);
        assert!(
            stopped_by_limit(failed, 2, true, 8)
                .unwrap()
                .contains("more than the 8 GB")
        );
        assert!(
            stopped_by_limit(killed, 0, true, 8)
                .unwrap()
                .contains("most likely")
        );
        assert_eq!((code(fine), code(failed), code(killed)), (0, 1, 137));
    }
}
