//! The Home greeter end to end (`docs/plan/chat-greeter.md` Stage 4): the real core on a fake
//! driver, wired to the TUI drawn off screen, with the tool calls a Home session makes sent
//! over its socket.

#[path = "../../dovetail-core/tests/common/mod.rs"]
mod common;
#[path = "../../dovetail-tui/tests/support/mod.rs"]
mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{result_text, socket_call, test_paths, tool};
use dovetail_api::activity::inbox::{InboxId, InboxItem, InboxKind};
use dovetail_api::agent::HOME_AGENT;
use dovetail_api::agents::agent::AgentId;
use dovetail_api::app::AppCommand;
use dovetail_api::{Command, CoreLink};
use dovetail_core::config::Config;
use dovetail_core::db::Db;
use dovetail_core::paths::Paths;
use dovetail_core::projects::{self, Resolution};
use dovetail_core::{CoreHandle, CoreOptions, Drivers};
use dovetail_driver::FakeDriver;
use dovetail_tui::App;
use dovetail_tui::layout::region::BufferKind;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use support::{NOW_MS, enter, esc, key, render, type_keys};
use tempfile::TempDir;

/// One run of `dovetail`: a core and the app drawn over it.
struct Run {
    app: App,
    link: CoreLink,
    core: CoreHandle,
    driver: Arc<FakeDriver>,
    /// Every command the app sent, in order.
    sent: Vec<Command>,
}

impl Run {
    fn start(
        paths: &Paths,
        resolution: Resolution,
        initial_prompt: Option<String>,
        reply: &str,
    ) -> Self {
        let lines = [
            json!({"type": "system", "subtype": "init", "session_id": "s", "cwd": "/tmp",
                   "permissionMode": "dontAsk"}),
            json!({"type": "assistant", "parent_tool_use_id": null,
                   "message": {"id": "m1", "content": [{"type": "text", "text": reply}]}}),
            json!({"type": "result", "subtype": "success", "is_error": false, "result": reply,
                   "total_cost_usd": 0.01}),
        ]
        .map(|v: Value| v.to_string())
        .join("\n");
        let driver = Arc::new(FakeDriver::from_ndjson(&lines).expect("fixture"));
        let options = CoreOptions {
            drivers: Drivers::single(driver.clone()),
            exe: "/usr/bin/dovetail".into(),
            tasks_dir: Some(paths.data.join("claude-tasks")),
            editor: None,
            claude: None,
            processes: None,
            memory_caps: false,
            check_claude: false,
            scopes: None,
            upgrade: None,
            opener: None,
            gh: None,
            launch_cwd: None,
            initial_prompt,
            turn_timeouts: Default::default(),
            systemctl: None,
            systemctl_timeout: None,
        };
        let (link, core) =
            dovetail_core::spawn(resolution, paths.clone(), Config::default(), options)
                .expect("spawn core");
        let mut app = App::new(TimeZone::UTC);
        app.set_now(NOW_MS);
        let mut run = Self {
            app,
            link,
            core,
            driver,
            sent: Vec::new(),
        };
        // Hello, then the first snapshot.
        for _ in 0..2 {
            let msg = run
                .link
                .messages
                .recv_timeout(Duration::from_secs(5))
                .expect("first messages");
            run.app.on_server(msg);
        }
        run.flush();
        run
    }

    fn screen(&mut self) -> String {
        render(&mut self.app, 120, 40)
    }

    /// Sends the core what the app asked for.
    fn flush(&mut self) {
        for command in self.app.take_commands() {
            self.sent.push(command.clone());
            // After a switch the core has gone.
            let _ = self.link.commands.send(command);
        }
    }

    fn wait(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}\n{}",
                self.screen()
            );
            if let Ok(msg) = self.link.messages.recv_timeout(Duration::from_millis(20)) {
                self.app.on_server(msg);
                self.flush();
            }
        }
    }

    fn wait_screen(&mut self, needle: &str) {
        self.wait(needle, |run| run.screen().contains(needle));
    }

    fn press(&mut self, event: crossterm::event::KeyEvent) {
        self.app.on_key(event, 1_000);
        self.flush();
    }

    /// A tool call from the Home session, over its socket.
    fn home_tool(&self, paths: &Paths, name: &str, args: Value) {
        let socket = home_socket(&paths.runtime);
        let call = dovetail_tools::Tool::parse(name, args).expect("a tool call");
        let (text, is_error) = result_text(socket_call(&socket, tool(HOME_AGENT, call)));
        assert!(!is_error, "{name}: {text}");
    }

    /// Waits for the core to stop by itself after a switch.
    fn stopped(self) -> (Option<String>, Option<String>) {
        let switch = (self.core.switch_requested(), self.core.switch_prompt());
        assert!(self.core.wait(Duration::from_secs(10)), "the core stops");
        switch
    }

    /// What the event loop sends when the user quits.
    fn quit(self) {
        let quit = Command::App(AppCommand::Quit { end_sessions: true });
        self.link.commands.send(quit).expect("send quit");
        assert!(self.core.wait(Duration::from_secs(10)), "the core stops");
    }
}

fn home_socket(runtime: &std::path::Path) -> PathBuf {
    std::fs::read_dir(runtime)
        .expect("runtime dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("home-") && n.ends_with(".sock"))
        })
        .expect("home socket")
}

/// Two registered projects, each with a question waiting.
fn two_projects() -> (TempDir, TempDir, Paths) {
    let dir = tempfile::tempdir().expect("temp dir");
    // Unix socket paths are short.
    let run = tempfile::Builder::new()
        .prefix("dvt.")
        .tempdir_in("/tmp")
        .expect("runtime dir");
    let mut paths = test_paths(dir.path());
    paths.runtime = run.path().to_path_buf();
    let registry = Db::open(&paths, None).expect("registry");
    for (id, name, question, at_ms) in [
        ("alpha", "Alpha", "Ship it?", 1_000),
        ("beta", "Beta", "Which API?", 2_000),
    ] {
        registry
            .register_research(id.into(), name.into())
            .wait()
            .expect("register");
        Db::open(&paths, Some(id))
            .expect("project db")
            .insert_inbox(InboxItem {
                options: Vec::new(),
                round: None,
                title: None,
                id: InboxId(1),
                agent: AgentId("coordinator".into()),
                at_ms,
                kind: InboxKind::Question {
                    text: question.into(),
                },
            })
            .wait()
            .expect("inbox item");
    }
    (dir, run, paths)
}

fn registered(paths: &Paths, id: &str) -> Resolution {
    let registry = Db::open(paths, None).expect("registry");
    Resolution::Registered(projects::open(&registry, id).expect("registered project"))
}

/// The greeter over [`two_projects`], in Normal mode so the Home agent's questions are asked.
fn greeter(paths: &Paths) -> Run {
    let mut home = Run::start(paths, Resolution::Home, None, "");
    home.press(esc());
    home
}

fn create_gamma(home: &mut Run, paths: &Paths) {
    let create = json!({"name": "Gamma", "kind": "research"});
    home.home_tool(paths, "home_create_project", create);
    home.wait_screen("Create research project Gamma?");
}

fn ask_to_open_alpha(home: &mut Run, paths: &Paths) {
    let open = json!({"id": "alpha", "prompt": "Ship the release"});
    home.home_tool(paths, "home_open_project", open);
    home.wait_screen("Open Alpha and send");
    assert!(!home.app.should_quit());
}

#[test]
fn needs_you_spans_projects() {
    let (_dir, _run, paths) = two_projects();
    let mut home = Run::start(&paths, Resolution::Home, None, "");
    home.wait_screen("Alpha · Ship it?");
    home.wait_screen("Beta · Which API?");
    home.quit();
}

#[test]
fn no_session_starts_before_the_first_prompt() {
    let (_dir, _run, paths) = two_projects();
    let mut home = Run::start(&paths, Resolution::Home, None, "Alpha is waiting.");
    home.wait_screen("Alpha · Ship it?");
    assert!(home.driver.started_specs().is_empty(), "lazy start");
    type_keys(&mut home.app, "what waits?");
    home.press(enter());
    home.wait_screen("Alpha is waiting.");
    assert_eq!(home.driver.started_specs().len(), 1);
    home.quit();
}

#[test]
fn declining_a_create_makes_nothing() {
    let (_dir, _run, paths) = two_projects();
    let mut home = greeter(&paths);
    create_gamma(&mut home, &paths);
    let before = home.sent.len();
    home.press(key('n'));
    assert_eq!(home.sent.len(), before);
    assert!(!home.screen().contains("Create research project Gamma?"));
    home.quit();
}

#[test]
fn accepting_a_create_registers_the_project() {
    let (_dir, _run, paths) = two_projects();
    let mut home = greeter(&paths);
    create_gamma(&mut home, &paths);
    home.press(key('y'));
    home.wait("Gamma to be registered", |_| {
        let registry = Db::open(&paths, None).expect("registry");
        projects::open(&registry, "gamma").is_ok()
    });
    home.quit();
}

#[test]
fn declining_an_open_with_a_prompt_stays_in_home() {
    let (_dir, _run, paths) = two_projects();
    let mut home = greeter(&paths);
    ask_to_open_alpha(&mut home, &paths);
    let before = home.sent.len();
    home.press(key('n'));
    assert_eq!(home.sent.len(), before, "no open, switch or prompt");
    assert!(!home.screen().contains("Open Alpha and send"));
    assert_eq!(home.app.main_buffer(), BufferKind::Home);
    assert!(!home.app.should_quit());
    assert_eq!(home.core.switch_requested(), None);
    assert_eq!(home.core.switch_prompt(), None);
    assert!(home.driver.started_specs().is_empty());
    home.quit();
}

#[test]
fn accepting_an_open_with_a_prompt_restarts_in_the_project_and_sends_it() {
    let (_dir, _run, paths) = two_projects();
    let mut home = greeter(&paths);
    ask_to_open_alpha(&mut home, &paths);
    home.press(key('y'));
    home.wait("the switch", |run| run.app.should_quit());
    let (switch, prompt) = home.stopped();
    assert_eq!(switch.as_deref(), Some("alpha"));

    // The restart, as `dovetail project alpha`: no greeter, and the prompt is sent.
    let mut alpha = Run::start(&paths, registered(&paths, "alpha"), prompt, "Shipping.");
    alpha.wait_screen("Ship the release");
    alpha.wait_screen("Shipping.");
    assert_ne!(alpha.app.main_buffer(), BufferKind::Home);
    assert_eq!(alpha.driver.started_specs().len(), 1);
    alpha.quit();
}

#[test]
fn leader_h_then_esc_returns_to_the_running_project() {
    let (_dir, _run, paths) = two_projects();
    let prompt = Some("Ship the release".to_owned());
    let mut alpha = Run::start(&paths, registered(&paths, "alpha"), prompt, "Shipping.");
    alpha.wait_screen("Shipping.");
    alpha.press(esc());
    let before = alpha.sent.len();
    alpha.press(key(' '));
    alpha.press(key('h'));
    assert_eq!(alpha.app.main_buffer(), BufferKind::Home);
    alpha.press(esc());
    assert_ne!(alpha.app.main_buffer(), BufferKind::Home);
    assert!(alpha.screen().contains("Shipping."));
    assert_eq!(alpha.sent.len(), before, "nothing was stopped or started");
    assert_eq!(alpha.driver.started_specs().len(), 1);
    alpha.quit();
}

#[test]
fn an_open_with_no_prompt_switches_at_once() {
    let (_dir, _run, paths) = two_projects();
    let mut home = Run::start(&paths, Resolution::Home, None, "");
    home.home_tool(&paths, "home_open_project", json!({"id": "beta"}));
    home.wait("the switch", |run| run.app.should_quit());
    assert!(!home.screen().contains("Open Beta"), "no question");
    let (switch, prompt) = home.stopped();
    assert_eq!((switch.as_deref(), prompt), (Some("beta"), None));
}
