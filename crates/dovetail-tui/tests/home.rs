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
    app.on_key(esc(), 0);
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
    let from_home = press(&mut app, "a");
    command(&mut app, "project add");
    assert_eq!(from_home, app.take_commands());
    assert!(matches!(
        from_home.as_slice(),
        [Command::Project(ProjectCommand::Register { .. })]
    ));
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
    app.on_key(key('n'), 0);
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains(":project new"), "{screen}");
}

#[test]
fn c_goes_to_the_coordinator() {
    let mut app = app_with(unregistered());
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
    app.on_key(key('l'), 0);
    assert_eq!(app.focus(), RegionId::Main);
    app.on_key(key('h'), 1);
    assert_eq!(app.focus(), RegionId::Main);

    // Prompt row still appears on `:` / `n`.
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
