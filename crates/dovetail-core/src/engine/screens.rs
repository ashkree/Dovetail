//! The screens on this core: the app that started it, and any that joined over the project's
//! socket (ADR 0039).
//!
//! Every screen has its own event numbering, so an event that goes to one of them leaves no gap
//! in the others. Changes to the state go to all; an answer goes to the screen that asked.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

use dovetail_api::agents::conversation::ConversationEvent;
use dovetail_api::app::{AppCommand, AppEvent};
use dovetail_api::inbox::{InboxCommand, PermissionAnswer};
use dovetail_api::project::{ProjectCommand, ProjectEvent};
use dovetail_api::research::ResearchEvent;
use dovetail_api::status::StatusEvent;
use dovetail_api::tangent::TangentEvent;
use dovetail_api::visual::canvas::CanvasEvent;
use dovetail_api::worktree::WorktreeEvent;
use dovetail_api::{Command, Event, PROTOCOL_VERSION, ServerMsg, Snapshot};
use tokio::sync::oneshot;

use super::Core;
use crate::activity::inbox::Waiter;
use crate::mcp::socket::{HandlerError, Outbox};

/// How much may wait for a joined screen, in bytes, beyond the last snapshot it was sent. One
/// that has stopped reading is dropped here, so it cannot fill the core's memory.
const BACKLOG: usize = 16 * 1024 * 1024;

/// One screen on this core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ScreenId(u64);

impl ScreenId {
    /// The app that started this core and that it ends with.
    pub(crate) const OWNER: ScreenId = ScreenId(0);

    /// The id of a screen that joins, never used before in this process.
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        ScreenId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Who gets a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum To {
    All,
    One(ScreenId),
}

/// A connection that asks to become a screen.
pub(crate) struct Join {
    /// Where its lines go.
    pub(crate) out: Outbox,
    /// The line that tells it that it joined; it goes before the first message.
    pub(crate) welcome: String,
    /// Dropped with the screen: the connection then closes.
    pub(crate) open: oneshot::Sender<()>,
    /// Its id, or why it cannot join.
    pub(crate) reply: oneshot::Sender<Result<ScreenId, HandlerError>>,
}

struct Joined {
    seq: u64,
    out: Outbox,
    /// The most that may wait in `out`.
    limit: usize,
    _open: oneshot::Sender<()>,
}

impl Joined {
    /// `false` when the screen has gone or has stopped reading.
    fn send(&self, msg: &ServerMsg) -> bool {
        match serde_json::to_string(msg) {
            Ok(line) => self.out.push(line) && self.out.waiting() <= self.limit,
            Err(e) => {
                tracing::error!("a message for a joined screen has no JSON form: {e}");
                false
            }
        }
    }
}

/// Every screen, and whose command is being handled.
pub(crate) struct Screens {
    owner: mpsc::Sender<ServerMsg>,
    owner_seq: u64,
    owner_alive: bool,
    joined: BTreeMap<ScreenId, Joined>,
    /// Whose command, or background job started by one, is being handled; `None` for anything
    /// the core or an agent does by itself.
    pub(crate) asker: Option<ScreenId>,
    /// Who last wrote to Home's chat: what its agent then asks to confirm goes there.
    home_writer: Option<ScreenId>,
}

impl Screens {
    pub(crate) fn new(owner: mpsc::Sender<ServerMsg>) -> Self {
        Self {
            owner,
            owner_seq: 0,
            owner_alive: true,
            joined: BTreeMap::new(),
            asker: None,
            home_writer: None,
        }
    }

    /// Whether the app that started this core still listens.
    pub(crate) fn owner_alive(&self) -> bool {
        self.owner_alive
    }

    /// Who last wrote to Home's chat, if that screen is still here.
    pub(crate) fn home_writer(&self) -> Option<ScreenId> {
        self.home_writer
            .filter(|id| *id == ScreenId::OWNER || self.joined.contains_key(id))
    }

    /// Takes a screen off. Nothing else changes: the core belongs to the app that started it.
    pub(crate) fn leave(&mut self, id: ScreenId) {
        if self.joined.remove(&id).is_some() {
            tracing::info!("a joined screen left");
        }
    }

    fn send_owner(&mut self, msg: ServerMsg) {
        if self.owner.send(msg).is_err() {
            self.owner_alive = false;
        }
    }

    /// Sends the owner its `Hello`.
    pub(crate) fn hello_owner(&mut self) {
        self.send_owner(hello());
    }

    /// Numbers `event` for each screen it goes to, and sends it.
    pub(crate) fn event(&mut self, to: To, event: Event) {
        self.joined.retain(|id, screen| {
            if to != To::All && to != To::One(*id) {
                return true;
            }
            screen.seq += 1;
            let msg = ServerMsg::Event {
                seq: screen.seq,
                event: event.clone(),
            };
            let kept = screen.send(&msg);
            if !kept {
                tracing::warn!("dropped a joined screen: it left or stopped reading");
            }
            kept
        });
        if matches!(to, To::All | To::One(ScreenId::OWNER)) {
            self.owner_seq += 1;
            let seq = self.owner_seq;
            self.send_owner(ServerMsg::Event { seq, event });
        }
    }

    /// Sends the full state, stamped with each screen's own number.
    pub(crate) fn snapshot(&mut self, to: To, mut snapshot: Snapshot) {
        self.joined.retain(|id, screen| {
            if to != To::All && to != To::One(*id) {
                return true;
            }
            snapshot.seq = screen.seq;
            let line = match serde_json::to_string(&ServerMsg::Snapshot(snapshot.clone())) {
                Ok(line) => line,
                Err(e) => {
                    tracing::error!("the snapshot has no JSON form: {e}");
                    return false;
                }
            };
            // Checked before this one is added: a big project's snapshot must always fit.
            let keeps_up = screen.out.waiting() <= screen.limit;
            screen.limit = BACKLOG + line.len();
            keeps_up && screen.out.push(line)
        });
        if matches!(to, To::All | To::One(ScreenId::OWNER)) {
            snapshot.seq = self.owner_seq;
            self.send_owner(ServerMsg::Snapshot(snapshot));
        }
    }
}

fn hello() -> ServerMsg {
    ServerMsg::Hello {
        protocol: PROTOCOL_VERSION,
    }
}

/// Who `event` is for, when `asker`'s command (or none) caused it. Every event is named here, so
/// that a new one has to be thought about: does it change the state, or answer someone?
fn audience(event: &Event, asker: Option<ScreenId>) -> To {
    let answer = asker.map_or(To::All, To::One);
    let owner = To::One(ScreenId::OWNER);
    match event {
        Event::App(event) => match event {
            AppEvent::CommandFailed { .. }
            | AppEvent::Pasted { .. }
            | AppEvent::SettingsLoaded(_) => answer,
            // Only the app that started the core has a terminal to lend.
            AppEvent::TerminalLend | AppEvent::TerminalReturned { .. } => owner,
            AppEvent::UpgradeBuilding(_) | AppEvent::UpgradeRestarting => To::All,
        },
        Event::Project(event) => match event {
            // The core stops for it: that app opens the other project.
            ProjectEvent::Opening { .. } => owner,
            // Each is a question or a report about what the asker did.
            ProjectEvent::Moved { .. }
            | ProjectEvent::LooksMoved { .. }
            | ProjectEvent::RecipeStarted { .. }
            | ProjectEvent::ConfirmOpen { .. }
            | ProjectEvent::ConfirmCreate { .. } => answer,
            ProjectEvent::Upserted(_) | ProjectEvent::CrossProjectNeedsYou(_) => To::All,
        },
        Event::Conversation(event) => match event {
            // A page extends what that screen has loaded; another has loaded something else.
            ConversationEvent::Page { .. } | ConversationEvent::PathsListed { .. } => answer,
            ConversationEvent::Appended { .. } | ConversationEvent::AssistantDelta { .. } => {
                To::All
            }
        },
        Event::Status(event) => match event {
            StatusEvent::UsageLoaded(_) => answer,
            StatusEvent::TotalsChanged(_)
            | StatusEvent::WarningSet(_)
            | StatusEvent::WarningCleared(_)
            | StatusEvent::UsageChanged(_) => To::All,
        },
        Event::Canvas(event) => match event {
            CanvasEvent::CardLoaded { .. } => answer,
            CanvasEvent::BlockUpserted(_)
            | CanvasEvent::CardUpserted(_)
            | CanvasEvent::CardRemoved(_)
            | CanvasEvent::CardLinked(_)
            | CanvasEvent::CardUnlinked { .. } => To::All,
        },
        Event::Research(event) => match event {
            ResearchEvent::Loaded { .. } => answer,
            ResearchEvent::Upserted(_) => To::All,
        },
        Event::Tangent(event) => match event {
            TangentEvent::Loaded { .. } => answer,
            TangentEvent::Upserted(_) | TangentEvent::Removed(_) => To::All,
        },
        Event::Worktree(event) => match event {
            WorktreeEvent::ChangesLoaded { .. } | WorktreeEvent::FileLoaded { .. } => answer,
            WorktreeEvent::Upserted(_) => To::All,
        },
        // Every one of these answers a command.
        Event::Library(_) | Event::Mcp(_) => answer,
        Event::Task(_)
        | Event::Effort(_)
        | Event::Design(_)
        | Event::Agent(_)
        | Event::Area(_)
        | Event::Idea(_)
        | Event::Inbox(_)
        | Event::Activity(_)
        | Event::Decision(_)
        | Event::Model(_)
        | Event::Journal(_) => To::All,
    }
}

impl Core {
    /// Numbers and sends one event to whoever it is for.
    pub(crate) fn send_event(&mut self, event: Event) {
        let to = audience(&event, self.screens.asker);
        self.screens.event(to, event);
    }

    /// [`Core::emit`] for an answer that comes after its command was handled.
    pub(crate) fn emit_for(&mut self, asker: Option<ScreenId>, event: Event) {
        let before = std::mem::replace(&mut self.screens.asker, asker);
        self.emit(event);
        self.screens.asker = before;
    }

    /// [`Core::fail`] for a failure that comes after its command was handled.
    pub(crate) fn fail_for(&mut self, asker: Option<ScreenId>, message: impl std::fmt::Display) {
        let before = std::mem::replace(&mut self.screens.asker, asker);
        self.fail(message);
        self.screens.asker = before;
    }

    /// A connection asks to become a screen: it gets the full state, then every change.
    pub(crate) async fn on_join(&mut self, join: Join) {
        let Join {
            out,
            welcome,
            open,
            reply,
        } = join;
        if self.quitting.is_some() {
            let _ = reply.send(Err(HandlerError::ShuttingDown));
            return;
        }
        let id = ScreenId::next();
        let screen = Joined {
            seq: 0,
            out,
            limit: BACKLOG,
            _open: open,
        };
        if !screen.out.push(welcome) || !screen.send(&hello()) {
            return;
        }
        self.screens.joined.insert(id, screen);
        self.send_snapshot(To::One(id)).await;
        tracing::info!("a screen joined");
        let _ = reply.send(Ok(id));
    }

    /// One command from `from`.
    pub(crate) async fn on_command(&mut self, from: ScreenId, command: Command) {
        if matches!(command, Command::App(AppCommand::Quit { .. })) {
            // A joined screen only leaves.
            if from == ScreenId::OWNER {
                self.begin_quit();
            } else {
                self.screens.leave(from);
            }
            return;
        }
        if self.quitting.is_some() {
            return;
        }
        self.screens.asker = Some(from);
        if self.says_to_home(&command) {
            self.screens.home_writer = Some(from);
        }
        if let Some(why) = self.refuse_joined(from, &command) {
            self.fail(why);
        } else if let Err(e) = self.prepare_greeter(&command).await {
            self.fail(e);
        } else {
            self.command(command).await;
        }
        self.screens.asker = None;
    }

    /// Why a joined screen cannot have this done, if it cannot: the core, its project and the
    /// terminal belong to the app that started it.
    fn refuse_joined(&self, from: ScreenId, command: &Command) -> Option<&'static str> {
        if from == ScreenId::OWNER {
            return None;
        }
        match command {
            Command::Project(ProjectCommand::Open { .. } | ProjectCommand::AdoptMoved { .. }) => {
                Some(
                    "this project is run by the terminal app, which stays on it: open the other \
                     project in a window of its own",
                )
            }
            Command::App(
                AppCommand::OpenEditor { .. }
                | AppCommand::TerminalReleased
                | AppCommand::TakeOver { .. },
            ) => Some("this needs a terminal: do it in the terminal app"),
            Command::App(AppCommand::StartUpgrade { .. }) => {
                Some("an upgrade restarts the terminal app: start it there")
            }
            Command::Inbox(InboxCommand::AnswerPermission { item, answer })
                if !matches!(answer, PermissionAnswer::Deny { .. })
                    && self
                        .activity
                        .inbox
                        .get(item)
                        .is_some_and(|entry| matches!(entry.waiter, Waiter::UpgradeReady)) =>
            {
                Some("the upgrade restarts the terminal app: say yes there")
            }
            _ => None,
        }
    }
}
