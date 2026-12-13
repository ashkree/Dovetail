//! Tests for the `project` feature.

use crate::common::{Case, roundtrip, run};
use dovetail_api::project::{
    CrossProjectNeedsYou, CrossProjectNeedsYouKind, ProjectCommand, ProjectCounts, ProjectEvent,
    ProjectId, ProjectKind, ProjectSummary, RepoId, RepoSummary,
};
use dovetail_api::{Command, Event, ServerMsg, Snapshot};

fn project(id: &str, repos: &[&str]) -> ProjectSummary {
    ProjectSummary {
        id: ProjectId(id.into()),
        name: id.into(),
        repo_path: format!("/code/{id}").into(),
        kind: if repos.is_empty() {
            ProjectKind::Research
        } else {
            ProjectKind::Code
        },
        repos: repos
            .iter()
            .enumerate()
            .map(|(i, name)| RepoSummary {
                id: RepoId(i as i64 + 1),
                name: (*name).into(),
                path: format!("/code/{name}").into(),
            })
            .collect(),
        account: None,
        working_dir: None,
        last_opened_ms: Some(1),
        counts: ProjectCounts::default(),
    }
}

fn passthrough_events() -> Vec<Event> {
    vec![
        Event::Project(ProjectEvent::Opening {
            id: ProjectId("market-sizing".into()),
        }),
        Event::Project(ProjectEvent::RecipeStarted {
            project: ProjectId("other".into()),
            name: "other".into(),
            path: "/home/user/.config/dovetail/projects/other.toml".into(),
            profiles: vec!["work".into()],
        }),
        Event::Project(ProjectEvent::Moved {
            project: ProjectId("shop".into()),
            repo: "shop-api".into(),
            from: "/code/shop-api".into(),
            to: "/home/user/Work/Shop/api".into(),
            summary: "moved shop-api from /code/shop-api to /home/user/Work/Shop/api".into(),
            old_link: Some("/code/shop-api".into()),
        }),
        Event::Project(ProjectEvent::LooksMoved {
            project: ProjectId("shop".into()),
            project_name: "Shop".into(),
            repo: "shop-api".into(),
            old_path: "/code/shop-api".into(),
            path: "/home/user/Work/Shop/api".into(),
        }),
        Event::Project(ProjectEvent::ConfirmOpen {
            id: ProjectId("shop".into()),
            name: "Shop".into(),
            prompt: "check failing tests".into(),
        }),
        Event::Project(ProjectEvent::ConfirmCreate {
            name: "New App".into(),
            kind: ProjectKind::Code,
            path: Some("/code/new-app".into()),
        }),
    ]
}

/// ADR 0021: a changed project replaces its row in `projects`, and `project` too when it is
/// the open one; a new one is appended.
pub fn cases() -> Vec<Case> {
    let snapshot = Snapshot {
        seq: 0,
        project: Some(project("shop", &["shop-api"])),
        projects: vec![project("shop", &["shop-api"]), project("notes", &[])],
        ..Snapshot::default()
    };
    let mut two = project("shop", &["shop-api", "shop-web"]);
    two.account = Some("work".into());
    two.working_dir = Some("/home/user/Work/Shop".into());
    two.counts = ProjectCounts {
        efforts: 3,
        running: 1,
        needs_you: 2,
    };
    let mut renamed = project("notes", &[]);
    renamed.name = "Market notes".into();
    vec![
        Case::new(
            "projects",
            snapshot,
            vec![
                (1, Event::Project(ProjectEvent::Upserted(two))),
                (2, Event::Project(ProjectEvent::Upserted(renamed))),
                (
                    3,
                    Event::Project(ProjectEvent::Upserted(project("garden", &["garden"]))),
                ),
                (
                    4,
                    Event::Project(ProjectEvent::CrossProjectNeedsYou(vec![
                        CrossProjectNeedsYou {
                            project_id: ProjectId("shop".into()),
                            project_name: "Shop".into(),
                            kind: CrossProjectNeedsYouKind::Inbox,
                            summary: "Permission: Bash".into(),
                            at_ms: 100,
                        },
                    ])),
                ),
            ],
        ),
        Case::no_op(
            "project_passthrough",
            Snapshot::default(),
            passthrough_events()
                .into_iter()
                .enumerate()
                .map(|(i, e)| (i as u64 + 1, e))
                .collect(),
        ),
    ]
}

#[test]
fn project_commands_and_events_roundtrip() {
    let mut events = passthrough_events();
    events.push(Event::Project(ProjectEvent::Upserted(project(
        "shop",
        &["shop-api"],
    ))));
    events.push(Event::Project(ProjectEvent::CrossProjectNeedsYou(vec![
        CrossProjectNeedsYou {
            project_id: ProjectId("shop".into()),
            project_name: "Shop".into(),
            kind: CrossProjectNeedsYouKind::Inbox,
            summary: "Permission: Bash".into(),
            at_ms: 1_700_000_000_000,
        },
        CrossProjectNeedsYou {
            project_id: ProjectId("notes".into()),
            project_name: "Notes".into(),
            kind: CrossProjectNeedsYouKind::ClaimedCriterion,
            summary: "All tests pass".into(),
            at_ms: 1_700_000_001_000,
        },
    ])));
    for (n, event) in events.into_iter().enumerate() {
        roundtrip(&ServerMsg::Event {
            seq: n as u64,
            event,
        });
    }

    let commands = vec![
        Command::Project(ProjectCommand::Open {
            id: ProjectId("dovetail".into()),
            prompt: None,
        }),
        Command::Project(ProjectCommand::Open {
            id: ProjectId("dovetail".into()),
            prompt: Some("fix the failing test".into()),
        }),
        Command::Project(ProjectCommand::NewResearch {
            name: "Market sizing".into(),
        }),
        Command::Project(ProjectCommand::Create {
            name: "Shop".into(),
            account: Some("work".into()),
            working_dir: Some("/home/user/Work/Shop".into()),
            repo: Some("/code/shop".into()),
        }),
        Command::Project(ProjectCommand::Rename {
            id: ProjectId("shop".into()),
            name: "Shopfront".into(),
        }),
        Command::Project(ProjectCommand::SetAccount {
            id: ProjectId("shop".into()),
            account: None,
        }),
        Command::Project(ProjectCommand::SetWorkingDir {
            id: ProjectId("shop".into()),
            path: Some("/home/user/Work/Shop".into()),
        }),
        Command::Project(ProjectCommand::SetWorkingDir {
            id: ProjectId("shop".into()),
            path: None,
        }),
        Command::Project(ProjectCommand::AddRepo {
            project: ProjectId("shop".into()),
            path: "/code/shop-web".into(),
            name: Some("web".into()),
        }),
        Command::Project(ProjectCommand::RemoveRepo {
            project: ProjectId("shop".into()),
            repo: RepoId(2),
        }),
        Command::Project(ProjectCommand::MoveRepo {
            project: ProjectId("shop".into()),
            repo: Some("shop-api".into()),
            to: "~/Work/Shop/api".into(),
            force: false,
        }),
        Command::Project(ProjectCommand::AdoptMoved {
            project: ProjectId("shop".into()),
            repo: "shop-api".into(),
            to: "/home/user/Work/Shop/api".into(),
        }),
        Command::Project(ProjectCommand::RemoveOldLink {
            path: "/code/shop-api".into(),
            to: "/home/user/Work/Shop/api".into(),
        }),
        Command::Project(ProjectCommand::Register {
            path: "/home/user/src/other".into(),
        }),
        Command::Project(ProjectCommand::SetRecipeProfile {
            project: ProjectId("other".into()),
            profile: "work".into(),
        }),
    ];
    for command in &commands {
        roundtrip(command);
    }
}

#[test]
fn opening_and_recipe_started_only_advance_seq() {
    let mut state = Snapshot::default();
    let events = passthrough_events();
    let mut expected = state.clone();
    expected.seq = events.len() as u64;
    run(&mut state, events);
    assert_eq!(state, expected);
}

#[test]
fn cross_project_needs_you_event_replaces_snapshot_list() {
    let mut state = Snapshot::default();
    let items = vec![CrossProjectNeedsYou {
        project_id: ProjectId("shop".into()),
        project_name: "Shop".into(),
        kind: CrossProjectNeedsYouKind::ClaimedCriterion,
        summary: "Tests pass".into(),
        at_ms: 42,
    }];
    run(
        &mut state,
        vec![Event::Project(ProjectEvent::CrossProjectNeedsYou(
            items.clone(),
        ))],
    );
    assert_eq!(state.cross_project_needs_you, items);
    run(
        &mut state,
        vec![Event::Project(ProjectEvent::CrossProjectNeedsYou(
            Vec::new(),
        ))],
    );
    assert!(state.cross_project_needs_you.is_empty());
}

#[test]
fn project_open_command_deserializes_without_prompt_field() {
    let raw = r#"{"project":{"open":{"id":"dovetail"}}}"#;
    let cmd: Command = serde_json::from_str(raw).unwrap();
    assert_eq!(
        cmd,
        Command::Project(ProjectCommand::Open {
            id: ProjectId("dovetail".into()),
            prompt: None,
        })
    );
}
