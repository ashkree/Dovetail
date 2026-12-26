//! The home screen (`docs/plan/home-screen.md`): on launch outside a project it shows a dovetail
//! joint, the recent projects (`1`-`9`) and one-key actions; `<leader>h` and `:home` show it
//! from anywhere. Its actions are the app's own (`:project add`, the switcher, the coordinator).

mod support;

use dovetail_api::{
    Command, Snapshot,
    activity::status::{UNREGISTERED_WARNING, Warning, WarningId},
    tracking::project::{ProjectCommand, ProjectId, ProjectKind, ProjectSummary},
};
use dovetail_tui::App;
use dovetail_tui::layout::region::RegionId;
use support::*;

fn code(id: &str, path: &str) -> ProjectSummary {
    ProjectSummary {
        id: ProjectId(id.into()),
        name: id.into(),
        repo_path: path.into(),
        kind: ProjectKind::Code,
        ..ProjectSummary::default()
    }
}

/// The test world with two more projects registered, a working-folder one among them.
fn registered() -> Snapshot {
    let mut snap = world();
    let open = snap.project.clone().expect("the test world has a project");
    let mut ssgit = code("ssgit", "/src/ssgit/projects/landing-page");
    ssgit.working_dir = Some("/src/ssgit".into());
    snap.projects = vec![open, ssgit, code("notes-site", "/src/notes-site")];
    snap
}

/// The same world opened in a folder that is not a project yet.
fn unregistered() -> Snapshot {
    let mut snap = registered();
    snap.warnings.push(Warning {
        id: WarningId(UNREGISTERED_WARNING.into()),
        text: "not a Dovetail project yet: :project add keeps it".into(),
    });
    snap
}

fn leader(app: &mut App, keys: &str) {
    app.on_key(key(' '), 0);
    for (i, c) in keys.chars().enumerate() {
        app.on_key(key(c), 1 + i as u64);
    }
}

fn command(app: &mut App, text: &str) {
    type_keys(app, &format!(":{text}"));
    app.on_key(enter(), 500);
}

/// Esc out of the composer the greeter opens in: Normal mode, still on the home screen.
fn normal(app: &mut App) {
    app.on_key(esc(), 0);
}

/// Whether the home screen is what the main region shows.
fn on_home(app: &mut App) -> bool {
    render(app, 120, 40).contains("Recent projects")
}

#[test]
fn it_shows_on_launch_outside_a_project_only() {
    let mut app = app_with(unregistered());
    assert!(on_home(&mut app));
    assert_eq!(app.focus(), RegionId::Main);
    let mut app = app_with(registered());
    assert!(!on_home(&mut app));
    let mut home_launch = registered();
    home_launch.project = None;
    home_launch.started_at_home = true;
    let mut app = app_with(home_launch);
    assert!(on_home(&mut app));
    assert_eq!(app.focus(), RegionId::Main);
}

#[test]
fn a_later_snapshot_does_not_bring_it_back() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    app.on_key(esc(), 1);
    assert!(!on_home(&mut app));
    app.on_server(dovetail_api::ServerMsg::Snapshot(unregistered()));
    assert!(!on_home(&mut app));
}

#[test]
fn leader_h_and_the_home_command_toggle_it() {
    let mut app = app_with(registered());
    leader(&mut app, "h");
    assert!(on_home(&mut app));
    leader(&mut app, "h");
    assert!(!on_home(&mut app));
    command(&mut app, "home");
    assert!(on_home(&mut app));
}

#[test]
fn a_digit_asks_to_open_that_recent_project() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    app.on_key(key('2'), 0);
    assert!(app.take_commands().is_empty(), "nothing before the answer");
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("Open ssgit?"), "{screen}");
    app.on_key(key('y'), 10);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("ssgit".into()),
            prompt: None,
        })]
    );
}

#[test]
fn enter_runs_the_row_under_the_cursor() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    app.on_key(key('l'), 1);
    // Three projects, then `a`: add this folder.
    type_keys(&mut app, "jjj");
    app.on_key(enter(), 100);
    assert!(matches!(
        app.take_commands().as_slice(),
        [Command::Project(ProjectCommand::Register { .. })]
    ));
}

#[test]
fn a_sends_what_project_add_sends() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    let from_home = press(&mut app, "a");
    command(&mut app, "project add");
    assert_eq!(from_home, app.take_commands());
    assert!(matches!(
        from_home.as_slice(),
        [Command::Project(ProjectCommand::Register { .. })]
    ));
}

#[test]
fn a_path_on_home_adds_a_project_without_asking_an_agent() {
    let mut app = app_with(greeter());
    normal(&mut app);
    app.on_key(key('a'), 1);
    type_keys(&mut app, "~/api");
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Register {
            path: "~/api".into()
        })]
    );
    event(&mut app, ProjectEvent::Upserted(code("api", "/src/api")));
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("api was added. Open it now?"), "{screen}");
}

#[test]
fn a_registered_folder_is_not_offered_to_add() {
    let mut app = app_with(registered());
    leader(&mut app, "h");
    let screen = render(&mut app, 120, 40);
    assert!(!screen.contains("Add this folder"), "{screen}");
    assert!(screen.contains("All projects"), "{screen}");
}

#[test]
fn n_opens_the_command_line_ready_for_a_name() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    app.on_key(key('n'), 0);
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains(":project new"), "{screen}");
}

#[test]
fn c_goes_to_the_coordinator() {
    let mut app = app_with(unregistered());
    normal(&mut app);
    app.on_key(key('c'), 0);
    assert!(!on_home(&mut app));
}

#[test]
fn home_is_full_screen_and_keeps_focus_out_of_hidden_side_panes() {
    let mut app = app_with(unregistered());
    let screen = render(&mut app, 120, 40);
    assert!(!screen.contains("screens"), "tabs bar should be hidden");
    assert!(!screen.contains("inbox"), "side top pane should be hidden");
    assert!(
        !screen.contains("tree"),
        "side bottom pane should be hidden"
    );
    assert!(!screen.contains("NORMAL"), "status bar should be hidden");

    // `h` and `l` do not move focus into hidden side panes while Home is active.
    normal(&mut app);
    app.on_key(key('l'), 0);
    assert_eq!(app.focus(), RegionId::Main);
    app.on_key(key('h'), 1);
    assert_eq!(app.focus(), RegionId::Main);

    // Prompt row still appears on `:` / `n`.
    normal(&mut app);
    app.on_key(key('n'), 2);
    let prompted = render(&mut app, 120, 40);
    assert!(prompted.contains(":project new"), "{prompted}");
    assert!(!prompted.contains("NORMAL"), "status bar stays hidden");
}

#[test]
fn snapshot_home_at_120() {
    let mut app = app_with(unregistered());
    insta::assert_snapshot!(render(&mut app, 120, 40));
}

#[test]
fn snapshot_home_when_narrow() {
    let mut app = app_with(unregistered());
    insta::assert_snapshot!(render(&mut app, 80, 24));
}

// --- the chat-first greeter (task #49) ---

use dovetail_api::{
    Event, ServerMsg,
    agents::agent::{AgentKind, AgentStatus},
    agents::conversation::{ConversationCommand, ConversationTail, EntryKind},
    journal::JournalCommand,
    tracking::project::{CrossProjectNeedsYou, CrossProjectNeedsYouKind, ProjectEvent},
};
use dovetail_tui::keymap::mode::Mode;

/// Registered projects, a Home agent with no transcript and one item waiting in `notes-site`.
fn greeter() -> Snapshot {
    let mut snap = registered();
    snap.project = None;
    snap.started_at_home = true;
    snap.agents
        .push(agent("home", AgentKind::Home, AgentStatus::Idle, None));
    snap.cross_project_needs_you = vec![CrossProjectNeedsYou {
        project_id: ProjectId("notes-site".into()),
        project_name: "notes-site".into(),
        kind: CrossProjectNeedsYouKind::Inbox,
        summary: "permission: npm test".into(),
        at_ms: NOW_MS,
    }];
    snap
}

/// The greeter after a first exchange.
fn talking() -> Snapshot {
    let mut snap = greeter();
    snap.conversations.insert(
        agent_id("home"),
        ConversationTail {
            entries: vec![
                entry(1, NOW_MS, EntryKind::User, "what is waiting on me?"),
                entry(
                    2,
                    NOW_MS,
                    EntryKind::Assistant,
                    "One permission in notes-site.",
                ),
            ],
            has_more: false,
        },
    );
    snap
}

fn event(app: &mut App, event: ProjectEvent) {
    // One test per thread, one app per test: the thread's own count is the app's next seq.
    thread_local! {
        static SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let seq = SEQ.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    app.on_server(ServerMsg::Event {
        seq,
        event: Event::Project(event),
    });
}

fn tab() -> crossterm::event::KeyEvent {
    crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Tab,
        crossterm::event::KeyModifiers::NONE,
    )
}

#[test]
fn an_empty_greeter_centres_its_composer_and_types_at_once() {
    let mut app = app_with(greeter());
    assert_eq!(app.mode(), Mode::Insert);
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("chat › dovetail"), "{screen}");
    assert!(screen.contains("d o v e t a i l"), "{screen}");
    // The composer sits in the middle of the column, not at the bottom.
    let row = screen
        .lines()
        .position(|l| l.contains("chat › dovetail"))
        .expect("a composer");
    assert!((12..28).contains(&row), "row {row}\n{screen}");
    type_keys(&mut app, "hello");
    assert!(render(&mut app, 120, 40).contains("hello"));
}

#[test]
fn the_greeter_lists_needs_you_above_the_recent_projects() {
    let mut app = app_with(greeter());
    let screen = render(&mut app, 120, 40);
    let at = |needle: &str| {
        screen
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}\n{screen}"))
    };
    assert!(at("Needs you") < at("notes-site · permission: npm test"));
    assert!(at("permission: npm test") < at("Recent projects"));
}

#[test]
fn sending_keeps_the_chat_bar_open_and_goes_to_the_home_agent() {
    let mut app = app_with(greeter());
    type_keys(&mut app, "hi");
    app.on_key(enter(), 10);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("home"),
            text: "hi".into(),
            attachments: vec![],
            effort: None,
        })]
    );
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn a_greeter_with_a_transcript_shows_it_above_a_bottom_chat_bar() {
    let mut app = app_with(talking());
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("what is waiting on me?"), "{screen}");
    assert!(screen.contains("One permission in notes-site."), "{screen}");
    assert!(
        !screen.contains("d o v e t a i l"),
        "no joint once active\n{screen}"
    );
    let last_bar = screen
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains("chat › home"))
        .map(|(i, _)| i)
        .last()
        .expect("a chat bar");
    assert!(last_bar >= 34, "bar at {last_bar}\n{screen}");
}

#[test]
fn tab_and_ctrl_h_l_switch_the_columns() {
    let mut app = app_with(talking());
    normal(&mut app);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(!render(&mut app, 120, 40).contains("▸ "));
    app.on_key(tab(), 1);
    assert!(
        render(&mut app, 120, 40).contains("▸ "),
        "cursor on the right"
    );
    app.on_key(ctrl('h'), 3);
    assert!(!render(&mut app, 120, 40).contains("▸ "));
    app.on_key(ctrl('l'), 4);
    assert!(render(&mut app, 120, 40).contains("▸ "));
    app.on_key(tab(), 5);
    assert!(!render(&mut app, 120, 40).contains("▸ "));
}

#[test]
fn going_left_to_an_empty_chat_types_at_once() {
    let mut app = app_with(greeter());
    normal(&mut app);
    assert_eq!(app.mode(), Mode::Normal);
    app.on_key(tab(), 1);
    assert_eq!(app.mode(), Mode::Normal);
    app.on_key(tab(), 2);
    assert_eq!(app.mode(), Mode::Insert);
}

#[test]
fn enter_on_a_needs_you_row_asks_to_open_its_project() {
    let mut app = app_with(greeter());
    normal(&mut app);
    app.on_key(tab(), 1);
    app.on_key(enter(), 2);
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("Open notes-site?"), "{screen}");
    app.on_key(key('y'), 3);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("notes-site".into()),
            prompt: None,
        })]
    );
}

#[test]
fn an_open_with_a_prompt_asks_first_and_forwards_the_prompt() {
    let mut app = app_with(greeter());
    event(
        &mut app,
        ProjectEvent::ConfirmOpen {
            id: ProjectId("ssgit".into()),
            name: "ssgit".into(),
            prompt: "fix the landing page".into(),
        },
    );
    normal(&mut app);
    assert!(app.take_commands().is_empty(), "nothing before the answer");
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("Open ssgit and send"), "{screen}");
    assert!(screen.contains("fix the landing page"), "{screen}");
    app.on_key(key('y'), 10);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("ssgit".into()),
            prompt: Some("fix the landing page".into()),
        })]
    );
}

#[test]
fn n_to_an_open_with_a_prompt_sends_nothing() {
    let mut app = app_with(greeter());
    event(
        &mut app,
        ProjectEvent::ConfirmOpen {
            id: ProjectId("ssgit".into()),
            name: "ssgit".into(),
            prompt: "go".into(),
        },
    );
    normal(&mut app);
    app.on_key(key('n'), 10);
    assert!(app.take_commands().is_empty());
    assert!(!app.should_quit());
}

#[test]
fn an_open_with_no_prompt_switches_without_a_modal() {
    let mut app = app_with(greeter());
    // The core opens it by itself and says so; there is nothing to ask.
    event(
        &mut app,
        ProjectEvent::Opening {
            id: ProjectId("ssgit".into()),
        },
    );
    assert!(app.should_quit());
    assert!(!render(&mut app, 120, 40).contains("Open ssgit"));
}

#[test]
fn creating_a_project_always_asks() {
    let mut app = app_with(greeter());
    event(
        &mut app,
        ProjectEvent::ConfirmCreate {
            name: "market-sizing".into(),
            kind: ProjectKind::Research,
            path: None,
        },
    );
    normal(&mut app);
    assert!(app.take_commands().is_empty());
    let screen = render(&mut app, 120, 40);
    assert!(
        screen.contains("Create research project market-sizing?"),
        "{screen}"
    );
    app.on_key(key('y'), 10);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Create {
            name: "market-sizing".into(),
            account: None,
            working_dir: None,
            repo: None,
        })]
    );
}

#[test]
fn creating_a_code_project_adds_its_folder_as_the_repo() {
    let mut app = app_with(greeter());
    event(
        &mut app,
        ProjectEvent::ConfirmCreate {
            name: "api".into(),
            kind: ProjectKind::Code,
            path: Some("/src/api".into()),
        },
    );
    normal(&mut app);
    app.on_key(key('y'), 10);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Create {
            name: "api".into(),
            account: None,
            working_dir: None,
            repo: Some("/src/api".into()),
        })]
    );
}

#[test]
fn a_project_the_greeter_added_is_announced_and_offered() {
    let mut app = app_with(greeter());
    event(
        &mut app,
        ProjectEvent::ConfirmCreate {
            name: "api".into(),
            kind: ProjectKind::Code,
            path: Some("/src/api".into()),
        },
    );
    normal(&mut app);
    app.on_key(key('y'), 10);
    app.take_commands();
    // The user types on while the core adds it: the question waits, no key answers it.
    app.on_key(key('i'), 20);
    event(&mut app, ProjectEvent::Upserted(code("api", "/src/api")));
    type_keys(&mut app, "y");
    assert!(app.take_commands().is_empty());
    normal(&mut app);
    let screen = render(&mut app, 120, 40);
    assert!(
        screen.contains("api was added. Open it now? (y/n)"),
        "{screen}"
    );
    app.on_key(key('y'), 30);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("api".into()),
            prompt: None,
        })]
    );
}

#[test]
fn home_over_an_open_project_returns_to_it_with_one_esc() {
    let mut snap = registered();
    snap.agents
        .push(agent("home", AgentKind::Home, AgentStatus::Idle, None));
    let mut app = app_with(snap);
    leader(&mut app, "h");
    assert!(on_home(&mut app));
    assert_eq!(app.mode(), Mode::Normal, "the project is one Esc away");
    app.on_key(esc(), 10);
    assert!(!on_home(&mut app));
    assert!(render(&mut app, 120, 40).contains("chat › coordinator"));
    assert!(
        app.take_commands().is_empty(),
        "the project was never stopped"
    );
}

#[test]
fn a_draft_in_the_greeter_survives_leaving_and_coming_back() {
    let mut snap = registered();
    snap.agents
        .push(agent("home", AgentKind::Home, AgentStatus::Idle, None));
    let mut app = app_with(snap);
    leader(&mut app, "h");
    app.on_key(key('i'), 10);
    type_keys(&mut app, "half a thought");
    app.on_key(esc(), 11);
    app.on_key(esc(), 12);
    assert!(!on_home(&mut app));
    leader(&mut app, "h");
    assert!(render(&mut app, 120, 40).contains("half a thought"));
}

#[test]
fn fresh_in_the_greeter_restarts_the_home_agent() {
    let mut app = app_with(talking());
    normal(&mut app);
    command(&mut app, "fresh");
    assert_eq!(
        app.take_commands(),
        vec![Command::Journal(JournalCommand::FreshAgent {
            agent: agent_id("home"),
        })]
    );
}

#[test]
fn snapshot_greeter_active_at_120() {
    let mut app = app_with(talking());
    normal(&mut app);
    insta::assert_snapshot!(render(&mut app, 120, 40));
}

fn open_ask(id: &str, prompt: &str) -> ProjectEvent {
    ProjectEvent::ConfirmOpen {
        id: ProjectId(id.into()),
        name: id.into(),
        prompt: prompt.into(),
    }
}

#[test]
fn a_question_that_arrives_while_typing_does_not_eat_keys() {
    let mut app = app_with(greeter());
    assert_eq!(app.mode(), Mode::Insert);
    type_keys(&mut app, "he");
    event(&mut app, open_ask("ssgit", "go"));
    type_keys(&mut app, "y");
    // The `y` was typed, not taken as an answer, and nothing was sent.
    assert!(app.take_commands().is_empty());
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("hey"), "{screen}");
    assert!(screen.contains("1 question from Home"), "{screen}");
    assert!(!screen.contains("Open ssgit and send"), "{screen}");
    // After Esc it is asked, and `y` answers it.
    normal(&mut app);
    assert!(render(&mut app, 120, 40).contains("Open ssgit and send"));
    app.on_key(key('y'), 20);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("ssgit".into()),
            prompt: Some("go".into()),
        })]
    );
}

#[test]
fn questions_queue_in_order_and_none_is_lost() {
    let mut app = app_with(greeter());
    normal(&mut app);
    event(&mut app, open_ask("ssgit", "first"));
    event(&mut app, open_ask("notes-site", "second"));
    assert!(render(&mut app, 120, 40).contains("first"));
    app.on_key(key('n'), 10);
    assert!(app.take_commands().is_empty());
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("second"), "{screen}");
    app.on_key(key('y'), 11);
    assert_eq!(
        app.take_commands(),
        vec![Command::Project(ProjectCommand::Open {
            id: ProjectId("notes-site".into()),
            prompt: Some("second".into()),
        })]
    );
}

#[test]
fn enter_in_the_left_column_opens_nothing() {
    let mut app = app_with(greeter());
    type_keys(&mut app, "hi");
    normal(&mut app);
    app.on_key(enter(), 5);
    assert!(app.take_commands().is_empty());
    assert!(!render(&mut app, 120, 40).contains("Open "));
}

#[test]
fn l_on_the_right_column_goes_on_to_the_layout() {
    let mut app = app_with(talking());
    normal(&mut app);
    app.on_key(key('l'), 1);
    let before = render(&mut app, 120, 40);
    assert!(before.contains("▸ "));
    // Already right: `l` is the global focus move now, not a no-op switch.
    app.on_key(key('l'), 2);
    assert!(app.take_commands().is_empty());
}

/// A registered, open project with Home shown over it.
fn home_over_project() -> App {
    let mut snap = registered();
    snap.agents
        .push(agent("home", AgentKind::Home, AgentStatus::Idle, None));
    let mut app = app_with(snap);
    leader(&mut app, "h");
    app
}

#[test]
fn a_queued_question_is_dropped_on_the_way_back_to_the_project() {
    let mut app = home_over_project();
    // The command line is open, so the question waits.
    type_keys(&mut app, ":home");
    event(&mut app, open_ask("ssgit", "go"));
    assert!(render(&mut app, 120, 40).contains("1 question from Home"));
    app.on_key(enter(), 500);
    assert!(!on_home(&mut app));
    let screen = render(&mut app, 120, 40);
    assert!(!screen.contains("and send"), "{screen}");
    assert!(!screen.contains("from Home"), "{screen}");
}

#[test]
fn a_question_that_arrives_over_a_project_is_dropped() {
    let mut app = home_over_project();
    app.on_key(esc(), 10);
    event(&mut app, open_ask("ssgit", "late"));
    let screen = render(&mut app, 120, 40);
    assert!(!screen.contains("and send"), "{screen}");
    app.on_key(key('y'), 20);
    assert!(app.take_commands().is_empty());
}

/// A question queued behind the composer goes on `interrupt`, without ever being shown.
fn drops_the_queue(interrupt: impl FnOnce(&mut App)) {
    let mut app = app_with(greeter());
    event(&mut app, open_ask("ssgit", "go"));
    assert!(render(&mut app, 120, 40).contains("1 question from Home"));
    interrupt(&mut app);
    assert!(!render(&mut app, 120, 40).contains("from Home"));
    normal(&mut app);
    assert!(!render(&mut app, 120, 40).contains("Open ssgit and send"));
}

#[test]
fn ctrl_c_drops_questions_that_are_only_queued() {
    drops_the_queue(|app| app.on_key(ctrl('c'), 10));
}

#[test]
fn sigint_drops_questions_that_are_only_queued() {
    drops_the_queue(|app| app.on_signal(dovetail_tui::app::Signal::Interrupt));
}
