//! Where the page and Rust meet: the three calls the page can make, and the one loop behind them.
//!
//! Everything goes through the loop's inbox, one item at a time: the core's messages and the
//! page's calls. After each batch the views are made again, and those that changed are sent.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use dovetail_api::agent::AgentId;
use dovetail_api::app::AppCommand;
use dovetail_api::{Command, ServerMsg};
use serde::Serialize;
use tauri::ipc::Channel;

use crate::act::{self, Act, Effect};
use crate::connect::{Connect, STOP_WAIT};
use crate::host::{FromCore, Host, HostView, Target};
use crate::state::{Received, State};
use crate::view::{self, Answer, Shown, chat, home, page, side};

/// What Rust sends the page. After `subscribe` it gets every view once, then each one again
/// whenever it has changed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "view", content = "data", rename_all = "snake_case")]
pub enum ViewMsg {
    /// The core, and who runs it.
    Host(HostView),
    /// The sidebar.
    Side(side::Side),
    /// The open chat, without its messages: those come from `chat_slice`.
    Chat(chat::Chat),
    /// What is open beside the chat.
    Page(page::Page),
    /// Home.
    Home(home::Home),
    /// What came of something the user just did. Not a view: it is sent once.
    Answer(Answer),
}

/// Gets every [`ViewMsg`]; `false` once nobody is listening.
pub type Subscriber = Box<dyn Fn(&ViewMsg) -> bool + Send>;

/// Closes the window, which then calls [`Bridge::close`]. Must not wait for that.
pub type CloseWindow = Box<dyn Fn() + Send>;

/// One item for the loop.
pub enum Input {
    /// From the thread that holds a connection to a core.
    Core {
        /// Which connection.
        connection: u64,
        /// What it reports.
        report: FromCore,
    },
    /// The page has loaded. It replaces an earlier one.
    Subscribe(Subscriber),
    /// How to close the window.
    ClosesWith(CloseWindow),
    /// The page wants some of a chat's messages.
    ChatSlice {
        /// Whose chat.
        agent: AgentId,
        /// The first row.
        from: u32,
        /// How many.
        count: u32,
        /// Where they go.
        reply: Sender<chat::Slice>,
    },
    /// The user did something.
    Act(Act),
    /// The window is closing.
    Close,
}

/// The way in to the loop.
pub struct Bridge {
    inbox: Sender<Input>,
    /// Closes when the loop has ended.
    ended: std::sync::Mutex<Receiver<()>>,
}

impl Bridge {
    /// Starts the loop on `target`, with a core from `cores`.
    pub fn start(target: Target, cores: Arc<dyn Connect>) -> Self {
        let (inbox, items) = mpsc::channel();
        let (running, ended) = mpsc::channel::<()>();
        let host = Host::new(target, cores, inbox.clone());
        thread::spawn(move || {
            Loop::new(host).run(items);
            drop(running);
        });
        Self {
            inbox,
            ended: ended.into(),
        }
    }

    /// Sends every view to `subscriber` from now on.
    pub fn subscribe(&self, subscriber: Subscriber) {
        self.put(Input::Subscribe(subscriber));
    }

    /// Closes the window with `close` when the user asks for it.
    pub fn closes_with(&self, close: CloseWindow) {
        self.put(Input::ClosesWith(close));
    }

    /// Up to `count` rows of `agent`'s chat, from row `from` on.
    pub fn chat_slice(&self, agent: AgentId, from: u32, count: u32) -> chat::Slice {
        let (reply, slice) = mpsc::channel();
        self.put(Input::ChatSlice {
            agent,
            from,
            count,
            reply,
        });
        // No reply: the window is closing.
        slice.recv().unwrap_or_default()
    }

    /// Carries out `act`. What comes of it arrives as a [`ViewMsg`].
    pub fn act(&self, act: Act) {
        self.put(Input::Act(act));
    }

    /// Leaves the core and waits until the loop has ended.
    pub fn close(&self) {
        self.put(Input::Close);
        if let Ok(ended) = self.ended.lock() {
            let _ = ended.recv_timeout(STOP_WAIT + Duration::from_secs(1));
        }
    }

    fn put(&self, input: Input) {
        // The loop ends only when the window closes: nothing is left to do then.
        let _ = self.inbox.send(input);
    }
}

/// `subscribe` for the page.
#[tauri::command]
pub fn subscribe(
    app: tauri::AppHandle,
    bridge: tauri::State<'_, Bridge>,
    channel: Channel<ViewMsg>,
) {
    bridge.closes_with(Box::new(move || app.exit(0)));
    bridge.subscribe(Box::new(move |msg| channel.send(msg.clone()).is_ok()));
}

/// `chat_slice` for the page. Off the main thread, as it waits for the loop.
#[tauri::command(async)]
pub fn chat_slice(
    bridge: tauri::State<'_, Bridge>,
    agent: String,
    from: u32,
    count: u32,
) -> chat::Slice {
    bridge.chat_slice(AgentId(agent), from, count)
}

/// `act` for the page.
#[tauri::command]
pub fn act(bridge: tauri::State<'_, Bridge>, act: Act) {
    bridge.act(act);
}

/// The views as last sent to the page.
#[derive(Default)]
struct Sent {
    host: Option<HostView>,
    side: Option<side::Side>,
    chat: Option<chat::Chat>,
    page: Option<page::Page>,
    home: Option<home::Home>,
}

struct Loop {
    host: Host,
    state: State,
    shown: Shown,
    subscriber: Option<Subscriber>,
    close_window: Option<CloseWindow>,
    sent: Sent,
}

impl Loop {
    fn new(host: Host) -> Self {
        Self {
            host,
            state: State::default(),
            shown: Shown::default(),
            subscriber: None,
            close_window: None,
            sent: Sent::default(),
        }
    }

    fn run(mut self, items: Receiver<Input>) {
        'open: while let Ok(first) = items.recv() {
            // What is already waiting shares one update of the page.
            for item in std::iter::once(first).chain(items.try_iter()) {
                if matches!(item, Input::Close) {
                    break 'open;
                }
                let before = self.host.target().clone();
                self.handle(item);
                if *self.host.target() != before {
                    // Nothing of the last project may show up in the next one.
                    self.state.clear();
                    self.shown = Shown::default();
                }
            }
            self.publish();
        }
        drop(items);
        self.host.close();
    }

    fn handle(&mut self, item: Input) {
        match item {
            Input::Core { connection, report } => {
                if let Some(msg) = self.host.receive(connection, report) {
                    self.receive(msg);
                }
            }
            Input::Subscribe(subscriber) => {
                self.subscriber = Some(subscriber);
                self.sent = Sent::default();
            }
            Input::ClosesWith(close) => self.close_window = Some(close),
            Input::ChatSlice {
                agent,
                from,
                count,
                reply,
            } => {
                // An error means the page no longer waits for it.
                let _ = reply.send(chat::slice(&self.state, &agent, from, count));
            }
            Input::Act(act) => {
                let host = self.host.view();
                for effect in act::perform(act, &self.state, host, &mut self.shown) {
                    match effect {
                        Effect::Send(command) => self.command(command),
                        Effect::Open(target) => self.host.open(target),
                        Effect::Tell(answer) => self.tell(ViewMsg::Answer(answer)),
                        Effect::Close => {
                            if let Some(close) = &self.close_window {
                                close();
                            }
                        }
                    }
                }
            }
            Input::Close => {}
        }
    }

    fn receive(&mut self, msg: ServerMsg) {
        let answer = match &msg {
            ServerMsg::Event { event, .. } => view::answer(event),
            _ => None,
        };
        match self.state.receive(msg) {
            Received::Applied => {
                if let Some(answer) = answer {
                    self.tell(ViewMsg::Answer(answer));
                }
            }
            Received::Ignored => {}
            Received::Resync => self.command(Command::App(AppCommand::Resync)),
        }
    }

    fn command(&mut self, command: Command) {
        if !self.host.send(command) {
            self.tell(ViewMsg::Answer(Answer::Failed {
                message: "Not connected yet, so nothing was sent.".into(),
            }));
        }
    }

    /// Sends the views that changed since the page last got them.
    fn publish(&mut self) {
        if self.subscriber.is_none() {
            return;
        }
        let mut news = Vec::new();
        let host = self.host.view().clone();
        news.extend(changed(&mut self.sent.host, host).map(ViewMsg::Host));
        if self.state.is_ready() {
            let (state, shown, sent) = (&self.state, &self.shown, &mut self.sent);
            news.extend(changed(&mut sent.home, home::home(state, shown)).map(ViewMsg::Home));
            news.extend(changed(&mut sent.side, side::side(state, shown)).map(ViewMsg::Side));
            news.extend(changed(&mut sent.chat, chat::chat(state, shown)).map(ViewMsg::Chat));
            news.extend(changed(&mut sent.page, page::page(state, shown)).map(ViewMsg::Page));
        }
        for msg in news {
            self.tell(msg);
        }
    }

    fn tell(&mut self, msg: ViewMsg) {
        if self.subscriber.as_ref().is_some_and(|send| !send(&msg)) {
            self.subscriber = None;
        }
    }
}

/// `now`, if it is not what was sent last.
fn changed<T: Clone + PartialEq>(last: &mut Option<T>, now: T) -> Option<T> {
    if last.as_ref() == Some(&now) {
        return None;
    }
    *last = Some(now.clone());
    Some(now)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use ts_rs::{Config, TS};

    use super::*;

    fn files(dir: &Path) -> BTreeMap<String, String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return BTreeMap::new();
        };
        entries
            .map(|entry| {
                let path = entry.expect("entry").path();
                let name = path.file_name().expect("name").to_string_lossy();
                let text = std::fs::read_to_string(&path).expect("a text file");
                (name.into_owned(), text)
            })
            .collect()
    }

    /// The page is type-checked against `ui/src/gen`. If those files lag behind, the page
    /// compiles and then gets something else at run time.
    #[test]
    fn the_generated_types_are_up_to_date() {
        let fresh = tempfile::tempdir().expect("temp dir");
        let config = Config::new().with_out_dir(fresh.path());
        ViewMsg::export_all(&config).expect("export ViewMsg");
        chat::Slice::export_all(&config).expect("export Slice");
        Act::export_all(&config).expect("export Act");

        let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src/gen");
        let now = files(fresh.path());
        if std::env::var_os("UPDATE_TYPES").is_some() {
            let _ = std::fs::remove_dir_all(&kept);
            std::fs::create_dir_all(&kept).expect("create ui/src/gen");
            for (name, text) in &now {
                std::fs::write(kept.join(name), text).expect("write a type");
            }
        }
        assert!(
            files(&kept) == now,
            "ui/src/gen is out of date: run `UPDATE_TYPES=1 cargo test -p dovetail-gui types`"
        );
    }
}
