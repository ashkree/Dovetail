//! Restarts the program once, before anything else runs, with the environment the window needs:
//! the web engine reads its graphics settings from there, and an app menu gives a short `PATH`.
//! A running process cannot safely change its own.

use std::ffi::OsString;
use std::io::{IsTerminal, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use dovetail_core::settings::paths::Paths;
use serde::Deserialize;

/// The hidden argument that says it has been done.
pub const PREPARED: &str = "--prepared";

/// How long the user's shell may take to say its `PATH`.
const SHELL_WAIT: Duration = Duration::from_secs(3);

/// `config.toml`, as far as the window reads it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Config {
    window: WindowConfig,
}

/// The `[window]` table.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WindowConfig {
    /// Draw the page with the graphics driver (Linux). Off, the processor draws it, which takes
    /// about 150 MB less memory.
    graphics_driver: bool,
}

/// Starts this program again, prepared. Returns only when that failed, with the reason.
pub fn again(paths: &Paths) -> std::io::Error {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return e,
    };
    let mut command = Command::new(exe);
    command.arg(PREPARED).args(std::env::args_os().skip(1));
    if cfg!(target_os = "linux") {
        for (name, value) in dovetail_platform::window::NO_DRIVER {
            if graphics_driver(paths) {
                command.env_remove(name);
            } else {
                command.env(name, value);
            }
        }
    }
    // A terminal has the user's own PATH already.
    if !std::io::stdin().is_terminal()
        && let Some(path) = shell_path()
    {
        command.env("PATH", path);
    }
    command.exec()
}

/// The setting. The core tells the user about a file that does not parse.
fn graphics_driver(paths: &Paths) -> bool {
    let text = std::fs::read_to_string(paths.config.join("config.toml")).unwrap_or_default();
    toml::from_str::<Config>(&text).is_ok_and(|config| config.window.graphics_driver)
}

/// The `PATH` the user has in a terminal, with what is on ours and not on it at the end. `None`
/// when their shell does not say.
fn shell_path() -> Option<OsString> {
    let shell = std::env::var_os("SHELL").filter(|shell| Path::new(shell).is_file())?;
    // Interactive too, as many set it in `.bashrc` or `.zshrc`. `env` prints it alike for every
    // shell, whatever else they print.
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", "env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (done, printed) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        let _ = done.send(String::from_utf8_lossy(&text).into_owned());
    });
    let text = printed.recv_timeout(SHELL_WAIT);
    // It has said all it will, or it hangs.
    let _ = child.kill();
    let _ = child.wait();
    let text = text.ok()?;
    let path = text.lines().rev().find_map(|l| l.strip_prefix("PATH="))?;
    let ours = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<_> = std::env::split_paths(path).collect();
    for folder in std::env::split_paths(&ours) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).ok()
}
