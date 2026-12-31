//! Commands of the recipe that Dovetail runs beside the sessions: a slice's preview (ADR 0026) and
//! `try` (ADR 0040). Each runs in a process group of its own, inside a capped scope when caps are
//! on, and its last lines are kept to say why it ended.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use dovetail_api::visual::design::OUTPUT_LINES;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::memory::Scopes;

/// The last lines a command printed.
#[derive(Clone, Default)]
pub(crate) struct Tail(Arc<Mutex<VecDeque<String>>>);

impl Tail {
    /// `why`, then the lines.
    pub(crate) fn after(&self, why: String) -> String {
        let lines = self
            .0
            .lock()
            .map(|t| t.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default();
        if lines.is_empty() {
            why
        } else {
            format!("{why}\n{lines}")
        }
    }

    async fn read(self, from: impl AsyncRead + Unpin) {
        let mut lines = BufReader::new(from).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            // A poisoned lock means another reader panicked; the tail is only for the user to read.
            if let Ok(mut tail) = self.0.lock() {
                if tail.len() == OUTPUT_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }
    }
}

/// What it takes to end a command and everything it started.
#[derive(Debug, Default)]
pub(crate) struct Handle {
    /// The process, which leads its own process group.
    pid: Option<u32>,
    /// The capped scope's unit, when it runs in one.
    unit: Option<String>,
}

/// Starts `command` in `folder`. `unit`: the scope it gets when caps are on, with `cap_bytes`.
pub(crate) fn start(
    scopes: &Scopes,
    unit: String,
    cap_bytes: u64,
    command: &str,
    folder: &Path,
    env: BTreeMap<String, String>,
) -> std::io::Result<(tokio::process::Child, Handle, Tail)> {
    let scope = scopes.scope(&unit, cap_bytes);
    let mut cmd = match &scope {
        Some(scope) => {
            if let Some(cgroup) = scopes.cgroup(&unit) {
                crate::memory::clear_stale_scope(&cgroup, &unit);
            }
            let mut c = tokio::process::Command::new("systemd-run");
            c.args(scope.args())
                .arg("sh")
                .arg("-c")
                .arg(scope.escape(command));
            c
        }
        None => {
            let mut c = tokio::process::Command::new("sh");
            c.arg("-c").arg(command);
            c
        }
    };
    dovetail_platform::window::keep_from(cmd.as_std_mut());
    cmd.current_dir(folder)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let tail = Tail::default();
    if let Some(out) = child.stdout.take() {
        tokio::spawn(tail.clone().read(out));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(tail.clone().read(err));
    }
    let handle = Handle {
        pid: child.id(),
        unit: scope.map(|_| unit),
    };
    Ok((child, handle, tail))
}

impl Handle {
    pub(crate) fn is_capped(&self) -> bool {
        self.unit.is_some()
    }

    /// Ends the process group. Once: its number may be another's after that.
    pub(crate) fn kill_group(&mut self) {
        let Some(pid) = self.pid.take() else { return };
        // `kill -KILL -- -PID` signals the whole group; the command leads its own (unsafe is
        // forbidden here, so the `kill` program does it).
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// Ends the process group and its scope.
    pub(crate) fn kill(mut self) {
        self.kill_group();
        if let Some(unit) = self.unit.take() {
            // Best effort: the group kill already ended what ran; this clears a scope kept alive
            // by a process that left the group.
            std::thread::spawn(move || {
                for args in crate::memory::clear_scope_commands(&unit) {
                    let _ = std::process::Command::new("systemctl")
                        .args(&args)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            });
        }
    }
}
