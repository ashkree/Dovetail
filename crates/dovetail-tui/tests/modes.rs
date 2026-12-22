//! The mode state machine (Normal, Insert, Command) driven through `App`: every
//! transition, what `Esc` does in each mode, and the transitions that must not happen.

mod support;

use dovetail_tui::Mode;
use support::*;

#[test]
fn normal_to_insert_and_back_by_submit_and_by_esc() {
    let mut app = app_with(world());
    assert_eq!(app.mode(), Mode::Normal);
    type_keys(&mut app, " t");
    assert_eq!(app.mode(), Mode::Insert);
    type_keys(&mut app, "x");
    app.on_key(enter(), 50);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(app.take_commands().len(), 1, "submit sends the new task");

    type_keys(&mut app, " t");
    assert_eq!(app.mode(), Mode::Insert);
    app.on_key(esc(), 101);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(
        app.take_commands().is_empty(),
        "Esc cancels: nothing is sent"
    );
}

#[test]
fn normal_to_command_and_back_by_enter_and_by_esc() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    assert_eq!(app.mode(), Mode::Command);
    app.on_key(enter(), 1);
    assert_eq!(
        app.mode(),
        Mode::Normal,
        "an empty command still ends the mode"
    );

    app.on_key(key(':'), 2);
    type_keys(&mut app, "nosuchcommand");
    app.on_key(esc(), 50);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.take_commands().is_empty());
}

#[test]
fn an_unknown_command_returns_to_normal_and_sends_nothing() {
    let mut app = app_with(world());
    type_keys(&mut app, ":nosuchcommand");
    app.on_key(enter(), 50);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.take_commands().is_empty());
}

#[test]
fn esc_in_normal_mode_stays_in_normal_mode() {
    let mut app = app_with(world());
    app.on_key(esc(), 0);
    app.on_key(esc(), 1);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.take_commands().is_empty());
}

#[test]
fn a_command_prompt_is_not_left_by_normal_mode_keys() {
    let mut app = app_with(world());
    app.on_key(key(':'), 0);
    // `a`, `i`, `j` and `:` are text here, not mode switches.
    type_keys(&mut app, "aij:");
    assert_eq!(app.mode(), Mode::Command);
    app.on_key(esc(), 50);
    assert_eq!(app.mode(), Mode::Normal);
}

#[test]
fn an_insert_prompt_is_not_left_by_a_colon() {
    let mut app = app_with(world());
    type_keys(&mut app, " t");
    type_keys(&mut app, ":q");
    assert_eq!(app.mode(), Mode::Insert, "':' is text while typing a title");
    app.on_key(esc(), 50);
    assert_eq!(app.mode(), Mode::Normal);
}
