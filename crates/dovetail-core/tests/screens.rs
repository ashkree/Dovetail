//! More than one screen on a core (ADR 0039): joining gives the whole state in order, answers
//! reach only who asked, and a joined screen cannot harm the core or the app that started it.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use common::{COORDINATOR, Harness, finished_turns, fixture, prompt, socket_call};
use dovetail_api::agent::AgentId;
use dovetail_api::app::{AppCommand, AppEvent};
use dovetail_api::conversation::{ConversationCommand, ConversationEvent};
use dovetail_api::project::{ProjectCommand, ProjectId};
use dovetail_api::task::{NewTask, TaskCommand};
use dovetail_api::{ApplyResult, Command, CoreLink, Event, ServerMsg, Snapshot, apply};
use dovetail_core::config::Config;
use dovetail_core::{AttachError, attach};
use dovetail_tools::{SocketRequest, SocketRequestBody, SocketResponseBody};

/// A joined screen, as the window keeps one.
struct Screen {
    link: CoreLink,
    snap: Snapshot,
    events: Vec<Event>,
}

impl Screen {
    fn join(h: &Harness) -> Screen {
        let link = attach(&h.socket()).expect("joined");
        let next = || link.messages.recv_timeout(Duration::from_secs(10));
        assert!(matches!(next(), Ok(ServerMsg::Hello { .. })));
        let Ok(ServerMsg::Snapshot(snap)) = next() else {
            panic!("the snapshot comes second");
        };
        Screen {
            link,
            snap,
            events: Vec::new(),
        }
    }

    fn send(&self, command: Command) {
        self.link.commands.send(command).expect("the core runs");
    }

    fn take(&mut self, wait: Duration) {
        match self.link.messages.recv_timeout(wait) {
            Ok(ServerMsg::Event { seq, event }) => {
                self.events.push(event.clone());
                assert_eq!(
                    apply(&mut self.snap, seq, event),
                    ApplyResult::Applied,
                    "no gap and nothing twice"
                );
            }
            Ok(ServerMsg::Snapshot(snap)) => self.snap = snap,
            _ => {}
        }
    }

    fn wait_for(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.take(Duration::from_millis(50));
        }
    }

    fn failures(&self) -> Vec<&str> {
        let message = |e| match e {
            &Event::App(AppEvent::CommandFailed { ref message }) => Some(message.as_str()),
            _ => None,
        };
        self.events.iter().filter_map(message).collect()
    }
}

/// Folds what arrives on both screens until they show the same state.
fn same_state(h: &mut Harness, screen: &mut Screen) {
    let state = |s: &Snapshot| Snapshot {
        seq: 0,
        now_ms: 0,
        ..s.clone()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        h.drain(Duration::from_millis(100));
        screen.take(Duration::from_millis(100));
        if state(&h.snap) == state(&screen.snap) {
            return;
        }
        if Instant::now() > deadline {
            assert_eq!(state(&h.snap), state(&screen.snap));
        }
    }
}

fn add_task(title: &str, notes: String) -> Command {
    Command::Task(TaskCommand::Create(NewTask {
        title: title.into(),
        notes,
        p_level: None,
        bucket: None,
        follow_up_of: None,
        pr: None,
        related: Vec::new(),
        effort: None,
        criterion: None,
    }))
}

#[test]
fn a_joined_screen_gets_the_whole_state_and_only_its_own_answers() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    prompt(&h, "before anyone joined");
    h.wait_for("the turn", |s| finished_turns(s) == 1);

    let mut screen = Screen::join(&h);
    assert!(!screen.snap.conversations.is_empty());
    same_state(&mut h, &mut screen);

    // Either may write; both see it.
    screen.send(add_task("From the window", String::new()));
    h.wait_for("its task", |s| s.tasks.len() == 1);
    h.send(add_task("From the terminal", String::new()));
    screen.wait_for("both tasks", |s| s.snap.tasks.len() == 2);

    // One answer that comes at once, one from a background job, one that adds to the state.
    let coordinator = AgentId(COORDINATOR.into());
    screen.send(Command::Conversation(ConversationCommand::RunShell {
        agent: AgentId("nobody".into()),
        command: "true".into(),
    }));
    screen.send(Command::Conversation(ConversationCommand::Load {
        agent: coordinator.clone(),
        before: None,
    }));
    screen.send(Command::Conversation(ConversationCommand::ListPaths {
        agent: coordinator,
        dir: Some(String::new()),
    }));
    let listed = |e: &Event| {
        matches!(
            e,
            Event::Conversation(ConversationEvent::PathsListed { .. })
        )
    };
    let page = |e: &Event| matches!(e, Event::Conversation(ConversationEvent::Page { .. }));
    screen.wait_for("the paths", |s| s.events.iter().any(listed));
    assert!(screen.events.iter().any(page));
    assert_eq!(screen.failures().len(), 1);

    // What belongs to the app that started the core is refused, and says so.
    for refused in [
        Command::App(AppCommand::OpenEditor { path: "/".into() }),
        Command::App(AppCommand::TakeOver {
            agent: AgentId(COORDINATOR.into()),
        }),
        Command::Project(ProjectCommand::Open {
            id: ProjectId("other".into()),
            prompt: None,
        }),
    ] {
        let before = screen.failures().len();
        screen.send(refused);
        screen.wait_for("a refusal", |s| s.failures().len() > before);
    }
    h.drain(Duration::from_millis(200));
    assert!(!h.events.iter().any(|e| listed(e) || page(e)));
    assert_eq!((h.failures.len(), h.lent, h.returned.len()), (0, 0, 0));

    // `Quit` only leaves, and so does closing the window.
    screen.send(Command::App(AppCommand::Quit { end_sessions: true }));
    let gone = Instant::now() + Duration::from_secs(10);
    while screen
        .link
        .messages
        .recv_timeout(Duration::from_secs(1))
        .is_ok()
    {
        assert!(Instant::now() < gone, "the link ends");
    }
    drop(Screen::join(&h));
    let mut screen = Screen::join(&h);
    h.send(add_task("Still here", String::new()));
    h.wait_for("the third task", |s| s.tasks.len() == 3);
    same_state(&mut h, &mut screen);

    // The core's end is the link's end.
    h.quit();
    while screen
        .link
        .messages
        .recv_timeout(Duration::from_secs(5))
        .is_ok()
    {}
    assert!(screen.link.messages.recv().is_err());
}

#[test]
fn a_screen_that_stops_reading_is_dropped_and_the_core_goes_on() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let mut stuck = UnixStream::connect(h.socket()).expect("connect");
    let request = SocketRequest {
        id: 1,
        body: SocketRequestBody::Attach {
            build: dovetail_api::BUILD.into(),
        },
    };
    let line = serde_json::to_string(&request).expect("encode");
    writeln!(stuck, "{line}").expect("write");
    let mut reader = BufReader::new(stuck.try_clone().expect("clone"));
    let mut welcome = String::new();
    reader.read_line(&mut welcome).expect("joined");

    // More than may wait for it.
    for n in 1..=24 {
        h.send(add_task("Big", "x".repeat(1024 * 1024)));
        h.wait_for("the task", |s| s.tasks.len() == n);
    }
    // It was cut off: what is left in the socket is far less than what was sent.
    stuck
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).expect("the connection ends");
    assert!(rest.len() < 24 * 1024 * 1024);
    prompt(&h, "still working?");
    h.wait_for("a turn", |s| finished_turns(s) == 1);
    h.quit();
}

#[test]
fn a_different_build_is_refused() {
    let h = Harness::start(fixture("plain_turn"), true, Config::default());
    let attach_as = |build: &str| SocketRequestBody::Attach {
        build: build.into(),
    };
    assert_eq!(
        socket_call(&h.socket(), attach_as("another")),
        SocketResponseBody::OtherBuild
    );
    h.quit();

    // A core from before screens could join does not know the request.
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("old.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind");
    let old = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).expect("read");
        let reply = r#"{"id":0,"body":{"kind":"error","message":"bad request: unknown variant"}}"#;
        writeln!(&stream, "{reply}").expect("write");
    });
    let refused = attach(&socket).expect_err("refused");
    assert!(matches!(refused, AttachError::OtherBuild), "{refused}");
    old.join().expect("old core");
}
