//! Opening a project or Home from an app that can share it (ADR 0039): joins the core that runs
//! it, else starts one.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dovetail_api::agents::agent::AgentId;
use dovetail_api::agents::conversation::ConversationCommand;
use dovetail_api::{Command, CoreLink};

use super::start::{Launch, StartError, Target, start};
use super::{COORDINATOR, CoreError, CoreHandle};
use crate::mcp::socket::{AttachError, SocketError, attach, lock_file, private_dir};
use crate::settings::paths::Paths;

/// How long a core that is ending may keep its socket before opening gives up. Longer than a
/// core gives its sessions to exit.
const ENDING_WAIT: Duration = Duration::from_secs(20);

/// How long to wait between two tries while a core is ending.
const RETRY: Duration = Duration::from_millis(100);

/// What [`open`] opened.
#[derive(Debug)]
pub struct Opened {
    /// The screen's end of the core.
    pub link: CoreLink,
    /// The core, when this app started it: it ends with the link, so wait for it on exit.
    /// `None` when the app joined one that already ran.
    pub core: Option<CoreHandle>,
}

/// Why nothing was opened. The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// No core ran, and starting one failed.
    #[error(transparent)]
    Start(#[from] StartError),
    /// A core runs, and it cannot be joined.
    #[error(transparent)]
    Join(#[from] AttachError),
}

/// Opens what `launch` names: joins the core that runs it, else starts one. When two apps do this
/// at the same moment, one starts it and the other joins. Blocks while a core loads its state or
/// ends: call it off a UI thread.
///
/// When a joined link's `messages` ends, call this again: it waits for the old core to be gone,
/// then starts one.
pub fn open(paths: &Paths, launch: &Launch) -> Result<Opened, OpenError> {
    let opened = open_with(paths, &launch.target, || start(paths, launch.clone()))?;
    if opened.core.is_none()
        && let (Target::Project(_), Some(text)) = (&launch.target, &launch.initial_prompt)
    {
        // A core that starts sends it itself. A link that has ended says so on `messages`.
        let _ = opened
            .link
            .commands
            .send(Command::Conversation(ConversationCommand::Prompt {
                agent: AgentId(COORDINATOR.into()),
                text: text.clone(),
                attachments: Vec::new(),
                effort: None,
            }));
    }
    Ok(opened)
}

/// [`open`], with another way to start the core (tests use the fake driver).
pub fn open_with(
    paths: &Paths,
    target: &Target,
    mut start: impl FnMut() -> Result<(CoreLink, CoreHandle), StartError>,
) -> Result<Opened, OpenError> {
    let deadline = Instant::now() + ENDING_WAIT;
    loop {
        // Every Home has a socket of its own, so the socket cannot settle who starts it: this
        // lock does, held from looking for one until ours listens.
        let _starting = match target {
            Target::Home { .. } => private_dir(&paths.runtime)
                .and_then(|()| lock_file(&paths.runtime.join("home.lock")))
                .inspect_err(|e| tracing::warn!("locking Home's start: {e}"))
                .ok(),
            Target::Project(_) => None,
        };
        if let Some(link) = join(paths, target)? {
            return Ok(Opened { link, core: None });
        }
        match start() {
            Ok((link, core)) => {
                return Ok(Opened {
                    link,
                    core: Some(core),
                });
            }
            // Another app was faster, or its core is just ending: look again.
            Err(StartError::Core(CoreError::Socket(SocketError::AlreadyRunning(_))))
                if Instant::now() < deadline =>
            {
                std::thread::sleep(RETRY);
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Joins a core that runs `target`, and never starts one; `None` when none runs. One that is just
/// starting or ending counts as not running.
pub fn join(paths: &Paths, target: &Target) -> Result<Option<CoreLink>, AttachError> {
    let sockets = match target {
        Target::Project(id) => vec![paths.socket(id)],
        Target::Home { .. } => home_sockets(paths),
    };
    let mut refused = None;
    for socket in sockets {
        match attach(&socket) {
            Ok(link) => return Ok(Some(link)),
            Err(AttachError::NotRunning) => {}
            Err(e) => refused = Some(e),
        }
    }
    refused.map_or(Ok(None), Err)
}

/// The sockets of apps on Home, `home-<pid>.sock`. A crash can leave one nothing listens on.
fn home_sockets(paths: &Paths) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(&paths.runtime) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("home-")?.strip_suffix(".sock"))
                .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    found.sort();
    found
}
