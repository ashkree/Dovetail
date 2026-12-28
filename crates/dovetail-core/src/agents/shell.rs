//! Local shell commands run from the chat bar with the `!` prefix (task #44).
//!
//! Each command runs via `sh -c` in its own process group with stdin closed, a bounded timeout,
//! and a bounded output cap. Its output is shown as an [`dovetail_api::conversation::EntryKind::Shell`]
//! entry without waking the agent, and queued on the agent to be prepended to the next prompt.

use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

/// Maximum wall-clock time a `!` shell command may run before its process group is killed.
pub(crate) const SHELL_TIMEOUT_SECS: u64 = 30;
/// Timeout duration derived from [`SHELL_TIMEOUT_SECS`].
pub(crate) const SHELL_TIMEOUT: Duration = Duration::from_secs(SHELL_TIMEOUT_SECS);
/// Maximum captured output size in KiB before truncation.
pub(crate) const SHELL_MAX_OUTPUT_KIB: usize = 64;
/// Output cap in bytes derived from [`SHELL_MAX_OUTPUT_KIB`].
pub(crate) const SHELL_MAX_OUTPUT_BYTES: usize = SHELL_MAX_OUTPUT_KIB * 1024;

/// Completed result of a `!` shell command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellResult {
    pub(crate) command: String,
    pub(crate) cwd: PathBuf,
    pub(crate) output: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) signal: Option<i32>,
    pub(crate) timed_out: bool,
    pub(crate) truncated: bool,
    pub(crate) spawn_error: Option<String>,
    pub(crate) timeout: Duration,
    pub(crate) max_bytes: usize,
}

/// Placeholder text stored in the conversation while `command` is running.
pub(crate) fn running_entry_text(command: &str) -> String {
    format!("$ {}\n(running…)", single_line_command(command))
}

impl ShellResult {
    /// Formats the completed conversation entry text (`$ <cmd>`, output, and optional status badge).
    pub(crate) fn entry_text(&self) -> String {
        let head = format!("$ {}", single_line_command(&self.command));
        let body = self.output.trim_end_matches('\n');
        let mut badges = Vec::new();
        if let Some(err) = &self.spawn_error {
            badges.push(format!("failed to run: {err}"));
        } else if self.timed_out {
            badges.push(format!("timed out after {}", format_duration(self.timeout)));
        } else if let Some(code) = self.exit_code {
            if code != 0 {
                badges.push(format!("exit {code}"));
            }
        } else if let Some(sig) = self.signal {
            badges.push(format!("killed by signal {sig}"));
        }
        if self.truncated {
            badges.push(format!("truncated at {}", format_cap(self.max_bytes)));
        }
        if badges.is_empty() {
            if body.is_empty() {
                format!("{head}\n(no output)")
            } else {
                format!("{head}\n{body}")
            }
        } else {
            let badge = format!("[{}]", badges.join(" · "));
            if body.is_empty() {
                format!("{head}\n{badge}")
            } else {
                format!("{head}\n{body}\n{badge}")
            }
        }
    }

    /// Formats the result as an XML block for prepending to the agent's next prompt.
    pub(crate) fn prompt_xml(&self) -> String {
        let cwd = xml_escape_attr(&self.cwd.display().to_string());
        let exit = if self.spawn_error.is_some() {
            "error".to_owned()
        } else if self.timed_out {
            "timeout".to_owned()
        } else if let Some(code) = self.exit_code {
            code.to_string()
        } else if let Some(sig) = self.signal {
            format!("signal:{sig}")
        } else {
            "unknown".to_owned()
        };
        let truncated_attr = if self.truncated {
            " truncated=\"true\""
        } else {
            ""
        };
        let body = if let Some(err) = &self.spawn_error {
            format!("failed to run: {err}")
        } else {
            self.output.trim_end_matches('\n').to_owned()
        };
        if body.is_empty() {
            format!(
                "<shell_command cwd=\"{cwd}\" exit=\"{exit}\"{truncated_attr}>\n$ {}\n</shell_command>",
                self.command
            )
        } else {
            format!(
                "<shell_command cwd=\"{cwd}\" exit=\"{exit}\"{truncated_attr}>\n$ {}\n{body}\n</shell_command>",
                self.command
            )
        }
    }
}

/// Prepends `results` (as `<shell_command>` blocks) to `prompt_text` for the driver.
pub(crate) fn prepend_to_prompt(results: &[ShellResult], prompt_text: &str) -> String {
    let mut out = String::new();
    for result in results {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&result.prompt_xml());
    }
    if !prompt_text.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(prompt_text);
    }
    out
}

/// Runs `command` via `sh -c` in `cwd`, enforcing `timeout` and `max_bytes`.
pub(crate) async fn run(
    command: String,
    cwd: PathBuf,
    timeout: Duration,
    max_bytes: usize,
) -> ShellResult {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c")
        .arg(&command)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    for name in dovetail_platform::window::not_for_others() {
        cmd.env_remove(name);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return ShellResult {
                command,
                cwd,
                output: String::new(),
                exit_code: None,
                signal: None,
                timed_out: false,
                truncated: false,
                spawn_error: Some(err.to_string()),
                timeout,
                max_bytes,
            };
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut buf = Vec::new();
    let mut truncated = false;
    let outcome = tokio::time::timeout(timeout, async {
        let (status, ()) = tokio::join!(
            child.wait(),
            read_capped(stdout, stderr, &mut buf, &mut truncated, max_bytes),
        );
        status
    })
    .await;
    let (exit_code, signal, timed_out, spawn_error) = match outcome {
        Ok(Ok(status)) => (status.code(), status.signal(), false, None),
        Ok(Err(err)) => {
            kill_child_group(&mut child);
            let _ = child.wait().await;
            (None, None, false, Some(err.to_string()))
        }
        Err(_) => {
            kill_child_group(&mut child);
            // Always reap the child after killing its process group.
            let _ = child.wait().await;
            (None, None, true, None)
        }
    };
    let slice = if truncated {
        trim_incomplete_utf8(&buf)
    } else {
        &buf
    };
    let output = String::from_utf8_lossy(slice).into_owned();
    ShellResult {
        command,
        cwd,
        output,
        exit_code,
        signal,
        timed_out,
        truncated,
        spawn_error,
        timeout,
        max_bytes,
    }
}

/// Drains `stdout` and `stderr` concurrently into `buf` up to `cap` bytes, discarding excess
/// output so the child never blocks on a full pipe.
async fn read_capped(
    mut out: Option<tokio::process::ChildStdout>,
    mut err: Option<tokio::process::ChildStderr>,
    buf: &mut Vec<u8>,
    truncated: &mut bool,
    cap: usize,
) {
    let mut out_chunk = [0u8; 4096];
    let mut err_chunk = [0u8; 4096];
    while out.is_some() || err.is_some() {
        tokio::select! {
            res = read_opt(&mut out, &mut out_chunk) => match res {
                Ok(0) | Err(_) => out = None,
                Ok(n) => push_capped(buf, truncated, &out_chunk[..n], cap),
            },
            res = read_opt(&mut err, &mut err_chunk) => match res {
                Ok(0) | Err(_) => err = None,
                Ok(n) => push_capped(buf, truncated, &err_chunk[..n], cap),
            },
        }
    }
}

async fn read_opt<R: AsyncRead + Unpin>(
    reader: &mut Option<R>,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    match reader.as_mut() {
        Some(r) => r.read(buf).await,
        None => std::future::pending().await,
    }
}

fn push_capped(buf: &mut Vec<u8>, truncated: &mut bool, chunk: &[u8], cap: usize) {
    if buf.len() >= cap {
        if !chunk.is_empty() {
            *truncated = true;
        }
        return;
    }
    let remaining = cap - buf.len();
    if chunk.len() > remaining {
        buf.extend_from_slice(&chunk[..remaining]);
        *truncated = true;
    } else {
        buf.extend_from_slice(chunk);
    }
}

fn kill_child_group(child: &mut tokio::process::Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let killed_group = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
        .is_some_and(|pid| kill_process_group(pid, Signal::KILL).is_ok());
    if !killed_group {
        let _ = child.start_kill();
    }
}

/// Drops a trailing incomplete multi-byte UTF-8 sequence when output was cut mid-character.
fn trim_incomplete_utf8(bytes: &[u8]) -> &[u8] {
    let len = bytes.len();
    let start = len.saturating_sub(3);
    for i in (start..len).rev() {
        let b = bytes[i];
        if b & 0b1000_0000 == 0 {
            return &bytes[..=i];
        }
        if b & 0b1100_0000 != 0b1000_0000 {
            let expected = if b & 0b1110_0000 == 0b1100_0000 {
                2
            } else if b & 0b1111_0000 == 0b1110_0000 {
                3
            } else if b & 0b1111_1000 == 0b1111_0000 {
                4
            } else {
                return bytes;
            };
            return if len - i < expected {
                &bytes[..i]
            } else {
                bytes
            };
        }
    }
    bytes
}

fn single_line_command(command: &str) -> String {
    command.replace("\r\n", " ↵ ").replace('\n', " ↵ ")
}

fn format_duration(d: Duration) -> String {
    if d.as_secs() >= 1 && d.subsec_millis() == 0 {
        format!("{}s", d.as_secs())
    } else {
        format!("{}ms", d.as_millis())
    }
}

fn format_cap(bytes: usize) -> String {
    if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn xml_escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn captures_stdout_and_stderr_and_exit_zero() {
        let dir = tempfile::tempdir().expect("tempdir");
        let res = run(
            "echo hello-out; echo hello-err >&2".into(),
            dir.path().to_path_buf(),
            Duration::from_secs(5),
            SHELL_MAX_OUTPUT_BYTES,
        )
        .await;
        assert_eq!(res.exit_code, Some(0));
        assert!(!res.timed_out);
        assert!(!res.truncated);
        assert!(res.output.contains("hello-out"));
        assert!(res.output.contains("hello-err"));
        let text = res.entry_text();
        assert!(text.starts_with("$ echo hello-out; echo hello-err >&2\n"));
        assert!(!text.contains("[exit "));
    }

    #[tokio::test]
    async fn captures_nonzero_exit_code() {
        let dir = tempfile::tempdir().expect("tempdir");
        let res = run(
            "echo boom; exit 7".into(),
            dir.path().to_path_buf(),
            Duration::from_secs(5),
            SHELL_MAX_OUTPUT_BYTES,
        )
        .await;
        assert_eq!(res.exit_code, Some(7));
        assert!(!res.timed_out);
        assert_eq!(res.entry_text(), "$ echo boom; exit 7\nboom\n[exit 7]");
        let xml = res.prompt_xml();
        assert!(xml.contains("exit=\"7\""));
        assert!(xml.contains("$ echo boom; exit 7\nboom"));
    }

    #[tokio::test]
    async fn times_out_and_kills_process_group() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Spawn a child inside the shell that would outlive `sh` if only the shell were killed.
        let res = run(
            "echo starting; sleep 30".into(),
            dir.path().to_path_buf(),
            Duration::from_millis(150),
            SHELL_MAX_OUTPUT_BYTES,
        )
        .await;
        assert!(res.timed_out);
        assert!(res.output.contains("starting"));
        assert!(res.entry_text().contains("[timed out after 150ms]"));
        assert!(res.prompt_xml().contains("exit=\"timeout\""));
    }

    #[tokio::test]
    async fn truncates_output_at_cap_without_blocking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let res = run(
            "head -c 200000 /dev/zero | tr '\\0' 'a'".into(),
            dir.path().to_path_buf(),
            Duration::from_secs(5),
            1024,
        )
        .await;
        assert_eq!(res.exit_code, Some(0));
        assert!(res.truncated);
        assert_eq!(res.output.len(), 1024);
        assert!(res.entry_text().ends_with("\n[truncated at 1 KiB]"));
        assert!(res.prompt_xml().contains("truncated=\"true\""));
    }

    #[test]
    fn empty_output_with_exit_zero_shows_no_output() {
        let res = ShellResult {
            command: "true".into(),
            cwd: PathBuf::from("/tmp"),
            output: String::new(),
            exit_code: Some(0),
            signal: None,
            timed_out: false,
            truncated: false,
            spawn_error: None,
            timeout: SHELL_TIMEOUT,
            max_bytes: SHELL_MAX_OUTPUT_BYTES,
        };
        assert_eq!(res.entry_text(), "$ true\n(no output)");
        assert_eq!(
            res.prompt_xml(),
            "<shell_command cwd=\"/tmp\" exit=\"0\">\n$ true\n</shell_command>"
        );
    }

    #[test]
    fn prepend_to_prompt_joins_multiple_results_and_preserves_order() {
        let one = ShellResult {
            command: "pwd".into(),
            cwd: PathBuf::from("/repo"),
            output: "/repo\n".into(),
            exit_code: Some(0),
            signal: None,
            timed_out: false,
            truncated: false,
            spawn_error: None,
            timeout: SHELL_TIMEOUT,
            max_bytes: SHELL_MAX_OUTPUT_BYTES,
        };
        let two = ShellResult {
            command: "false".into(),
            cwd: PathBuf::from("/repo"),
            output: String::new(),
            exit_code: Some(1),
            signal: None,
            timed_out: false,
            truncated: false,
            spawn_error: None,
            timeout: SHELL_TIMEOUT,
            max_bytes: SHELL_MAX_OUTPUT_BYTES,
        };
        let combined = prepend_to_prompt(&[one, two], "what happened?");
        assert_eq!(
            combined,
            "<shell_command cwd=\"/repo\" exit=\"0\">\n$ pwd\n/repo\n</shell_command>\n\n\
             <shell_command cwd=\"/repo\" exit=\"1\">\n$ false\n</shell_command>\n\n\
             what happened?"
        );
    }
}
