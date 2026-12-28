//! Finding the core for the window: one that already runs, or else a new one in this process.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use dovetail_api::CoreLink;
use dovetail_api::project::ProjectId;
use dovetail_core::app::upgrade::install_path;
use dovetail_core::settings::paths::Paths;
use dovetail_core::{CoreError, Launch, OpenError, Opened, StartError};
use dovetail_mock::MockConfig;

use crate::host::{Runner, Target};

/// How long a core gets to stop. Longer than it gives its sessions.
pub const STOP_WAIT: Duration = Duration::from_secs(10);

/// How long `dovetail --version` may take.
const VERSION_WAIT: Duration = Duration::from_secs(3);

/// A core, and how to see it off.
pub struct Connection {
    /// The window's end of it.
    pub link: CoreLink,
    /// Who runs it.
    pub by: Runner,
    /// Called once `link` has ended. Blocks until a core that this window ran has stopped.
    pub stopped: Box<dyn FnOnce() + Send>,
}

impl Connection {
    /// To a core that a terminal app runs.
    pub fn joined(link: CoreLink) -> Self {
        Self {
            link,
            by: Runner::Terminal,
            stopped: Box::new(|| {}),
        }
    }
}

/// Where cores come from; the tests have others. Both calls may block for a while.
pub trait Connect: Send + Sync {
    /// Joins the core that runs `target`; `None` when none does.
    fn join(&self, target: &Target) -> Result<Option<CoreLink>>;
    /// Joins the core that runs `target`, or else starts one.
    fn open(&self, target: &Target) -> Result<Connection>;
}

/// The real ones, and the mock for sample data.
pub struct Cores {
    /// Dovetail's folders.
    pub paths: Paths,
}

impl Cores {
    /// Joins, or else starts a core. Only then is the `dovetail` binary looked for: a joined
    /// window starts no sessions.
    fn join_or_start(&self, target: &dovetail_core::Target) -> Result<Opened> {
        let mut no_exe = None;
        let start = || match dovetail() {
            Ok(exe) => {
                let launch = Launch {
                    target: target.clone(),
                    exe,
                    initial_prompt: None,
                    upgrades: false,
                };
                dovetail_core::start(&self.paths, launch)
            }
            Err(why) => {
                // Core has no error for this; `why` replaces the one it gets.
                no_exe = Some(why);
                let stand_in = std::io::Error::other("no dovetail binary");
                Err(StartError::Core(CoreError::Thread(stand_in)))
            }
        };
        let opened = dovetail_core::open_with(&self.paths, target, start);
        match no_exe {
            Some(why) => Err(why),
            None => Ok(opened?),
        }
    }
}

impl Connect for Cores {
    fn join(&self, target: &Target) -> Result<Option<CoreLink>> {
        let Some(target) = core_target(target) else {
            return Ok(None);
        };
        // Core has no call that only joins, so this one never manages to start.
        let start = || {
            let only_joining = std::io::Error::other("only joining");
            Err(StartError::Core(CoreError::Thread(only_joining)))
        };
        match dovetail_core::open_with(&self.paths, &target, start) {
            Ok(opened) => Ok(Some(opened.link)),
            Err(OpenError::Start(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn open(&self, target: &Target) -> Result<Connection> {
        let wanted = match *target {
            Target::Mock { seed, speed } => return Ok(mock(seed, speed)),
            Target::Home | Target::Project(_) => core_target(target).context("no such target")?,
        };
        let opened = self.join_or_start(&wanted)?;
        let Some(core) = opened.core else {
            return Ok(Connection::joined(opened.link));
        };
        Ok(Connection {
            link: opened.link,
            by: Runner::Window,
            stopped: Box::new(move || {
                if !core.wait(STOP_WAIT) {
                    tracing::warn!("the core did not stop within {STOP_WAIT:?}");
                }
            }),
        })
    }
}

fn mock(seed: u64, speed: f64) -> Connection {
    let config = MockConfig {
        seed,
        ..MockConfig::default()
    };
    Connection {
        link: dovetail_mock::spawn(config, speed),
        by: Runner::Window,
        stopped: Box::new(|| {}),
    }
}

/// `target` in Core's terms; `None` for sample data.
fn core_target(target: &Target) -> Option<dovetail_core::Target> {
    match target {
        Target::Mock { .. } => None,
        Target::Home => Some(dovetail_core::Target::Home {
            launch_cwd: std::env::current_dir().ok(),
        }),
        Target::Project(ProjectId(id)) => Some(dovetail_core::Target::Project(id.clone())),
    }
}

/// The `dovetail` binary that sessions run their tools from: the one beside the window, else the
/// installed one.
fn dovetail() -> Result<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|window| Some(window.parent()?.join("dovetail")));
    let Some(exe) = beside
        .into_iter()
        .chain(install_path().ok())
        .find(|path| path.is_file())
    else {
        bail!(
            "The `dovetail` program is missing, and agents get their tools from it. Install \
             Dovetail with scripts/install.sh, then open this window again."
        );
    };
    check_build(&exe)?;
    Ok(exe)
}

/// Refuses a `dovetail` of another build than this window. One from before it said its build
/// (`dovetail 0.0.0`) is another build too.
fn check_build(exe: &Path) -> Result<()> {
    let version = version(exe).with_context(|| format!("{} does not start", exe.display()))?;
    if version.contains(&format!("(build {})", dovetail_api::BUILD)) {
        return Ok(());
    }
    bail!(
        "{} is another version than this window, so agents would get the wrong tools. Install \
         both again with scripts/install.sh, then open this window again.",
        exe.display()
    )
}

/// What `exe --version` prints, within [`VERSION_WAIT`].
fn version(exe: &Path) -> std::io::Result<String> {
    let mut child = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + VERSION_WAIT;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err(std::io::Error::other("it does not answer"));
        }
        thread::sleep(Duration::from_millis(10));
    }
    // One short line: it fits in the pipe, so reading it after the exit is enough.
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_string(&mut text)?;
    }
    Ok(text)
}
