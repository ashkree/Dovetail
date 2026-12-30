//! Where the page and Rust meet: the four calls the page can make, and the one loop behind them.
//!
//! Everything goes through the loop's inbox, one item at a time: the core's messages and the
//! page's calls. After each batch the views are made again, and those that changed are sent.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use dovetail_api::agent::AgentId;
use dovetail_api::app::AppCommand;
use dovetail_api::{Command, ServerMsg};
use dovetail_core::COORDINATOR;
use serde::Serialize;
use tauri::ipc::Channel;

use crate::act::{self, Act, Effect, FirstMessage, Way};
use crate::connect::{Connect, STOP_WAIT};
use crate::host::{FromCore, Host, HostView, Target};
use crate::state::{Received, State};
use crate::view::{self, Answer, Shown, chat, home, page, side};

/// How long the page has to show the question before closing, until closing again needs no answer.
/// Longer than a double click takes.
const SHOW_WAIT: Duration = Duration::from_secs(1);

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
    /// The chat of the worker on the page, which stands beside the open one.
    Beside(Option<chat::Chat>),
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
    /// The question before leaving is on the screen.
    AskShown,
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

    /// The page shows the question before leaving.
    pub fn ask_shown(&self) {
        self.put(Input::AskShown);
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
pub fn subscribe(bridge: tauri::State<'_, Bridge>, channel: Channel<ViewMsg>) {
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

/// `ask_shown` for the page.
#[tauri::command]
pub fn ask_shown(bridge: tauri::State<'_, Bridge>) {
    bridge.ask_shown();
}

/// The views as last sent to the page.
#[derive(Default)]
struct Sent {
    host: Option<HostView>,
    side: Option<side::Side>,
    chat: Option<chat::Chat>,
    beside: Option<Option<chat::Chat>>,
    page: Option<page::Page>,
    home: Option<home::Home>,
}

struct Loop {
    host: Host,
    state: State,
    shown: Shown,
    subscriber: Option<Subscriber>,
    close_window: Option<CloseWindow>,
    /// Since when the page has not shown the question before closing. It may have crashed.
    unseen: Option<Instant>,
    sent: Sent,
    /// The time the views were last made at.
    seen: Instant,
    /// Waits for the project that is being opened.
    first: Option<FirstMessage>,
}

impl Loop {
    fn new(host: Host) -> Self {
        Self {
            host,
            state: State::default(),
            shown: Shown::default(),
            subscriber: None,
            close_window: None,
            unseen: None,
            sent: Sent::default(),
            seen: Instant::now(),
            first: None,
        }
    }

    fn run(mut self, items: Receiver<Input>) {
        'open: loop {
            let first = match self.look_again() {
                Some(at) => items.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => items.recv().map_err(RecvTimeoutError::from),
            };
            let first = match first {
                Ok(first) => first,
                Err(RecvTimeoutError::Timeout) => {
                    self.publish();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            // What is already waiting shares one update of the page.
            for item in std::iter::once(first).chain(items.try_iter()) {
                if matches!(item, Input::Close) {
                    break 'open;
                }
                self.take_in(item);
            }
            self.ask_for_content();
            self.publish();
        }
        drop(items);
        self.host.close();
    }

    /// When a view changes although no message says so: words stop counting as arriving. Asked
    /// from the time of the last views, so an end that has passed since then is still due.
    fn look_again(&self) -> Option<Instant> {
        self.state.quiet_at(self.seen)
    }

    fn take_in(&mut self, item: Input) {
        let before = self.host.target().clone();
        self.handle(item);
        if *self.host.target() != before {
            // Nothing of the last project may show up in the next one, nor beside an error.
            let leaving = act::leaving(self.host.target(), self.state.snap());
            self.tell(ViewMsg::Answer(leaving));
            self.sent = Sent::default();
            self.state.clear();
            self.shown = Shown::default();
        }
        self.first_message();
    }

    /// Sends the first message once its project is open. It is taken out before anything else,
    /// so a core that ends and comes back cannot get it again.
    fn first_message(&mut self) {
        let Some(first) = self.first.take() else {
            return;
        };
        if *self.host.target() != Target::Project(first.project.clone()) {
            // The user went somewhere else.
            return;
        }
        let failed = matches!(self.host.view(), HostView::Failed { .. });
        if !failed && !self.state.is_ready() {
            self.first = Some(first);
            return;
        }
        let snap = self.state.snap();
        let there = snap.project.as_ref().is_some_and(|p| p.id == first.project);
        let coordinator = AgentId(COORDINATOR.into());
        let prompt = act::prompt(coordinator, first.text.clone(), Vec::new());
        if failed || !there || !self.host.send(prompt) {
            self.tell(ViewMsg::Answer(Answer::Draft {
                project: first.project.0,
                agent: COORDINATOR.into(),
                text: first.text,
            }));
        }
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
            Input::AskShown => self.unseen = None,
            Input::Act(Act::CloseWindow)
                if self
                    .unseen
                    .is_some_and(|since| since.elapsed() >= SHOW_WAIT) =>
            {
                tracing::warn!("closing without an answer: the page does not show the question");
                self.close_window();
            }
            Input::Act(act) => {
                let closing = act == Act::CloseWindow;
                let host = self.host.view();
                for effect in act::perform(act, &self.state, host, &mut self.shown) {
                    match effect {
                        Effect::Send(command) => self.command(command),
                        Effect::Open(target) => self.host.open(target),
                        Effect::SendFirst(message) => self.first = Some(message),
                        Effect::Tell(answer) => {
                            if closing {
                                self.unseen.get_or_insert_with(Instant::now);
                            }
                            self.tell(ViewMsg::Answer(answer));
                        }
                        Effect::Close => self.close_window(),
                    }
                }
            }
            Input::Close => {}
        }
    }

    fn close_window(&self) {
        if let Some(close) = &self.close_window {
            close();
        }
    }

    /// Asks the core for what is on the page and is not in the snapshot: a report's text.
    fn ask_for_content(&mut self) {
        if !self.state.is_ready() || !matches!(self.host.view(), HostView::Connected { .. }) {
            return;
        }
        for command in self.shown.wanted(self.state.snap()) {
            self.command(command);
        }
    }

    fn receive(&mut self, msg: ServerMsg) {
        let mut added = None;
        let answer = match &msg {
            ServerMsg::Event { event, .. } => {
                self.shown.take_in(event);
                added = self.shown.opens(event, self.state.snap());
                view::answer(event)
            }
            ServerMsg::Snapshot(_) => {
                if let Some(command) = self.shown.ask_again() {
                    self.command(command);
                }
                None
            }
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
        // Home's agent may still be writing: the yes to adding it covers leaving that too.
        if let Some(id) = added {
            let to = Way::Project { id: id.0 };
            self.handle(Input::Act(Act::LeaveAnyway { to }));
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
        self.seen = Instant::now();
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
            news.extend(
                changed(&mut sent.chat, chat::chat(state, shown, self.seen)).map(ViewMsg::Chat),
            );
            let beside = chat::beside(state, shown, self.seen);
            news.extend(changed(&mut sent.beside, beside).map(ViewMsg::Beside));
            let page = page::page(state, shown, self.host.view());
            news.extend(changed(&mut sent.page, page).map(ViewMsg::Page));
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
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use anyhow::{Result, bail};
    use dovetail_api::agent::AgentStatus;
    use dovetail_api::app::AppEvent;
    use dovetail_api::conversation::{ConversationCommand, ConversationEvent, EntryId};
    use dovetail_api::project::{ProjectEvent, ProjectId, ProjectSummary};
    use dovetail_api::{CoreLink, Event, Snapshot};
    use ts_rs::{Config, TS};

    use super::*;
    use crate::connect::Connection;
    use crate::host::Runner;

    /// Cores that send their first full state and write down each prompt they get.
    #[derive(Default)]
    struct Fakes {
        prompts: Arc<Mutex<Vec<String>>>,
        /// The last core's end of its link: taking it ends the core.
        running: Arc<Mutex<Option<Sender<ServerMsg>>>>,
        /// No core starts.
        broken: AtomicBool,
    }

    impl Connect for Fakes {
        fn join(&self, _: &Target) -> Result<Option<CoreLink>> {
            Ok(None)
        }

        fn open(&self, target: &Target) -> Result<Connection> {
            if self.broken.load(Ordering::SeqCst) {
                bail!("it is broken");
            }
            let mut snap = Snapshot::default();
            if let Target::Project(id) = target {
                let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
                snap = mock.state().clone();
                snap.project.as_mut().expect("a project").id = id.clone();
            }
            let (commands, sent) = mpsc::channel();
            let (messages, received) = mpsc::channel();
            messages.send(ServerMsg::Snapshot(snap))?;
            *self.running.lock().expect("running") = Some(messages);
            let (running, prompts) = (Arc::clone(&self.running), Arc::clone(&self.prompts));
            let target = target.clone();
            thread::spawn(move || {
                for command in sent {
                    match command {
                        Command::App(AppCommand::Quit { .. }) => {
                            running.lock().expect("running").take();
                        }
                        Command::Conversation(ConversationCommand::Prompt {
                            agent, text, ..
                        }) => {
                            let line = format!("{target:?} {}: {text}", agent.0);
                            prompts.lock().expect("prompts").push(line);
                        }
                        _ => {}
                    }
                }
            });
            Ok(Connection {
                link: CoreLink {
                    commands,
                    messages: received,
                },
                by: Runner::Window,
                stopped: Box::new(|| {}),
            })
        }
    }

    /// Hands the loop what the cores report until `done`.
    fn run(it: &mut Loop, items: &Receiver<Input>, done: impl Fn(&Loop) -> bool) {
        while !done(it) {
            let item = items.recv_timeout(Duration::from_secs(10));
            it.take_in(item.expect("a report from the core"));
        }
    }

    fn failed(it: &Loop) -> bool {
        matches!(it.host.view(), HostView::Failed { .. })
    }

    /// The one prompt besides `Act::Say`. Sent twice, or to another project, it costs money and
    /// makes agents do what nobody asked for.
    #[test]
    fn a_confirmed_first_message_goes_out_once_and_only_to_its_project() {
        let (fakes, (inbox, items)) = (Arc::new(Fakes::default()), mpsc::channel());
        let mut it = Loop::new(Host::new(Target::Home, Arc::clone(&fakes) as _, inbox));
        let (told, answers) = mpsc::channel();
        it.subscriber = Some(Box::new(move |msg| told.send(msg.clone()).is_ok()));
        let ready = |it: &Loop| it.state.is_ready();
        let open_with = |id: &str, text: &str| {
            Input::Act(Act::OpenWithMessage {
                id: id.into(),
                text: text.into(),
            })
        };
        let open = |id: &str| {
            let to = Way::Project { id: id.into() };
            Input::Act(Act::LeaveAnyway { to })
        };
        run(&mut it, &items, ready);

        // It arrives, and does not come again with a core that ends and comes back.
        it.take_in(open_with("garden", "plan the beds"));
        run(&mut it, &items, ready);
        it.state.clear();
        fakes.running.lock().expect("running").take();
        run(&mut it, &items, ready);

        // The user goes somewhere else before the project is open, and there only later.
        it.take_in(open_with("larder", "count the jars"));
        it.take_in(open("atlas"));
        run(&mut it, &items, ready);
        it.take_in(open("larder"));
        run(&mut it, &items, ready);

        // The project does not open: the message is a draft now, and stays one.
        fakes.broken.store(true, Ordering::SeqCst);
        it.take_in(open_with("shed", "sort the tools"));
        run(&mut it, &items, failed);
        fakes.broken.store(false, Ordering::SeqCst);
        it.take_in(open("shed"));
        run(&mut it, &items, ready);
        let drafts = answers.try_iter().filter_map(|msg| match msg {
            ViewMsg::Answer(Answer::Draft { project, text, .. }) => Some((project, text)),
            _ => None,
        });
        assert_eq!(
            drafts.collect::<Vec<_>>(),
            [("shed".into(), "sort the tools".into())]
        );

        // Closing waits until each core has read what it was sent.
        drop(items);
        it.host.close();
        let garden = Target::Project(ProjectId("garden".into()));
        let sent = format!("{garden:?} {COORDINATOR}: plan the beds");
        assert_eq!(*fakes.prompts.lock().expect("prompts"), [sent]);
    }

    /// The yes to Home's "add it and open it" goes there, once, and only when it was made.
    #[test]
    fn a_project_that_home_adds_opens_as_soon_as_it_is_there() {
        let (fakes, (inbox, items)) = (Arc::new(Fakes::default()), mpsc::channel());
        let mut it = Loop::new(Host::new(Target::Home, fakes, inbox));
        run(&mut it, &items, |it| it.state.is_ready());
        let yes = || {
            Input::Act(Act::CreateProject {
                name: "Garden".into(),
                research: false,
                path: None,
                open: true,
            })
        };
        let garden = ProjectSummary {
            id: ProjectId("garden".into()),
            name: "Garden".into(),
            ..ProjectSummary::default()
        };
        let made = Event::Project(ProjectEvent::Upserted(garden));
        let tell = |it: &mut Loop, event: Event| {
            let seq = it.state.snap().seq + 1;
            it.receive(ServerMsg::Event { seq, event });
        };

        // It fails, and is made by somebody else later.
        it.take_in(yes());
        let message = "no such folder".into();
        tell(&mut it, Event::App(AppEvent::CommandFailed { message }));
        assert_eq!(it.shown.opens, None);

        it.take_in(yes());
        tell(&mut it, made);
        let there = Target::Project(ProjectId("garden".into()));
        assert_eq!(*it.host.target(), there);
        drop(items);
        it.host.close();
    }

    /// Closing cuts off whoever is working, so it needs a yes. But a page that has crashed cannot
    /// ask for one, and the window must still close.
    #[test]
    fn closing_again_needs_no_answer_only_when_the_page_shows_no_question() {
        let (fakes, (inbox, items)) = (Arc::new(Fakes::default()), mpsc::channel());
        let garden = Target::Project(ProjectId("garden".into()));
        let mut it = Loop::new(Host::new(garden, fakes, inbox));
        let (close, closed) = mpsc::channel();
        it.close_window = Some(Box::new(move || close.send(()).expect("the test")));
        run(&mut it, &items, |it| it.state.is_ready());
        let press = |it: &mut Loop| it.take_in(Input::Act(Act::CloseWindow));
        let later = |it: &mut Loop| {
            it.unseen = it.unseen.and_then(|since| since.checked_sub(SHOW_WAIT));
        };

        // Shown, and answered with "stay" long ago: it asks again.
        press(&mut it);
        it.take_in(Input::AskShown);
        later(&mut it);
        press(&mut it);
        // A double click.
        press(&mut it);
        assert!(closed.try_recv().is_err());

        later(&mut it);
        press(&mut it);
        assert!(closed.try_recv().is_ok());
        drop(items);
        it.host.close();
    }

    /// The words can stop between making the views, which still say "Writing", and going to
    /// sleep. The loop must wake for that all the same, or "Writing" stays.
    #[test]
    fn words_that_end_after_the_views_are_made_are_still_looked_at() {
        let (inbox, _items) = mpsc::channel();
        let mut it = Loop::new(Host::new(Target::Home, Arc::new(Fakes::default()), inbox));
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let agent = snap.agents[0].id.clone();
        snap.agents[0].status = AgentStatus::Working;
        let seq = snap.seq + 1;
        it.receive(ServerMsg::Snapshot(snap));
        let words = ConversationEvent::AssistantDelta {
            agent,
            entry: EntryId(1),
            text: "Let me look.".into(),
        };
        let event = Event::Conversation(words);
        it.receive(ServerMsg::Event { seq, event });
        it.publish();
        thread::sleep(Duration::from_millis(1600));
        assert!(it.look_again().is_some_and(|at| at <= Instant::now()));
        it.publish();
        assert_eq!(it.look_again(), None);
    }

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
