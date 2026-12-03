//! Task #75: Obsidian-style fuzzy command palette opened by `:` in Normal mode.

mod support;

use dovetail_api::{
    Command,
    agents::agent::AgentCommand,
    tracking::effort::{EffortCommand, EffortKind, NewEffort},
};
use dovetail_tui::Mode;
use support::*;

#[test]
fn colon_opens_command_palette_overlay_with_preview_and_key_hints() {
    let mut app = app_with(world());
    assert_eq!(app.mode(), Mode::Normal);

    app.on_key(key(':'), 0);
    assert_eq!(app.mode(), Mode::Command);

    let screen = render(&mut app, 120, 34);
    assert!(
        screen.contains("Commands"),
        "palette title should appear:\n{screen}"
    );
    assert!(
        screen.contains("Command"),
        "right-hand preview pane should appear:\n{screen}"
    );
    assert!(
        screen.contains("COMMAND"),
        "status bar should show COMMAND mode:\n{screen}"
    );

    // Esc closes the palette and returns to Normal mode.
    app.on_key(esc(), 10);
    assert_eq!(app.mode(), Mode::Normal);
    let closed = render(&mut app, 120, 34);
    assert!(
        !closed.contains("Commands"),
        "palette should close on Esc:\n{closed}"
    );
}

#[test]
fn fuzzy_filtering_and_enter_runs_no_arg_command_immediately() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    // Fuzzy-match "activity" via its name/description.
    type_keys(&mut app, "activ");
    let screen = render(&mut app, 120, 34);
    assert!(
        screen.contains("activity"),
        "fuzzy filter should match activity:\n{screen}"
    );
    assert!(
        screen.contains("No arguments"),
        "preview should indicate no arguments:\n{screen}"
    );

    app.on_key(enter(), 100);
    assert_eq!(app.mode(), Mode::Normal);
    let after = render(&mut app, 120, 34);
    assert!(
        !after.contains("Commands"),
        "palette should close after executing:\n{after}"
    );
    assert!(
        after.contains("activity"),
        "activity view should open in main region:\n{after}"
    );
}

#[test]
fn selecting_arg_command_opens_labelled_prompt_and_submitting_executes_it() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    // Fuzzy-match `effort new`.
    type_keys(&mut app, "effnew");
    let screen = render(&mut app, 120, 34);
    assert!(
        screen.contains("effort new"),
        "fuzzy filter should match effort new:\n{screen}"
    );
    assert!(
        screen.contains("Takes arguments"),
        "preview should indicate the command takes arguments:\n{screen}"
    );

    // Enter closes the palette and opens the labelled 1-line argument prompt.
    app.on_key(enter(), 100);
    assert_eq!(app.mode(), Mode::Insert);
    let prompted = render(&mut app, 120, 34);
    assert!(
        !prompted.contains("Commands"),
        "palette should be closed:\n{prompted}"
    );
    assert!(
        prompted.contains("New effort (<name> [--kind <kind>] [goal]) ›"),
        "labelled 1-line prompt should appear:\n{prompted}"
    );

    // Submitting the prompt runs `EffortNew` with the entered arguments.
    type_keys(&mut app, "auth --kind fix Fix login");
    app.on_key(enter(), 200);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Create(NewEffort {
            name: "auth".into(),
            kind: EffortKind::Fix,
            question_or_goal: "Fix login".into(),
        }))]
    );
}

#[test]
fn typing_command_with_args_directly_in_palette_executes_immediately() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    type_keys(&mut app, "effort new payments Ship checkout");
    app.on_key(enter(), 100);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Create(NewEffort {
            name: "payments".into(),
            kind: EffortKind::Feature,
            question_or_goal: "Ship checkout".into(),
        }))]
    );

    // Direct `:spawn <name> <brief>` also executes directly without opening the prompt.
    app.on_key(key(':'), 200);
    type_keys(&mut app, "spawn scratch quick spike");
    app.on_key(enter(), 300);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.take_commands().iter().any(|c| matches!(
        c,
        Command::Agent(AgentCommand::NewSlice { name, brief, .. })
            if name == "scratch" && brief == "quick spike"
    )));
}

#[test]
fn navigating_with_ctrl_j_and_pressing_enter_runs_highlighted_item() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    // Filter to quit / quit! so navigating picks the second match.
    type_keys(&mut app, "quit");
    app.on_key(ctrl('j'), 50);
    app.on_key(enter(), 60);
    // Second match is `quit!`, which force-quits even while a turn is running.
    assert!(app.should_quit());
}
