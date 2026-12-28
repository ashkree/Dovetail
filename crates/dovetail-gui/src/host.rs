//! The core behind the window. The window stays open while the core changes: when another project
//! is opened, or when the core it was connected to ends.
//!
//! Each connection has a thread ([`follow`]). A new one first waits for the last one to be over, so
//! two cores of this window never run side by side and no session is left behind.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use dovetail_api::app::{AppCommand, AppEvent};
use dovetail_api::project::{ProjectEvent, ProjectId};
use dovetail_api::{Command, CoreLink, Event, ServerMsg};
use serde::Serialize;

use crate::bridge::Input;
use crate::connect::{Connect, Connection, STOP_WAIT};

/// How long a terminal app that restarts for an upgrade gets to come back. A core started here
/// before that would shut it out of its own project.
const UPGRADE_WAIT: Duration = Duration::from_secs(30);

/// How long to wait between two tries to join it.
const RETRY: Duration = Duration::from_millis(250);

/// A core that ends sooner than this after connecting may end that way every time.
const QUICK: Duration = Duration::from_secs(5);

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
    Terminal,
}

/// The connection, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HostView {
    /// Looking for a core, or starting one. What the page showed before may stay on screen.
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
    cores: Arc<dyn Connect>,
    target: Target,
    /// Counts connections, so a late message from an earlier core is told apart.
    connection: u64,
    /// The connection that is still wanted, for the threads; 0 once the window closes.
    wanted: Arc<AtomicU64>,
    /// Closes when the current connection's thread has ended, and its core with it.
    over: Option<Receiver<()>>,
    commands: Option<Sender<Command>>,
    connected_at: Option<Instant>,
    /// How many cores in a row ended [`QUICK`]ly.
    quick_ends: u32,
    /// The core said that its app restarts for an upgrade.
    upgrading: bool,
    view: HostView,
    inbox: Sender<Input>,
}

impl Host {
    /// Starts connecting to `target`. What comes of it arrives in `inbox`.
    pub fn new(target: Target, cores: Arc<dyn Connect>, inbox: Sender<Input>) -> Self {
        let mut host = Self {
            cores,
            target,
            connection: 0,
            wanted: Arc::default(),
            over: None,
            commands: None,
            connected_at: None,
            quick_ends: 0,
            upgrading: false,
            view: HostView::Connecting,
            inbox,
        };
        host.connect(false);
        host
    }

    /// How the connection stands.
    pub fn view(&self) -> &HostView {
        &self.view
    }

    /// What the window is on, connected or not.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// Leaves the current core and connects to `target`. Already there, it only tries again after
    /// a failure: anything else would end the sessions for nothing.
    pub fn open(&mut self, target: Target) {
        if target == self.target && !matches!(self.view, HostView::Failed { .. }) {
            return;
        }
        self.target = target;
        self.quick_ends = 0;
        self.connect(false);
    }

    /// Leaves the current core, if there still is one, and connects to the target.
    /// `after_upgrade`: gives a terminal app time to come back before starting a core here.
    fn connect(&mut self, after_upgrade: bool) {
        self.leave();
        self.connection += 1;
        self.wanted.store(self.connection, Ordering::SeqCst);
        self.connected_at = None;
        self.upgrading = false;
        self.view = HostView::Connecting;
        let (running, over) = mpsc::channel::<()>();
        let attempt = Attempt {
            cores: Arc::clone(&self.cores),
            target: self.target.clone(),
            after_upgrade,
            connection: self.connection,
            wanted: Arc::clone(&self.wanted),
            previous: self.over.replace(over),
            inbox: self.inbox.clone(),
        };
        thread::spawn(move || {
            follow(attempt);
            drop(running);
        });
    }

    /// Sends `command` to the core; `false` when there is none.
    pub fn send(&self, command: Command) -> bool {
        self.commands
            .as_ref()
            .is_some_and(|core| core.send(command).is_ok())
    }

    /// Leaves the core. One that this window runs ends; one that it joined does not.
    fn leave(&mut self) {
        if let Some(core) = self.commands.take() {
            quit(&core);
        }
    }

    /// Leaves for good, and waits until a core that this window ran has stopped. The inbox must
    /// be closed already: a core that is just starting would wait in it, unseen.
    pub fn close(mut self) {
        self.wanted.store(0, Ordering::SeqCst);
        self.leave();
        wait_for(self.over.take());
    }

    /// Takes in a report from `connection`. Returns the core's message, if it is one for the
    /// state.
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
                self.connected_at = Some(Instant::now());
                self.view = HostView::Connected { by };
            }
            FromCore::Message(msg) => return self.message(*msg),
            FromCore::Ended => self.ended(),
            FromCore::Failed { message } => self.view = HostView::Failed { message },
        }
        None
    }

    fn message(&mut self, msg: ServerMsg) -> Option<ServerMsg> {
        if let ServerMsg::Event { event, .. } = &msg {
            match event {
                // Asked for in Home's chat here. A core of this window ends itself for it.
                Event::Project(ProjectEvent::Opening { id }) => {
                    self.open(Target::Project(id.clone()));
                    return None;
                }
                Event::App(AppEvent::UpgradeRestarting) => self.upgrading = true,
                _ => {}
            }
        }
        Some(msg)
    }

    /// The core ended without being asked to: its terminal app was closed, or it broke.
    fn ended(&mut self) {
        self.commands = None;
        if self.connected_at.is_some_and(|at| at.elapsed() < QUICK) {
            self.quick_ends += 1;
        } else {
            self.quick_ends = 0;
        }
        // Once can be bad luck: the terminal app closed just as the window joined.
        if self.quick_ends > 1 {
            self.view = HostView::Failed {
                message: "Dovetail stopped twice right after starting, so this window no longer \
                          tries. Its log may say why."
                    .into(),
            };
            return;
        }
        self.connect(self.upgrading);
    }
}

fn quit(core: &Sender<Command>) {
    // An error means it has ended already.
    let _ = core.send(Command::App(AppCommand::Quit { end_sessions: true }));
}

/// Waits until the thread that holds the other end has ended.
fn wait_for(over: Option<Receiver<()>>) {
    let late = |over: Receiver<()>| over.recv_timeout(STOP_WAIT) == Err(RecvTimeoutError::Timeout);
    if over.is_some_and(late) {
        tracing::warn!("the last connection was not over within {STOP_WAIT:?}");
    }
}

/// One connection, before it is made.
struct Attempt {
    cores: Arc<dyn Connect>,
    target: Target,
    after_upgrade: bool,
    connection: u64,
    wanted: Arc<AtomicU64>,
    /// The connection before this one.
    previous: Option<Receiver<()>>,
    inbox: Sender<Input>,
}

impl Attempt {
    fn is_wanted(&self) -> bool {
        self.wanted.load(Ordering::SeqCst) == self.connection
    }

    /// Finds or starts the core; `None` once the user has gone elsewhere.
    fn connect(&self) -> Result<Option<Connection>> {
        let deadline = Instant::now() + UPGRADE_WAIT;
        while self.after_upgrade && self.is_wanted() && Instant::now() < deadline {
            if let Some(link) = self.cores.join(&self.target)? {
                return Ok(Some(Connection::joined(link)));
            }
            thread::sleep(RETRY);
        }
        if !self.is_wanted() {
            return Ok(None);
        }
        self.cores.open(&self.target).map(Some)
    }
}

/// Connects, passes on the core's messages until it ends, and waits until it has stopped.
fn follow(mut attempt: Attempt) {
    wait_for(attempt.previous.take());
    let report = |report| {
        // Fails only when the window is closing. A core of its own then ends, as `Connected` is
        // dropped with the way to send it commands.
        let _ = attempt.inbox.send(Input::Core {
            connection: attempt.connection,
            report,
        });
    };
    let connection = match attempt.connect() {
        Ok(Some(connection)) => connection,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!("no core for {:?}: {e:#}", attempt.target);
            return report(FromCore::Failed {
                message: format!("{e:#}"),
            });
        }
    };
    let Connection { link, by, stopped } = connection;
    tracing::info!("on {:?}, run by {by:?}", attempt.target);
    let CoreLink { commands, messages } = link;
    report(FromCore::Connected { commands, by });
    for msg in messages {
        report(FromCore::Message(Box::new(msg)));
    }
    stopped();
    report(FromCore::Ended);
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Cores that only answer `Quit`. Writes down what happens to them, in order.
    #[derive(Default)]
    struct Fakes {
        log: Arc<Mutex<Vec<String>>>,
        /// The last core's end of its link: taking it ends the core.
        running: Arc<Mutex<Option<Sender<ServerMsg>>>>,
        /// How many tries to join find nothing.
        not_back: AtomicU64,
    }

    impl Fakes {
        fn note(&self, what: &str, target: &Target) {
            let line = format!("{what} {}", name(target));
            self.log.lock().expect("log").push(line);
        }

        fn log(&self) -> Vec<String> {
            self.log.lock().expect("log").clone()
        }

        fn link(&self) -> CoreLink {
            let (commands, sent) = mpsc::channel();
            let (messages, received) = mpsc::channel();
            *self.running.lock().expect("running") = Some(messages);
            let running = Arc::clone(&self.running);
            thread::spawn(move || {
                let quit = Command::App(AppCommand::Quit { end_sessions: true });
                if sent.iter().any(|command| command == quit) {
                    running.lock().expect("running").take();
                }
            });
            CoreLink {
                commands,
                messages: received,
            }
        }

        fn say(&self, event: Event) {
            let running = self.running.lock().expect("running");
            let messages = running.as_ref().expect("a core");
            messages
                .send(ServerMsg::Event { seq: 1, event })
                .expect("the window listens");
        }

        fn end(&self) {
            self.running.lock().expect("running").take();
        }
    }

    impl Connect for Fakes {
        fn join(&self, target: &Target) -> Result<Option<CoreLink>> {
            let tries = |left: u64| left.checked_sub(1);
            let (set, get) = (Ordering::SeqCst, Ordering::SeqCst);
            if self.not_back.fetch_update(set, get, tries).is_ok() {
                return Ok(None);
            }
            self.note("join", target);
            Ok(Some(self.link()))
        }

        fn open(&self, target: &Target) -> Result<Connection> {
            self.note("start", target);
            let (log, stopped) = (Arc::clone(&self.log), format!("stopped {}", name(target)));
            Ok(Connection {
                link: self.link(),
                by: Runner::Window,
                stopped: Box::new(move || {
                    // Sessions take a moment to exit.
                    thread::sleep(Duration::from_millis(100));
                    log.lock().expect("log").push(stopped);
                }),
            })
        }
    }

    fn project(id: &str) -> Target {
        Target::Project(ProjectId(id.into()))
    }

    fn name(target: &Target) -> &str {
        match target {
            Target::Project(ProjectId(id)) => id,
            _ => "home",
        }
    }

    /// Hands the host its reports until `done`.
    fn run(host: &mut Host, inbox: &Receiver<Input>, done: impl Fn(&Host) -> bool) {
        while !done(host) {
            let Ok(Input::Core { connection, report }) =
                inbox.recv_timeout(Duration::from_secs(10))
            else {
                panic!("stuck at {:?} on {:?}", host.view(), host.target());
            };
            host.receive(connection, report);
        }
    }

    fn connected(host: &Host) -> bool {
        matches!(host.view(), HostView::Connected { .. })
    }

    #[test]
    fn the_next_project_starts_only_when_the_last_core_has_stopped() {
        let (fakes, (inbox, items)) = (Arc::new(Fakes::default()), mpsc::channel());
        let mut host = Host::new(project("alpha"), Arc::clone(&fakes) as _, inbox);
        run(&mut host, &items, connected);

        // One the user passes by on the way never starts.
        host.open(project("passed-by"));
        host.open(project("beta"));
        run(&mut host, &items, connected);
        assert_eq!(fakes.log(), ["start alpha", "stopped alpha", "start beta"]);

        // Home's agent opens one: the core only says so.
        let id = ProjectId("gamma".into());
        fakes.say(Event::Project(ProjectEvent::Opening { id }));
        run(&mut host, &items, |h| {
            connected(h) && *h.target() == project("gamma")
        });

        drop(items);
        host.close();
        let after = ["stopped beta", "start gamma", "stopped gamma"];
        assert_eq!(fakes.log()[3..], after, "closing waits for the core too");
    }

    #[test]
    fn a_window_carries_on_when_its_core_ends_but_not_for_ever() {
        let (fakes, (inbox, items)) = (Arc::new(Fakes::default()), mpsc::channel());
        let mut host = Host::new(project("alpha"), Arc::clone(&fakes) as _, inbox);
        run(&mut host, &items, connected);

        // An upgrade: the terminal app comes back and gets its project, so nothing starts here.
        fakes.not_back.store(2, Ordering::SeqCst);
        fakes.say(Event::App(AppEvent::UpgradeRestarting));
        fakes.end();
        run(&mut host, &items, |h| !connected(h));
        run(&mut host, &items, connected);
        assert_eq!(fakes.log(), ["start alpha", "stopped alpha", "join alpha"]);

        // It ends right after starting once more: no third try, until the user asks.
        fakes.end();
        run(&mut host, &items, |h| !connected(h));
        assert!(matches!(host.view(), HostView::Failed { .. }));
        host.open(project("alpha"));
        run(&mut host, &items, connected);
        assert_eq!(fakes.log()[3..], ["start alpha"]);
    }
}
