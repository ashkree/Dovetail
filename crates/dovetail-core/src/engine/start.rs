//! Starting a core the way every app does it: config, registry, repo fingerprints and session
//! drivers, then [`spawn`](super::spawn). The TUI and the GUI's window both come through here.

use std::path::PathBuf;
use std::sync::Arc;

use dovetail_api::CoreLink;
use dovetail_driver::{AgyDriver, ClaudeDriver};

use super::{CoreError, CoreHandle, CoreOptions, UpgradeOptions};
use crate::app::upgrade;
use crate::code::fingerprint;
use crate::sessions::drivers::Drivers;
use crate::settings::config::{Config, ConfigError};
use crate::settings::paths::Paths;
use crate::storage::{Db, DbError};
use crate::tracking::projects::{self, ProjectError, Resolution};

/// What an app opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Home, with no project open.
    Home {
        /// The shell's folder when started from one: the default for `:project add`.
        launch_cwd: Option<PathBuf>,
    },
    /// A registered project, by id.
    Project(String),
}

/// How an app starts a core.
#[derive(Debug, Clone)]
pub struct Launch {
    /// What to open.
    pub target: Target,
    /// The `dovetail` binary. Sessions run `dovetail mcp` and `dovetail hook` from it, so an app
    /// that is another program (the GUI's window) must name the installed one.
    pub exe: PathBuf,
    /// Sent to the project's coordinator once it is open.
    pub initial_prompt: Option<String>,
    /// Whether `:upgrade` works in this app. It replaces the `dovetail` binary and restarts the
    /// app, which has to do its part after the core has stopped.
    pub upgrades: bool,
}

/// Why a core did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// `config.toml` could not be read.
    #[error("reading config.toml")]
    Config(#[source] ConfigError),
    /// The project list could not be opened.
    #[error("opening the project registry")]
    Registry(#[source] DbError),
    /// The project is unknown, or its folder is gone.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The core itself did not start.
    #[error("starting the core")]
    Core(#[source] CoreError),
}

/// Starts a core on what `launch` names. Reads files and runs git: call it off a UI thread.
pub fn start(paths: &Paths, launch: Launch) -> Result<(CoreLink, CoreHandle), StartError> {
    let config = Config::load(paths).map_err(StartError::Config)?;
    let registry = Db::open(paths, None).map_err(StartError::Registry)?;
    // Tangents is always there, so `dovetail project tangents` opens it on the very first run too
    // (ADR 0017); the core warns in the status bar when it cannot be.
    if let Err(e) = registry.ensure_tangents().wait() {
        tracing::warn!("tangents are off: {e}");
    }
    let (resolution, launch_cwd) = resolve(&registry, launch.target)?;
    // Re-read each repo's fingerprint (ADR 0033) here, with git, before the core's loop exists.
    if let Resolution::Registered(project) = &resolution {
        fingerprint::refresh(&registry, project);
    }
    drop(registry);
    let program = config
        .claude
        .clone()
        .map_or_else(|| "claude".into(), |p| p.into_os_string());
    let mut drivers = Drivers::new();
    drivers.insert(Arc::new(ClaudeDriver::with_program(program.clone())));
    // No agy binary: no agy driver, so no agy rows, usage group or model refresh.
    if let Some(agy) = AgyDriver::if_installed() {
        drivers.insert(Arc::new(agy));
    }
    // `:upgrade` (ADR 0014); without a HOME there is no install path to replace.
    let install = launch
        .upgrades
        .then(|| upgrade::install_path().ok())
        .flatten();
    let options = CoreOptions {
        drivers,
        exe: launch.exe,
        tasks_dir: None,
        editor: None,
        // Take-over runs the same binary as headless sessions.
        claude: Some(program),
        processes: None,
        memory_caps: true,
        check_claude: true,
        scopes: None,
        upgrade: install.map(|install| UpgradeOptions {
            exec: Arc::new(upgrade::SystemExec),
            install,
        }),
        // `gx` in reading mode: `$BROWSER`, else `xdg-open`.
        opener: None,
        gh: None,
        launch_cwd,
        initial_prompt: launch.initial_prompt,
        turn_timeouts: Default::default(),
        systemctl: None,
        systemctl_timeout: None,
    };
    super::spawn(resolution, paths.clone(), config, options).map_err(StartError::Core)
}

/// The registered project `target` names, or Home with its folder.
fn resolve(registry: &Db, target: Target) -> Result<(Resolution, Option<PathBuf>), ProjectError> {
    Ok(match target {
        Target::Project(id) => (Resolution::Registered(projects::open(registry, &id)?), None),
        Target::Home { launch_cwd } => (Resolution::Home, launch_cwd),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_project_must_be_registered_and_home_keeps_its_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let registry = Db::open(&paths, None).expect("registry");
        registry
            .register_research("alpha".into(), "Alpha".into())
            .wait()
            .expect("register");

        let launch_cwd = Some(dir.path().to_path_buf());
        let home = Target::Home {
            launch_cwd: launch_cwd.clone(),
        };
        let (resolution, cwd) = resolve(&registry, home).expect("home");
        assert!(matches!(resolution, Resolution::Home));
        assert_eq!(cwd, launch_cwd);

        let named = |id: &str| resolve(&registry, Target::Project(id.into()));
        let (resolution, cwd) = named("alpha").expect("named");
        assert!(matches!(resolution, Resolution::Registered(p) if p.id == "alpha"));
        assert_eq!(cwd, None);
        assert!(named("nope").is_err());
    }
}
