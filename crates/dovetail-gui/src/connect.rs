//! Finding the core for the window: one that already runs, or else a new one in this process.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use dovetail_api::CoreLink;
use dovetail_api::project::ProjectId;
use dovetail_core::app::upgrade::install_path;
use dovetail_core::settings::paths::Paths;
use dovetail_core::{CoreError, Launch, OpenError, StartError};
use dovetail_mock::MockConfig;

use crate::host::{Runner, Target};

/// How long a core gets to stop. Longer than it gives its sessions.
pub const STOP_WAIT: Duration = Duration::from_secs(10);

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
        let exe = match dovetail() {
            Ok(exe) => exe,
            // A core that already runs has its own.
            Err(why) => return self.join(target)?.map(Connection::joined).ok_or(why),
        };
        let launch = Launch {
            target: wanted,
            exe,
            initial_prompt: None,
            upgrades: false,
        };
        let opened = dovetail_core::open(&self.paths, &launch)?;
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

/// Refuses a `dovetail` that says it was built from other source than this window. Today's says
/// nothing (`dovetail 0.0.0`) and is let through; it should print `(build <dovetail_api::BUILD>)`.
fn check_build(exe: &Path) -> Result<()> {
    let output = Command::new(exe)
        .arg("--version")
        .output()
        .with_context(|| format!("{} does not start", exe.display()))?;
    let version = String::from_utf8_lossy(&output.stdout);
    if !version.contains("(build ") {
        tracing::warn!("{} does not say which build it is", exe.display());
    } else if !version.contains(dovetail_api::BUILD) {
        bail!(
            "{} is another version than this window, so agents would get the wrong tools. \
             Install both again with scripts/install.sh, then open this window again.",
            exe.display()
        );
    }
    Ok(())
}
