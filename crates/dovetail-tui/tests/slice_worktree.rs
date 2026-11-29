//! ADR 0032 §2: the slice's worktree actions live on the slice row in the tree. `e` opens the
//! worktree in the editor, `y` copies its path, and `e` on a task row still edits the title.

mod support;

use dovetail_api::{
    Command,
    agents::agent::{AgentKind, WorktreeRef},
    app::AppCommand,
};
use dovetail_tui::App;
use support::*;

const PATH: &str = "/home/you/.local/share/dovetail/projects/dovetail/worktrees/slice-4";

fn app_with_worktree() -> App {
    let mut snap = world();
    let slice = snap
        .agents
        .iter_mut()
        .find(|a| a.name == "slice-4" && a.kind == AgentKind::Slice)
        .expect("slice-4");
    slice.worktree = Some(WorktreeRef {
        path: PATH.into(),
        branch: "dovetail/slice-4".into(),
    });
    app_with(snap)
}

#[test]
fn e_on_a_slice_row_opens_its_worktree_in_the_editor() {
    let mut app = app_with_worktree();
    select(&mut app, "slice-4");
    let commands = press(&mut app, "e");
    assert!(
        commands.iter().any(
            |c| matches!(c, Command::App(AppCommand::OpenEditor { path }) if path.to_str() == Some(PATH))
        ),
        "{commands:?}"
    );
}

#[test]
fn y_on_a_slice_row_copies_its_path() {
    let mut app = app_with_worktree();
    select(&mut app, "slice-4");
    let commands = press(&mut app, "y");
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::App(AppCommand::Copy { text }) if text == PATH)),
        "{commands:?}"
    );
    assert_eq!(app.note(), Some(format!("copied {PATH}").as_str()));
}

#[test]
fn the_commands_name_the_same_actions() {
    let mut app = app_with_worktree();
    select(&mut app, "slice-4");
    type_keys(&mut app, ":worktree-path");
    app.on_key(enter(), 1_000);
    assert!(
        app.take_commands()
            .iter()
            .any(|c| matches!(c, Command::App(AppCommand::Copy { text }) if text == PATH))
    );
    type_keys(&mut app, ":worktree");
    app.on_key(enter(), 2_000);
    assert!(
        app.take_commands()
            .iter()
            .any(|c| matches!(c, Command::App(AppCommand::OpenEditor { .. })))
    );
}

#[test]
fn without_a_slice_in_focus_they_say_so_and_send_nothing() {
    let mut app = app_with_worktree();
    type_keys(&mut app, ":worktree");
    app.on_key(enter(), 1_000);
    assert!(app.take_commands().is_empty());
    assert_eq!(app.note(), Some("no slice worktree here"));
}

#[test]
fn e_on_a_task_row_still_edits_the_title() {
    let mut app = app_with_worktree();
    select(&mut app, "#");
    let commands = press(&mut app, "e");
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::App(AppCommand::OpenEditor { .. })))
    );
}
