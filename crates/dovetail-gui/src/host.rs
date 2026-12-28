//! The core behind the window. The window stays open while the core changes: when another project
//! is opened, or when the core it was connected to ends.
//!
//! Only the mock core is here so far. The real one (job 1d of `docs/plan/gui-first-version.md`)
//! goes into [`connect`]: it joins the core that already runs the project, or else starts one.

use std::sync::mpsc::Sender;
use std::thread;

use dovetail_api::app::AppCommand;
use dovetail_api::project::ProjectId;
use dovetail_api::{Command, CoreLink, ServerMsg};
use dovetail_mock::MockConfig;
use serde::Serialize;

use crate::bridge::Input;

/// What the window shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Sample data on the mock core.
    Mock {
        /// The same seed gives the same stream.
        seed: u64,
        /// 1 is real time, 2 twice as fast.
        speed: f64,
    },
    /// Home, without a project.
    Home,
    /// A registered project.
    Project(ProjectId),
}

/// Who runs the core this window is connected to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Runner {
    /// This window: the sessions end with it.
    Window,
    /// A terminal app that had the project open first.
    #[expect(dead_code, reason = "joining comes with job 1d")]
    Terminal,
}

/// The connection, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HostView {
    /// Nobody runs a core for it yet. What the page showed before may stay on screen.
    Connecting,
    /// Connected.
    Connected {
        /// Who runs the core.
        by: Runner,
    },
    /// No core: nothing can be done until another is opened.
    Failed {
        /// Why, and what the user can do.
        message: String,
    },
}

/// Why there is no core. `Display` is shown to the user.
#[derive(Debug, thiserror::Error)]
enum ConnectError {
    #[error("This window has only sample data so far. Start it with --mock.")]
    MockOnly,
}

/// What the thread that holds a connection reports.
#[derive(Debug)]
pub enum FromCore {
    /// There is a core; its messages follow.
    Connected {
        /// Where its commands go.
        commands: Sender<Command>,
        /// Who runs it.
        by: Runner,
    },
    /// One message from it.
    Message(Box<ServerMsg>),
    /// It ended.
    Ended,
    /// There is none.
    Failed {
        /// Why, for the user.
        message: String,
    },
}

/// Holds the connection to one core at a time.
pub struct Host {
    target: Target,
    /// Counts connections, so a late message from an earlier core is told apart.
    connection: u64,
    commands: Option<Sender<Command>>,
    /// The core of this connection has sent something.
    heard: bool,
    view: HostView,
    inbox: Sender<Input>,
}

impl Host {
    /// Starts connecting to `target`. What comes of it arrives in `inbox`.
    pub fn new(target: Target, inbox: Sender<Input>) -> Self {
        let mut host = Self {
            target: target.clone(),
            connection: 0,
            commands: None,
            heard: false,
            view: HostView::Connecting,
            inbox,
        };
        host.open(target);
        host
    }

    /// How the connection stands.
    pub fn view(&self) -> &HostView {
        &self.view
    }

    /// Leaves the current core and connects to `target`.
    pub fn open(&mut self, target: Target) {
        self.leave();
        self.target = target.clone();
        self.connection += 1;
        self.heard = false;
        self.view = HostView::Connecting;
        let (connection, inbox) = (self.connection, self.inbox.clone());
        thread::spawn(move || follow(&target, connection, &inbox));
    }

    /// Sends `command` to the core; `false` when there is none.
    pub fn send(&self, command: Command) -> bool {
        self.commands
            .as_ref()
            .is_some_and(|core| core.send(command).is_ok())
    }

    /// Leaves the core. One that this window runs ends; one that it joined does not.
    pub fn leave(&mut self) {
        if let Some(core) = self.commands.take() {
            quit(&core);
        }
    }

    /// Takes in a report from `connection`. Returns the core's message, if it is one.
    pub fn receive(&mut self, connection: u64, report: FromCore) -> Option<ServerMsg> {
        if connection != self.connection {
            // Connected after the user had already gone elsewhere.
            if let FromCore::Connected { commands, .. } = report {
                quit(&commands);
            }
            return None;
        }
        match report {
            FromCore::Connected { commands, by } => {
                self.commands = Some(commands);
                self.view = HostView::Connected { by };
            }
            FromCore::Message(msg) => {
                self.heard = true;
                return Some(*msg);
            }
            // The one it joined was closed: carry on with a core of its own.
            FromCore::Ended if self.heard => {
                self.commands = None;
                self.open(self.target.clone());
            }
            // Trying again would only end the same way.
            FromCore::Ended => {
                self.commands = None;
                self.view = HostView::Failed {
                    message: "Dovetail's core stopped while starting.".into(),
                };
            }
            FromCore::Failed { message } => self.view = HostView::Failed { message },
        }
        None
    }
}

fn quit(core: &Sender<Command>) {
    // An error means it has ended already.
    let _ = core.send(Command::App(AppCommand::Quit { end_sessions: true }));
}

/// Connects, then passes on the core's messages until it ends.
fn follow(target: &Target, connection: u64, inbox: &Sender<Input>) {
    // A send fails only when the window has closed; the core then ends with its command channel.
    let report = |report| inbox.send(Input::Core { connection, report });
    let (link, by) = match connect(target) {
        Ok(connected) => connected,
        Err(e) => {
            let _ = report(FromCore::Failed {
                message: e.to_string(),
            });
            return;
        }
    };
    let CoreLink { commands, messages } = link;
    if report(FromCore::Connected { commands, by }).is_err() {
        return;
    }
    for msg in messages {
        if report(FromCore::Message(Box::new(msg))).is_err() {
            return;
        }
    }
    let _ = report(FromCore::Ended);
}

/// Finds or starts the core for `target`. May take a while.
fn connect(target: &Target) -> Result<(CoreLink, Runner), ConnectError> {
    match *target {
        Target::Mock { seed, speed } => {
            let config = MockConfig {
                seed,
                ..MockConfig::default()
            };
            Ok((dovetail_mock::spawn(config, speed), Runner::Window))
        }
        Target::Home | Target::Project(_) => Err(ConnectError::MockOnly),
    }
}
