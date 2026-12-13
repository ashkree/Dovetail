//! Coordinator handoff and fresh-session commands in the UI (`:handoff`, `:fresh`, `/handoff`,
//! `/fresh`, and clean quit).

mod support;

use dovetail_api::{
    Command, Event, ServerMsg, Snapshot,
    agents::agent::{AgentKind, AgentStatus},
    agents::conversation::{Attachment, ConversationCommand, ImageType},
    agents::journal::{JournalCommand, JournalEvent, JournalState},
    app::{AppEvent, Paste},
};
use support::*;

/// The b.png world with every session idle (so `:q` quits cleanly).
fn idle_world() -> Snapshot {
    let mut snap = world();
    for a in &mut snap.agents {
        a.status = AgentStatus::Idle;
    }
    snap.journal = Some(JournalState { closing: false });
    snap
}

/// Runs a `:` command line and returns the commands it produced.
fn run(app: &mut dovetail_tui::App, line: &str) -> Vec<Command> {
    type_keys(app, &format!(":{line}"));
    app.on_key(enter(), 40);
    app.take_commands()
}

#[test]
fn quitting_when_idle_quits_cleanly_even_with_handoff_state() {
    let mut app = app_with(idle_world());
    assert_eq!(run(&mut app, "q"), vec![]);
    assert!(app.should_quit());
}

#[test]
fn quitting_during_a_running_handoff_turn_asks_only_about_the_running_turn() {
    let mut app = app_with(world());
    let seq = app.snapshot().seq + 1;
    app.on_server(ServerMsg::Event {
        seq,
        event: Event::Journal(JournalEvent::Changed(JournalState { closing: true })),
    });
    run(&mut app, "q");
    let screen = render(&mut app, 120, 30);
    assert!(!screen.contains("Close the day?"));
    assert!(screen.contains("A turn is running. Quit anyway? (y/n)"));
    press(&mut app, "y");
    assert!(app.should_quit());
}

#[test]
fn colon_eod_is_an_unknown_command() {
    use dovetail_tui::keymap::command::{COMMANDS, CommandError, parse};

    assert!(COMMANDS.iter().all(|&(name, _)| name != "eod"));
    assert_eq!(parse("eod"), Err(CommandError::Unknown("eod".into())));
    assert_eq!(
        parse("eod").unwrap_err().to_string(),
        "unknown command :eod"
    );

    // In the fuzzy command palette, typing `:eod` never offers a retired `:eod` command
    // (it only fuzzy-matches unrelated descriptions).
    let mut app = app_with(idle_world());
    type_keys(&mut app, ":eod");
    let screen = render(&mut app, 120, 30);
    assert!(!screen.contains(":eod"), "{screen}");
}

#[test]
fn fresh_asks_the_core_for_a_mid_day_fresh_start() {
    let mut app = app_with(idle_world());
    assert_eq!(
        run(&mut app, "handoff"),
        vec![Command::Journal(JournalCommand::Handoff)]
    );
}

#[test]
fn fresh_asks_the_core_for_a_new_session_with_no_handoff() {
    let mut app = app_with(idle_world());
    assert_eq!(
        run(&mut app, "fresh"),
        vec![Command::Journal(JournalCommand::FreshSession)]
    );
}

/// Opens the coordinator's chat bar, types `text` and presses Enter.
fn chat_line(app: &mut dovetail_tui::App, text: &str) -> Vec<Command> {
    type_keys(app, " c");
    press(app, "i");
    type_keys(app, &format!("{text} "));
    app.on_key(enter(), 500);
    app.take_commands()
}

#[test]
fn slash_handoff_and_slash_fresh_run_the_commands_and_are_never_sent() {
    let mut app = app_with(idle_world());
    assert_eq!(
        chat_line(&mut app, "/handoff"),
        vec![Command::Journal(JournalCommand::Handoff)]
    );
    let mut app = app_with(idle_world());
    assert_eq!(
        chat_line(&mut app, "/fresh"),
        vec![Command::Journal(JournalCommand::FreshSession)]
    );
}

#[test]
fn slash_fresh_with_trailing_text_is_refused_and_the_text_stays_in_the_bar() {
    let mut app = app_with(idle_world());
    assert_eq!(chat_line(&mut app, "/fresh now"), vec![]);
    assert_eq!(
        app.note(),
        Some("/fresh takes nothing after it; nothing was sent")
    );
    assert_eq!(app.mode(), dovetail_tui::keymap::mode::Mode::Insert);
    assert!(render(&mut app, 120, 30).contains("/fresh now"));
}

#[test]
fn with_a_slice_focused_both_commands_send_nothing_and_say_why() {
    let mut app = app_with(idle_world());
    select(&mut app, "slice-4");
    assert_eq!(run(&mut app, "handoff"), vec![]);
    assert_eq!(
        app.note(),
        Some("`:handoff` and `:fresh` act on the coordinator, an effort lead or Home")
    );
    assert_eq!(run(&mut app, "fresh"), vec![]);

    let mut app = app_with(idle_world());
    select(&mut app, "slice-4");
    press(&mut app, "i");
    type_keys(&mut app, "/fresh ");
    app.on_key(enter(), 500);
    assert_eq!(app.take_commands(), vec![]);
    assert_eq!(
        app.note(),
        Some("`:handoff` and `:fresh` act on the coordinator, an effort lead or Home")
    );
}

/// The core's answer to a Ctrl-V: one small PNG for `who`.
fn paste_image(app: &mut dovetail_tui::App, who: &str) {
    app.on_key(ctrl('v'), 10);
    app.take_commands();
    let seq = app.snapshot().seq + 1;
    app.on_server(ServerMsg::Event {
        seq,
        event: Event::App(AppEvent::Pasted {
            agent: agent_id(who),
            paste: Paste::Image(Attachment {
                path: std::path::PathBuf::from("/data/attachments/1.png"),
                media_type: ImageType::Png,
                size: 24,
            }),
        }),
    });
}

#[test]
fn a_refused_slash_fresh_keeps_its_image_in_the_bar() {
    let mut app = app_with(idle_world());
    type_keys(&mut app, " c");
    press(&mut app, "i");
    type_keys(&mut app, "/fresh now");
    paste_image(&mut app, "coordinator");
    app.on_key(enter(), 500);
    assert_eq!(app.take_commands(), vec![]);
    assert!(render(&mut app, 120, 30).contains("[image 1"));
    // Sending it again, edited to a plain prompt, still carries the image.
    for _ in 0.."/fresh now".len() {
        app.on_key(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Backspace,
                crossterm::event::KeyModifiers::NONE,
            ),
            501,
        );
    }
    type_keys(&mut app, "look");
    app.on_key(enter(), 502);
    let sent = app.take_commands();
    assert!(
        matches!(&sent[..], [Command::Conversation(ConversationCommand::Prompt { text, attachments, .. })]
            if text == "look" && attachments.len() == 1),
        "{sent:?}"
    );
}

#[test]
fn a_refused_slash_fresh_with_an_image_in_a_slice_does_not_claim_it_ran() {
    let mut app = app_with(idle_world());
    select(&mut app, "slice-4");
    press(&mut app, "i");
    type_keys(&mut app, "/fresh ");
    paste_image(&mut app, "slice-4");
    app.on_key(enter(), 500);
    assert_eq!(app.take_commands(), vec![]);
    assert_eq!(
        app.note(),
        Some("`:handoff` and `:fresh` act on the coordinator, an effort lead or Home")
    );
}

/// The b.png world with the coordinator's context fill set.
fn world_at_context(pct: u8) -> Snapshot {
    let mut snap = idle_world();
    let coordinator = snap
        .agents
        .iter_mut()
        .find(|a| a.kind == AgentKind::Coordinator)
        .expect("a coordinator");
    coordinator.context_pct = Some(pct);
    snap
}

#[test]
fn the_status_bar_hints_at_fresh_above_80_percent_context() {
    let mut app = app_with(world_at_context(80));
    let at_80 = render(&mut app, 160, 30);
    assert!(at_80.contains("ctx 80%"), "{at_80}");
    assert!(!at_80.contains(":handoff"), "{at_80}");

    let mut app = app_with(world_at_context(81));
    let at_81 = render(&mut app, 160, 30);
    assert!(at_81.contains("ctx 81% :handoff"), "{at_81}");
}
