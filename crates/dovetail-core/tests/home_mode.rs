//! Integration tests for Home mode (`Resolution::Home`, task #47): bare `dvtl` launches into
//! Home without auto-opening a project, opens `<data>/home/state.db`, populates cross-project
//! Needs you in the initial snapshot, and forwards an optional prompt on `ProjectCommand::Open`.

use std::sync::Arc;
use std::time::Duration;

use dovetail_api::activity::inbox::{InboxId, InboxItem, InboxKind};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::tracking::project::{
    CrossProjectNeedsYouKind, ProjectCommand, ProjectEvent, ProjectId,
};
use dovetail_api::{Command, Event, ServerMsg};
use dovetail_core::engine::CoreOptions;
use dovetail_core::sessions::drivers::Drivers;
use dovetail_core::settings::config::Config;
use dovetail_core::settings::paths::Paths;
use dovetail_core::storage::Db;
use dovetail_core::tracking::projects::Resolution;
use dovetail_driver::FakeDriver;

#[test]
fn home_mode_snapshot_populates_cross_project_needs_you_and_forwards_open_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let run = tempfile::Builder::new()
        .prefix("dvt.")
        .tempdir_in("/tmp")
        .unwrap();
    let paths = Paths {
        data: dir.path().join("data"),
        config: dir.path().join("config"),
        state: dir.path().join("state"),
        runtime: run.path().to_path_buf(),
    };

    // Register a project and give it one unresolved inbox item.
    let reg = Db::open(&paths, None).unwrap();
    reg.register_research("alpha".into(), "Alpha".into())
        .wait()
        .unwrap();
    drop(reg);
    let alpha_db = Db::open(&paths, Some("alpha")).unwrap();
    alpha_db
        .insert_inbox(InboxItem {
            id: InboxId(1),
            agent: AgentId("coordinator".into()),
            at_ms: 5_000,
            kind: InboxKind::Question {
                text: "Ship Stage 1?".into(),
            },
        })
        .wait()
        .unwrap();
    drop(alpha_db);

    let options = CoreOptions {
        drivers: Drivers::single(Arc::new(FakeDriver::from_ndjson("").unwrap())),
        exe: "/usr/bin/dovetail".into(),
        tasks_dir: Some(dir.path().join("claude-tasks")),
        editor: None,
        claude: None,
        processes: None,
        memory_caps: false,
        check_claude: false,
        scopes: None,
        upgrade: None,
        opener: None,
        gh: None,
        launch_cwd: Some(dir.path().to_path_buf()),
        initial_prompt: None,
    };
    let (link, core) =
        dovetail_core::spawn(Resolution::Home, paths.clone(), Config::default(), options)
            .expect("spawn home core");

    let hello = link
        .messages
        .recv_timeout(Duration::from_secs(5))
        .expect("hello");
    assert!(matches!(hello, ServerMsg::Hello { .. }));
    let ServerMsg::Snapshot(snap) = link
        .messages
        .recv_timeout(Duration::from_secs(5))
        .expect("snapshot")
    else {
        panic!("expected snapshot");
    };

    assert!(snap.started_at_home);
    assert_eq!(snap.project, None);
    assert!(paths.home_state_db().is_file());
    assert_eq!(snap.cross_project_needs_you.len(), 1);
    assert_eq!(
        snap.cross_project_needs_you[0].project_id,
        ProjectId("alpha".into())
    );
    assert_eq!(
        snap.cross_project_needs_you[0].kind,
        CrossProjectNeedsYouKind::Inbox
    );
    assert_eq!(snap.cross_project_needs_you[0].summary, "Ship Stage 1?");

    // Opening a project from Home forwards the optional prompt to CoreHandle.
    link.commands
        .send(Command::Project(ProjectCommand::Open {
            id: ProjectId("alpha".into()),
            prompt: Some("continue from task #47".into()),
        }))
        .unwrap();
    loop {
        let msg = link
            .messages
            .recv_timeout(Duration::from_secs(5))
            .expect("opening event");
        if matches!(
            msg,
            ServerMsg::Event {
                event: Event::Project(ProjectEvent::Opening { .. }),
                ..
            }
        ) {
            break;
        }
    }
    assert_eq!(core.switch_requested().as_deref(), Some("alpha"));
    assert_eq!(
        core.switch_prompt().as_deref(),
        Some("continue from task #47")
    );
    assert!(core.wait(Duration::from_secs(10)));
}
