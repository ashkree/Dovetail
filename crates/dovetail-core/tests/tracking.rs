//! Integration tests for the `tracking` domain: projects, multi-repo management, tasks,
//! decisions, efforts, and automatic task status.

mod common;

use common::*;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dovetail_api::{
    Command, Snapshot,
    agent::{AgentId, AgentKind},
    conversation::EntryKind,
    decision::{Alternative, DecisionId},
    effort::CriterionState,
    inbox::InboxKind,
    task::{Bucket, NewTask, PLevel, TaskId, TaskStatus},
};
use dovetail_api::{
    agent::AgentCommand, conversation::ConversationCommand, effort::EffortCommand,
    project::ProjectCommand, task::TaskCommand, worktree::WorktreeCommand,
};
use dovetail_core::config::Config;
use dovetail_core::paths::Paths;
use dovetail_driver::{ReplayOptions, Sent};
use dovetail_tools::project::archive_result::ARCHIVED;
use dovetail_tools::{SocketRequestBody, SocketResponseBody};
use dovetail_tools::{
    Tool, report::LogDecision, task::ArchiveTask, task::BucketFilter, task::GetTask,
    task::ListTasks, task::UpdateTask,
};
use dovetail_tools::{coordination::CoordinationTool, report::ReportTool, task::TaskTool};
use tempfile::TempDir;

#[test]
fn starting_a_slice_on_a_next_task_moves_it_to_now_in_progress() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "t".into(),
        p_level: None,
        bucket: Some(Bucket::Next),
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: vec![],
        effort: Default::default(),
        criterion: None,
    })));
    h.wait_for("the task", |s| !s.tasks.is_empty());
    let id = h.snap.tasks[0].id;
    assert_eq!(h.snap.tasks[0].bucket, Some(Bucket::Next));
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(id),
        name: "work".into(),
        brief: "go".into(),
    }));
    let started = |s: &Snapshot| {
        s.tasks.iter().any(|t| {
            t.id == id && t.status == TaskStatus::InProgress && t.bucket == Some(Bucket::Now)
        })
    };
    h.wait_for("the task in Now, in progress", started);

    // Through the storage thread: still there after a restart.
    let paths = h.paths.clone();
    let _state = h.quit();
    let mut h = Harness::start_on(fixture("plain_turn"), paths);
    h.wait_for("the task after the restart", started);
    h.quit();
}

#[test]
fn an_unregistered_folder_keeps_nothing_until_added() {
    let mut h = Harness::start(fixture("plain_turn"), false, Config::default());
    assert!(h.snap.warnings.iter().any(|w| w.id.0 == "unregistered"));
    let socket = h.socket();
    match socket_call(
        &socket,
        SocketRequestBody::AddTask {
            task: NewTask {
                title: "t".into(),
                p_level: None,
                bucket: None,
                notes: String::new(),
                follow_up_of: None,
                pr: None,
                related: vec![],
                effort: Default::default(),
                criterion: None,
            },
        },
    ) {
        SocketResponseBody::Error { message } => {
            assert!(message.contains("not a Dovetail project"))
        }
        other => panic!("{other:?}"),
    }
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "kept after adding".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: vec![],
        effort: Default::default(),
        criterion: None,
    })));
    h.wait_for("the task", |s| !s.tasks.is_empty());
    // Only Dovetail's own built-in Tangents (ADR 0017) has a folder; nothing for this one.
    let written: Vec<String> = std::fs::read_dir(h.paths.data.join("projects"))
        .map(|dir| {
            dir.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(written, ["tangents"], "nothing written yet");
    // A slice may start before the folder is a project (decided 2026-11-06).
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: None,
        name: "early".into(),
        brief: "go".into(),
    }));
    h.wait_for("the early slice's brief", |s| {
        s.conversations
            .get(&AgentId("slice-early".into()))
            .is_some_and(|t| !t.entries.is_empty())
    });
    let path = h.repo.clone();
    h.send(Command::Project(ProjectCommand::Register { path }));
    h.wait_for("registration", |s| {
        s.warnings.iter().all(|w| w.id.0 != "unregistered")
    });
    assert!(h.paths.state_db("work").exists());

    // Regression: after registration everything is named after the project id, not `new-<pid>`.
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(TaskId(1)),
        name: "after".into(),
        brief: "go".into(),
    }));
    h.wait_for("the slice's brief", |s| {
        s.conversations
            .get(&AgentId("slice-after".into()))
            .is_some_and(|t| !t.entries.is_empty())
    });
    let fake = h.fake.clone();
    let spec = fake
        .started_specs()
        .into_iter()
        .find(|s| s.name.as_deref().is_some_and(|n| n.ends_with(".after")))
        .expect("slice spec");
    let env = |key: &str| {
        spec.env
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        env("CLAUDE_CODE_TASK_LIST_ID").as_deref(),
        Some("dovetail-work-task-1")
    );
    assert_eq!(env("DOVETAIL_PROJECT").as_deref(), Some("work"));
    let settings = spec.claude.settings_path.clone().expect("settings");
    assert!(
        settings.starts_with(h.paths.state.join("run").join("work")),
        "{settings:?}"
    );
    let paths = h.paths.clone();
    let _state = h.quit();
    // The slice started before registration was written to the project's state.db.
    let db = dovetail_core::db::Db::open(&paths, Some("work")).expect("db");
    let agents = db.load_agents().wait().expect("agents");
    assert!(agents.iter().any(|r| r.agent.name == "early"), "{agents:?}");
    // Sessions that ran before registration keep the list id their process used.
    for name in ["early", COORDINATOR] {
        let row = agents.iter().find(|r| r.agent.name == name).expect("agent");
        let list = row.task_list_id.as_deref().unwrap_or_default();
        assert!(list.starts_with("dovetail-new-"), "{name}: {list}");
    }
}

#[test]
fn archive_task_archives_the_task_and_its_live_slice() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "t".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: vec![],
        effort: Default::default(),
        criterion: None,
    })));
    h.wait_for("the task", |s| !s.tasks.is_empty());
    let id = h.snap.tasks[0].id;
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(id),
        name: "work".into(),
        brief: "go".into(),
    }));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "work"));
    let socket = h.socket();
    let archive = Tool::Task(TaskTool::Archive(ArchiveTask { id }));

    let (text, is_error) = result_text(socket_call(&socket, tool("slice-work", archive.clone())));
    assert!(
        is_error && text.contains("not in this session's tool suites"),
        "{text}"
    );

    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, archive.clone())));
    assert!(
        !is_error && text.starts_with(ARCHIVED) && text.contains("work"),
        "{text}"
    );
    h.wait_for("the task archived and the slice gone", |s| {
        s.tasks
            .iter()
            .any(|t| t.id == id && t.status == TaskStatus::Archived)
            && !s.agents.iter().any(|a| a.name == "work")
    });

    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, archive)));
    assert!(is_error && text.contains("already archived"), "{text}");
    h.quit();
}

#[test]
fn list_tasks_and_get_task_read_tasks_slices_and_decisions_for_the_coordinator_only() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    for (title, bucket, p_level) in [
        ("later one", Some(Bucket::Later), Some(PLevel::P0)),
        ("unsorted one", None, None),
        ("next one", Some(Bucket::Next), Some(PLevel::P2)),
        ("urgent next", Some(Bucket::Next), Some(PLevel::P1)),
    ] {
        h.send(Command::Task(TaskCommand::Create(NewTask {
            title: title.into(),
            p_level,
            bucket,
            notes: format!("notes for {title}"),
            follow_up_of: None,
            pr: None,
            related: vec![],
            effort: Default::default(),
            criterion: None,
        })));
    }
    h.wait_for("the tasks", |s| s.tasks.len() == 4);
    // Task 3 gets a slice, which moves it to Now.
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(TaskId(3)),
        name: "work".into(),
        brief: "go".into(),
    }));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "work"));
    let socket = h.socket();
    let call = |agent: &str, t: Tool| result_text(socket_call(&socket, tool(agent, t)));

    let decide = |text: &str, supersedes: Option<DecisionId>| {
        Tool::Report(ReportTool::LogDecision(LogDecision {
            task: Some(TaskId(3)),
            decision: text.into(),
            why: Some(format!("why {text}")),
            alternatives: vec![Alternative {
                option: "other".into(),
                why_not: Some("worse".into()),
            }],
            supersedes,
        }))
    };
    let (text, is_error) = call(COORDINATOR, decide("first", None));
    assert!(!is_error, "{text}");
    let (text, is_error) = call(COORDINATOR, decide("second", Some(DecisionId(1))));
    assert!(!is_error, "{text}");

    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::List(ListTasks::default())),
    );
    assert!(!is_error, "{text}");
    let ids: Vec<&str> = text
        .lines()
        .map(|l| l.split_whitespace().next().unwrap_or(""))
        .collect();
    assert_eq!(ids, ["#3", "#4", "#2", "#1"], "{text}");
    assert!(
        text.contains("#3 [in_progress · now · P2 · effort:unsorted] next one (slice work)"),
        "{text}"
    );

    let (text, _) = call(
        COORDINATOR,
        Tool::Task(TaskTool::List(ListTasks {
            bucket: Some(BucketFilter::Next),
            ..ListTasks::default()
        })),
    );
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.starts_with("#4 "), "{text}");

    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Get(GetTask { id: TaskId(3) })),
    );
    assert!(!is_error, "{text}");
    for want in [
        "# #3 next one",
        "notes for next one",
        "- slice work:",
        "- D1 (agent coordinator): first [superseded by D2]",
        "  Why: why first",
        "  Rejected: other, because worse",
        "- D2 (agent coordinator): second",
        "  Supersedes: D1",
    ] {
        assert!(text.contains(want), "missing {want:?} in:\n{text}");
    }

    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Get(GetTask { id: TaskId(99) })),
    );
    assert!(is_error && text.contains("no task #99"), "{text}");

    for refused in [
        Tool::Task(TaskTool::List(ListTasks::default())),
        Tool::Task(TaskTool::Get(GetTask { id: TaskId(3) })),
    ] {
        let (text, is_error) = call("slice-work", refused);
        assert!(
            is_error && text.contains("not in this session's tool suites"),
            "{text}"
        );
    }
    h.quit();
}

#[test]
fn update_task_changes_only_the_given_fields_and_may_move_into_now() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    for title in ["one", "two"] {
        h.send(Command::Task(TaskCommand::Create(NewTask {
            title: title.into(),
            p_level: Some(PLevel::P2),
            bucket: Some(Bucket::Next),
            notes: "old notes".into(),
            follow_up_of: None,
            pr: None,
            related: vec![],
            effort: Default::default(),
            criterion: None,
        })));
    }
    h.wait_for("the tasks", |s| s.tasks.len() == 2);
    // Task 2 gets a slice, which moves it to Now.
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(TaskId(2)),
        name: "work".into(),
        brief: "go".into(),
    }));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "work"));
    let socket = h.socket();
    let call = |agent: &str, u: UpdateTask| {
        result_text(socket_call(
            &socket,
            tool(agent, Tool::Task(TaskTool::Update(u))),
        ))
    };

    let (text, is_error) = call(
        COORDINATOR,
        UpdateTask {
            status: Some(TaskStatus::Done),
            ..update(1)
        },
    );
    // Status is Dovetail's to set (ADR 0024): the call is refused and nothing changes.
    assert!(is_error, "{text}");
    assert!(text.contains("Dovetail moves a task"), "{text}");
    let (text, _) = call(
        COORDINATOR,
        UpdateTask {
            bucket: Some(BucketFilter::Later),
            ..update(1)
        },
    );
    assert_eq!(text, "#1 [todo · later · P2 · effort:unsorted] one");
    let (text, _) = call(
        COORDINATOR,
        UpdateTask {
            p_level: Some(Some(PLevel::P0)),
            ..update(1)
        },
    );
    assert_eq!(text, "#1 [todo · later · P0 · effort:unsorted] one");
    let (text, _) = call(
        COORDINATOR,
        UpdateTask {
            p_level: Some(None),
            bucket: Some(BucketFilter::Unsorted),
            ..update(1)
        },
    );
    assert_eq!(text, "#1 [todo · unsorted · effort:unsorted] one");
    let (text, _) = call(
        COORDINATOR,
        UpdateTask {
            title: Some("  renamed ".into()),
            notes: Some("new notes".into()),
            ..update(1)
        },
    );
    assert_eq!(text, "#1 [todo · unsorted · effort:unsorted] renamed");
    // The TUI sees each change live.
    h.wait_for("the edits in the snapshot", |s| {
        s.tasks.iter().any(|t| {
            t.id == TaskId(1)
                && t.title == "renamed"
                && t.notes == "new notes"
                && t.bucket.is_none()
                && t.p_level.is_none()
                && t.status == TaskStatus::Todo
        })
    });

    // Into Now is allowed, and the task is flagged as new until the user sees it.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Seen],
    }));
    h.wait_for("task 1 seen", |s| {
        s.tasks
            .iter()
            .any(|t| t.id == TaskId(1) && !t.coordinator_created)
    });
    let (text, is_error) = call(
        COORDINATOR,
        UpdateTask {
            bucket: Some(BucketFilter::Now),
            ..update(1)
        },
    );
    assert!(!is_error, "{text}");
    assert!(
        text.starts_with("#1 [todo · now · effort:unsorted]"),
        "{text}"
    );
    h.wait_for("task 1 unseen in Now", |s| {
        s.tasks
            .iter()
            .any(|t| t.id == TaskId(1) && t.bucket == Some(Bucket::Now) && t.coordinator_created)
    });
    // Already in Now: a later update does not flag it again once the user has looked.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Seen],
    }));
    h.wait_for("task 1 seen again", |s| {
        s.tasks
            .iter()
            .any(|t| t.id == TaskId(1) && !t.coordinator_created)
    });
    let (_, is_error) = call(
        COORDINATOR,
        UpdateTask {
            bucket: Some(BucketFilter::Now),
            p_level: Some(Some(PLevel::P1)),
            ..update(1)
        },
    );
    assert!(!is_error);
    h.drain(Duration::from_millis(100));
    assert!(
        h.snap
            .tasks
            .iter()
            .any(|t| t.id == TaskId(1) && !t.coordinator_created),
        "a task already in Now was flagged again"
    );

    // Out of Now is fine, and leaves the slice running.
    let (text, is_error) = call(
        COORDINATOR,
        UpdateTask {
            bucket: Some(BucketFilter::Next),
            ..update(2)
        },
    );
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "#2 [in_progress · next · P2 · effort:unsorted] two (slice work)"
    );

    let (text, is_error) = call(
        "slice-work",
        UpdateTask {
            status: Some(TaskStatus::Done),
            ..update(2)
        },
    );
    assert!(
        is_error && text.contains("not in this session's tool suites"),
        "{text}"
    );

    let (text, is_error) = call(
        COORDINATOR,
        UpdateTask {
            title: Some("gone".into()),
            ..update(99)
        },
    );
    assert!(is_error && text.contains("no task #99"), "{text}");
    let (text, is_error) = call(COORDINATOR, update(1));
    assert!(is_error && text.contains("at least one field"), "{text}");
    h.quit();
}

#[test]
fn project_add_with_an_unknown_profile_raises_the_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut h = Harness::start(fixture("plain_turn"), false, profiles_config(dir.path()));
    assert_eq!(profile_errors(&h.snap, "\"ghost\""), 0);
    // `:project add` names it `work`, whose recipe picks a profile config.toml lacks.
    write_recipe_for(&h.paths, "work", "profile = \"ghost\"\n");
    let path = h.repo.clone();
    h.send(Command::Project(ProjectCommand::Register { path }));
    h.wait_for("the profile error", |s| profile_errors(s, "\"ghost\"") > 0);
    h.drain(Duration::from_millis(200));
    assert_eq!(profile_errors(&h.snap, "\"ghost\""), 1);
    // The recipe was there already: never overwritten by the starter (task #31).
    let text = std::fs::read_to_string(h.paths.recipe("work")).expect("recipe");
    assert_eq!(text, "profile = \"ghost\"\n");
    h.quit();
}

#[test]
fn project_add_writes_a_starter_recipe_and_a_picked_profile_lands_in_it() {
    use dovetail_core::recipe::Recipe;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut h = Harness::start(fixture("plain_turn"), false, profiles_config(dir.path()));
    let path = h.repo.clone();
    h.send(Command::Project(ProjectCommand::Register { path }));
    h.wait_for("registration", |s| {
        s.warnings.iter().all(|w| w.id.0 != "unregistered")
    });
    let file = h.paths.recipe("work");
    let recipe = Recipe::load(&file).expect("the starter parses");
    assert_eq!(recipe.name.as_deref(), Some("work"));
    assert_eq!(recipe.profile, None, "the profile starts commented out");

    h.send(Command::Project(ProjectCommand::SetRecipeProfile {
        project: dovetail_api::project::ProjectId("work".into()),
        profile: "work".into(),
    }));
    h.drain(Duration::from_millis(300));
    assert!(h.failures.is_empty(), "{:?}", h.failures);
    let recipe = Recipe::load(&file).expect("still parses");
    assert_eq!(recipe.profile.as_deref(), Some("work"));

    // A profile config.toml lacks is refused, and the file is left alone.
    h.send(Command::Project(ProjectCommand::SetRecipeProfile {
        project: dovetail_api::project::ProjectId("work".into()),
        profile: "ghost".into(),
    }));
    h.drain(Duration::from_millis(300));
    assert_eq!(h.failures.len(), 1, "{:?}", h.failures);
    assert_eq!(
        Recipe::load(&file).expect("parses").profile.as_deref(),
        Some("work")
    );
    h.quit();
}

#[test]
fn sessions_keep_their_launch_prefix_after_project_add() {
    // ADR 0022: a coordinator launched before `:project add` runs as `new-<pid>.coordinator`
    // until the next start, so slices launched after it must name it so too.
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), false, Config::default());
    let path = h.repo.clone();
    h.send(Command::Project(ProjectCommand::Register { path }));
    h.wait_for("registration", |s| {
        s.warnings.iter().all(|w| w.id.0 != "unregistered")
    });
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: None,
        name: "api".into(),
        brief: "build the endpoint".into(),
    }));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "api"));
    let prefix = format!("new-{}.", std::process::id());
    wait_sent_containing(
        &fake,
        &format!("The coordinator's session is named `{prefix}coordinator`"),
    );
    let names: Vec<String> = fake
        .started_specs()
        .iter()
        .filter_map(|s| s.name.clone())
        .collect();
    assert!(names.iter().all(|n| n.starts_with(&prefix)), "{names:?}");
    h.quit();
}

/// Commands are handled in order, so once a later command's effect shows, an earlier one that
/// was refused has reported its failure.
#[test]
fn an_effort_is_named_in_kebab_case_and_its_criterion_goes_claimed_then_met() {
    use dovetail_api::effort::{
        CriterionState, EffortChange, EffortKind, UNSORTED_EFFORT, WhereWasI,
    };

    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    h.wait_for("the first snapshot", |s| !s.efforts.is_empty());
    assert_eq!(h.snap.efforts[0].id, UNSORTED_EFFORT);

    let id = create_effort(&mut h, "Guest Checkout!", "guest-checkout");
    let effort = effort_named(&h.snap, "guest-checkout").expect("effort");
    assert_eq!(
        effort.question_or_goal,
        "A buyer can pay without an account"
    );

    // The same name typed another way is the same name: refused. So is renaming Unsorted.
    h.send(Command::Effort(EffortCommand::Create(
        dovetail_api::effort::NewEffort {
            name: "guest_checkout".into(),
            kind: EffortKind::Fix,
            question_or_goal: String::new(),
        },
    )));
    h.send(Command::Effort(EffortCommand::Rename {
        id: UNSORTED_EFFORT,
        name: "misc".into(),
    }));
    h.send(Command::Effort(EffortCommand::Rename {
        id,
        name: "Guest Pay".into(),
    }));
    h.wait_for("the rename", |s| effort_named(s, "guest-pay").is_some());
    assert_eq!(
        h.failures,
        vec![
            "there is already an effort named guest-checkout".to_string(),
            "Unsorted cannot be renamed".to_string(),
        ]
    );
    assert_eq!(h.snap.efforts.len(), 2);

    let card = WhereWasI {
        last_done: "API endpoint merged (PR #41)".into(),
        waits_on_you: "Approve merge of PR #42".into(),
        next_step: "Order email".into(),
    };
    h.send(Command::Effort(EffortCommand::SetWhereWasI {
        id,
        where_was_i: card.clone(),
    }));
    h.send(Command::Effort(EffortCommand::Update {
        id,
        patch: vec![EffortChange::Kind(EffortKind::Experiment)],
    }));
    h.send(Command::Effort(EffortCommand::AddCriterion {
        effort: id,
        text: "pay as guest end to end".into(),
    }));
    h.wait_for("the criterion", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| !e.criteria.is_empty())
    });
    let effort = effort_named(&h.snap, "guest-pay").expect("effort").clone();
    assert_eq!(effort.where_was_i, card);
    assert_eq!(effort.kind, EffortKind::Experiment);
    let criterion = effort.criteria[0].id;
    assert_eq!(effort.criteria[0].state, CriterionState::Open);

    let state_of = move |s: &Snapshot| effort_named(s, "guest-pay").map(|e| e.criteria[0].state);
    h.send(Command::Effort(EffortCommand::ClaimCriterion {
        id: criterion,
        evidence: "PR #41".into(),
    }));
    h.wait_for("the claim", |s| {
        state_of(s) == Some(CriterionState::Claimed)
    });
    // A claim alone tells the coordinator nothing and ticks nothing.
    assert!(fake.sent().is_empty(), "{:?}", fake.sent());

    h.send(Command::Effort(EffortCommand::ReturnCriterion {
        id: criterion,
        reason: Some("the order email is missing".into()),
    }));
    h.wait_for("the return", |s| state_of(s) == Some(CriterionState::Open));
    wait_sent_containing(
        &fake,
        "sent criterion 1 of effort guest-pay back as not met (\"pay as guest end to end\"): \
         the order email is missing",
    );

    h.send(Command::Effort(EffortCommand::ClaimCriterion {
        id: criterion,
        evidence: "PR #44".into(),
    }));
    h.send(Command::Effort(EffortCommand::ApproveCriterion {
        id: criterion,
    }));
    h.wait_for("the approval", |s| state_of(s) == Some(CriterionState::Met));
    wait_sent_containing(&fake, "approved criterion 1 of effort guest-pay");
    let met = effort_named(&h.snap, "guest-pay").expect("effort").clone();
    assert_eq!(met.criteria[0].evidence.as_deref(), Some("PR #44"));

    // Reopen: efforts, the card and the criterion come back in the first snapshot.
    let paths = h.paths.clone();
    let _state = h.quit();
    let mut h = Harness::start_on(fixture("plain_turn"), paths);
    h.wait_for("the efforts", |s| s.efforts.len() == 2);
    assert_eq!(effort_named(&h.snap, "guest-pay"), Some(&met));
    h.quit();
}

/// Decided 2026-11-16: an agent claims a criterion with `coordination_claim_criterion`; the
/// claim waits for the user, and no tool call can make a criterion met.
#[test]
fn an_agent_claims_a_criterion_and_only_the_user_approves_it() {
    use dovetail_api::effort::CriterionState;
    use dovetail_tools::coordination::ClaimCriterion;

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    h.send(Command::Effort(EffortCommand::AddCriterion {
        effort,
        text: "fees compared".into(),
    }));
    h.wait_for("the criterion", |s| {
        effort_named(s, "providers").is_some_and(|e| !e.criteria.is_empty())
    });
    let criterion = effort_named(&h.snap, "providers").expect("effort").criteria[0].id;
    // The user rewords one, and takes another away.
    h.send(Command::Effort(EffortCommand::UpdateCriterion {
        id: criterion,
        text: "fees and refunds compared".into(),
    }));
    h.send(Command::Effort(EffortCommand::AddCriterion {
        effort,
        text: "a typo".into(),
    }));
    h.wait_for("the second one", |s| {
        effort_named(s, "providers").is_some_and(|e| e.criteria.len() == 2)
    });
    let typo = effort_named(&h.snap, "providers").expect("effort").criteria[1].id;
    h.send(Command::Effort(EffortCommand::RemoveCriterion { id: typo }));
    h.wait_for("one left", |s| {
        effort_named(s, "providers")
            .is_some_and(|e| e.criteria.len() == 1 && e.criteria[0].text.contains("refunds"))
    });
    let state_of = move |s: &Snapshot| effort_named(s, "providers").map(|e| e.criteria[0].state);
    let claim = |evidence: &str| {
        Tool::Coordination(CoordinationTool::ClaimCriterion(ClaimCriterion {
            title: None,
            criterion,
            evidence: evidence.into(),
        }))
    };
    let socket = h.socket();

    let (text, is_error) =
        result_text(socket_call(&socket, tool(COORDINATOR, claim("finding 41"))));
    assert!(!is_error, "{text}");
    assert!(text.contains("waits for the user's approval"), "{text}");
    h.wait_for("claimed", |s| state_of(s) == Some(CriterionState::Claimed));
    let evidence = effort_named(&h.snap, "providers").expect("effort").criteria[0]
        .evidence
        .clone();
    assert_eq!(evidence.as_deref(), Some("finding 41"));

    // Empty evidence and an unknown criterion are refused.
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, claim("  "))));
    assert!(is_error && text.contains("evidence"), "{text}");
    let unknown = Tool::Coordination(CoordinationTool::ClaimCriterion(ClaimCriterion {
        title: None,
        criterion: dovetail_api::effort::CriterionId(999),
        evidence: "x".into(),
    }));
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, unknown)));
    assert!(is_error, "{text}");

    // Only the user makes it met; a claim of a met criterion is refused and changes nothing.
    h.send(Command::Effort(EffortCommand::ApproveCriterion {
        id: criterion,
    }));
    h.wait_for("met", |s| state_of(s) == Some(CriterionState::Met));
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, claim("again"))));
    assert!(is_error && text.contains("already met"), "{text}");
    h.drain(Duration::from_millis(100));
    assert_eq!(state_of(&h.snap), Some(CriterionState::Met));
    h.quit();
}

/// Task #60: an agent proposes closing (or reopening) an effort; it waits in Needs you as a y/n
/// and the status changes only on the user's yes.
#[test]
fn a_proposed_effort_close_waits_for_the_user_and_changes_nothing_before() {
    use dovetail_api::effort::EffortStatus;
    use dovetail_api::inbox::{
        CLOSE_EFFORT_PERMISSION, InboxCommand, PermissionAnswer, REOPEN_EFFORT_PERMISSION,
    };
    use dovetail_tools::effort::{EffortTool, ProposeClose};

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    let socket = h.socket();
    let status = |s: &Snapshot| effort_named(s, "providers").map(|e| e.status);
    let propose = |reopen: bool| {
        Tool::Effort(EffortTool::ProposeClose(ProposeClose {
            title: None,
            effort,
            why: "every criterion is met".into(),
            reopen,
        }))
    };
    let pending = |s: &Snapshot, wanted: &str| {
        s.inbox
            .iter()
            .find(|i| matches!(&i.kind, InboxKind::Permission { tool, .. } if tool == wanted))
            .map(|i| i.id)
    };

    // Reopening an open effort is refused; closing raises an item and changes nothing.
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, propose(true))));
    assert!(is_error && text.contains("not closed"), "{text}");
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, propose(false))));
    assert!(!is_error && text.contains("waits for the user"), "{text}");
    h.wait_for("the item", |s| {
        pending(s, CLOSE_EFFORT_PERMISSION).is_some()
    });
    assert_eq!(status(&h.snap), Some(EffortStatus::Open));
    // A second proposal does not raise a second item.
    let (text, _) = result_text(socket_call(&socket, tool(COORDINATOR, propose(false))));
    assert!(text.contains("already waiting"), "{text}");

    // `d` leaves it open and clears the item.
    let item = pending(&h.snap, CLOSE_EFFORT_PERMISSION).expect("item");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Deny { message: None },
    }));
    h.wait_for("the item gone", |s| {
        pending(s, CLOSE_EFFORT_PERMISSION).is_none()
    });
    assert_eq!(status(&h.snap), Some(EffortStatus::Open));

    // `y` closes it; the same route reopens it.
    result_text(socket_call(&socket, tool(COORDINATOR, propose(false))));
    h.wait_for("the item", |s| {
        pending(s, CLOSE_EFFORT_PERMISSION).is_some()
    });
    let item = pending(&h.snap, CLOSE_EFFORT_PERMISSION).expect("item");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("closed", |s| status(s) == Some(EffortStatus::Closed));
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, propose(false))));
    assert!(is_error && text.contains("already closed"), "{text}");
    result_text(socket_call(&socket, tool(COORDINATOR, propose(true))));
    h.wait_for("the reopen item", |s| {
        pending(s, REOPEN_EFFORT_PERMISSION).is_some()
    });
    let item = pending(&h.snap, REOPEN_EFFORT_PERMISSION).expect("item");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("open", |s| status(s) == Some(EffortStatus::Open));
    h.quit();
}

/// Task #60: approving an effort's last open criterion offers to close the effort.
#[test]
fn approving_the_last_criterion_offers_to_close_the_effort() {
    use dovetail_api::effort::EffortStatus;
    use dovetail_api::inbox::{CLOSE_EFFORT_PERMISSION, InboxCommand, PermissionAnswer};

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    for text in ["fees compared", "latency measured"] {
        h.send(Command::Effort(EffortCommand::AddCriterion {
            effort,
            text: text.into(),
        }));
    }
    h.wait_for("the criteria", |s| {
        effort_named(s, "providers").is_some_and(|e| e.criteria.len() == 2)
    });
    let ids: Vec<_> = effort_named(&h.snap, "providers")
        .expect("effort")
        .criteria
        .iter()
        .map(|c| c.id)
        .collect();
    let offers = |s: &Snapshot| {
        s.inbox
            .iter()
            .filter(|i| matches!(&i.kind, InboxKind::Permission { tool, .. } if tool == CLOSE_EFFORT_PERMISSION))
            .count()
    };

    // The first approval leaves one open: no offer.
    h.send(Command::Effort(EffortCommand::ApproveCriterion {
        id: ids[0],
    }));
    h.wait_for("the first approval", |s| {
        effort_named(s, "providers").is_some_and(|e| e.criteria[0].state == CriterionState::Met)
    });
    h.drain(Duration::from_millis(100));
    assert_eq!(offers(&h.snap), 0);

    // The last one raises it; `y` closes the effort.
    h.send(Command::Effort(EffortCommand::ApproveCriterion {
        id: ids[1],
    }));
    h.wait_for("the offer", |s| offers(s) == 1);
    let item = h
        .snap
        .inbox
        .iter()
        .find(|i| matches!(&i.kind, InboxKind::Permission { tool, .. } if tool == CLOSE_EFFORT_PERMISSION))
        .expect("offer");
    match &item.kind {
        InboxKind::Permission { input, .. } => {
            assert_eq!(input["why"], "All criteria met");
            assert_eq!(input["name"], "providers");
        }
        other => panic!("{other:?}"),
    }
    let id = item.id;
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: id,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("closed", |s| {
        effort_named(s, "providers").is_some_and(|e| e.status == EffortStatus::Closed)
    });
    h.quit();
}

/// Task #60: `tasks_propose_done` raises a y/n; the task becomes done only on yes.
#[test]
fn a_proposed_task_done_waits_for_the_user() {
    use dovetail_api::inbox::{InboxCommand, PermissionAnswer, TASK_DONE_PERMISSION};
    use dovetail_tools::task::ProposeDone;

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "Compare providers".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: Vec::new(),
        effort: None,
        criterion: None,
    })));
    h.wait_for("the task", |s| !s.tasks.is_empty());
    let task = h.snap.tasks[0].id;
    let socket = h.socket();
    let propose = |evidence: &str| {
        Tool::Task(TaskTool::ProposeDone(ProposeDone {
            title: None,
            task,
            evidence: evidence.into(),
        }))
    };
    let item_of = |s: &Snapshot| {
        s.inbox
            .iter()
            .find(|i| matches!(&i.kind, InboxKind::Permission { tool, .. } if tool == TASK_DONE_PERMISSION))
            .map(|i| i.id)
    };

    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, propose(" "))));
    assert!(is_error && text.contains("evidence"), "{text}");
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(COORDINATOR, propose("PR #7 merged")),
    ));
    assert!(!is_error, "{text}");
    h.wait_for("the item", |s| item_of(s).is_some());
    assert_ne!(h.snap.tasks[0].status, TaskStatus::Done);

    // No: nothing changes.
    let item = item_of(&h.snap).expect("item");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Deny { message: None },
    }));
    h.wait_for("the item gone", |s| item_of(s).is_none());
    assert_ne!(h.snap.tasks[0].status, TaskStatus::Done);

    // Yes: done.
    result_text(socket_call(
        &socket,
        tool(COORDINATOR, propose("PR #7 merged")),
    ));
    h.wait_for("the item", |s| item_of(s).is_some());
    let item = item_of(&h.snap).expect("item");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("done", |s| s.tasks[0].status == TaskStatus::Done);
    let (text, is_error) = result_text(socket_call(&socket, tool(COORDINATOR, propose("again"))));
    assert!(is_error && text.contains("already done"), "{text}");
    h.quit();
}

/// Task #60 fixes: a task in progress cannot be proposed done; in review with its slice alive it
/// can, and the item says so; a later slice report leaves a done task done.
#[test]
fn a_task_done_proposal_respects_a_live_slice() {
    use dovetail_api::inbox::{InboxCommand, PermissionAnswer, TASK_DONE_PERMISSION};
    use dovetail_tools::coordination::ReportState;
    use dovetail_tools::task::ProposeDone;

    let (dir, repo, paths) = repo_with_task_slices(&["api"], false);
    GH.with(|g| *g.borrow_mut() = Some(fake_gh(dir.path())));
    let mut h = Harness::start_in(fixture("plain_turn"), paths, Some(repo));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "api"));
    let socket = h.socket();
    let propose = || {
        tool(
            COORDINATOR,
            Tool::Task(TaskTool::ProposeDone(ProposeDone {
                title: None,
                task: TaskId(1),
                evidence: "PR merged".into(),
            })),
        )
    };
    let item_of = |s: &Snapshot| {
        s.inbox.iter().find_map(|i| match &i.kind {
            InboxKind::Permission { tool, input, .. } if tool == TASK_DONE_PERMISSION => {
                Some((i.id, input["evidence"].as_str().unwrap_or("").to_owned()))
            }
            _ => None,
        })
    };

    let (text, is_error) = result_text(socket_call(&socket, propose()));
    assert!(is_error && text.contains("not reported done"), "{text}");
    assert!(item_of(&h.snap).is_none());

    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Status(TaskStatus::Review)],
    }));
    h.wait_for("review", |s| task_status(s, 1) == Some(TaskStatus::Review));
    let (text, is_error) = result_text(socket_call(&socket, propose()));
    assert!(!is_error, "{text}");
    h.wait_for("the item", |s| item_of(s).is_some());
    let (item, evidence) = item_of(&h.snap).expect("item");
    assert!(evidence.contains("slice is still alive"), "{evidence}");
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer: PermissionAnswer::Allow,
    }));
    h.wait_for("done", |s| task_status(s, 1) == Some(TaskStatus::Done));

    // The slice reports done afterwards: the task does not go back to review.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool("slice-api", report(ReportState::Done, "fixed", None)),
    ));
    assert!(!is_error, "{text}");
    h.drain(Duration::from_millis(300));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::Done));
    h.quit();
}

/// Task #60 fixes: a pending proposal goes when the status changes another way; a second
/// proposer joins the item; reopen has its own wording; Unsorted is refused first.
#[test]
fn effort_proposals_join_go_stale_and_refuse_unsorted() {
    use dovetail_api::effort::{EffortChange, EffortStatus, UNSORTED_EFFORT};
    use dovetail_api::inbox::CLOSE_EFFORT_PERMISSION;
    use dovetail_tools::effort::{EffortTool, ProposeClose};

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort,
        brief: None,
    }));
    h.wait_for("the lead", |s| {
        s.agents.iter().any(|a| a.id.0 == "effort-providers")
    });
    let socket = h.socket();
    let propose = |agent: &str, id, reopen: bool| {
        tool(
            agent,
            Tool::Effort(EffortTool::ProposeClose(ProposeClose {
                title: None,
                effort: id,
                why: "met".into(),
                reopen,
            })),
        )
    };
    let items = |s: &Snapshot, wanted: &str| {
        s.inbox
            .iter()
            .filter(|i| matches!(&i.kind, InboxKind::Permission { tool, .. } if tool == wanted))
            .count()
    };

    let (text, is_error) = result_text(socket_call(
        &socket,
        propose(COORDINATOR, UNSORTED_EFFORT, false),
    ));
    assert!(is_error && text.contains("Unsorted"), "{text}");

    result_text(socket_call(&socket, propose(COORDINATOR, effort, false)));
    h.wait_for("the item", |s| items(s, CLOSE_EFFORT_PERMISSION) == 1);
    let (text, is_error) = result_text(socket_call(
        &socket,
        propose("effort-providers", effort, false),
    ));
    assert!(
        !is_error && text.contains("Closing") && text.contains("message too"),
        "{text}"
    );
    assert_eq!(items(&h.snap, CLOSE_EFFORT_PERMISSION), 1);

    // Closed by another route: the item goes.
    h.send(Command::Effort(EffortCommand::Update {
        id: effort,
        patch: vec![EffortChange::Status(EffortStatus::Closed)],
    }));
    h.wait_for("the item gone", |s| items(s, CLOSE_EFFORT_PERMISSION) == 0);

    // A reopen proposal says "Reopening" when repeated.
    result_text(socket_call(&socket, propose(COORDINATOR, effort, true)));
    let (text, _) = result_text(socket_call(&socket, propose(COORDINATOR, effort, true)));
    assert!(text.starts_with("Reopening"), "{text}");
    h.quit();
}

#[test]
fn a_task_is_created_in_unsorted_and_moved_to_an_effort_and_its_criterion() {
    use dovetail_api::{effort::UNSORTED_EFFORT, task::NewTask};

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    h.send(Command::Effort(EffortCommand::AddCriterion {
        effort,
        text: "fees compared".into(),
    }));
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "Compare three providers".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: Vec::new(),
        effort: None,
        criterion: None,
    })));
    h.wait_for("the task", |s| !s.tasks.is_empty());
    let task = h.snap.tasks[0].clone();
    assert_eq!(task.effort, UNSORTED_EFFORT);
    let criterion = effort_named(&h.snap, "providers").expect("effort").criteria[0].id;

    // A criterion of another effort is refused; the right pair goes through.
    h.send(Command::Task(TaskCommand::Move {
        id: task.id,
        effort: UNSORTED_EFFORT,
        criterion: Some(criterion),
    }));
    h.send(Command::Task(TaskCommand::Move {
        id: task.id,
        effort,
        criterion: Some(criterion),
    }));
    h.wait_for("the move", |s| s.tasks[0].effort == effort);
    assert_eq!(h.snap.tasks[0].criterion, Some(criterion));
    assert_eq!(
        h.failures,
        vec!["criterion 1 belongs to effort 2, not effort 1".to_string()]
    );
    assert_eq!(h.snap.tasks[0].title, task.title);
    h.quit();
}

#[test]
fn a_tagged_message_tags_the_reply_and_the_tag_survives_a_restart() {
    use dovetail_api::effort::EffortId;

    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");

    // An effort this project does not have: nothing is sent.
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: AgentId(COORDINATOR.into()),
        text: "lost".into(),
        attachments: Vec::new(),
        effort: Some(EffortId(99)),
    }));
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: AgentId(COORDINATOR.into()),
        text: "Reply with exactly the word: alpha".into(),
        attachments: Vec::new(),
        effort: Some(effort),
    }));
    h.wait_for("the reply", |s| finished_turns(s) == 1);
    assert_eq!(h.failures, vec!["no effort 99".to_string()]);
    assert_eq!(
        fake.sent(),
        vec![Sent::User("Reply with exactly the word: alpha".into())]
    );
    let tags = |s: &Snapshot| -> Vec<(EntryKind, Option<EffortId>)> {
        s.conversations[&AgentId(COORDINATOR.into())]
            .entries
            .iter()
            .map(|e| (e.kind, e.effort))
            .collect()
    };
    let before = tags(&h.snap);
    assert_eq!(before[0], (EntryKind::User, Some(effort)));
    assert!(before.contains(&(EntryKind::Assistant, Some(effort))));
    // Dovetail's own notices carry no tag.
    assert!(
        before
            .iter()
            .all(|(kind, tag)| *kind != EntryKind::Notice || tag.is_none())
    );

    let paths = h.paths.clone();
    let _state = h.quit();
    let mut h = Harness::start_on(fixture("plain_turn"), paths);
    h.wait_for("the conversation", |s| {
        s.conversations.contains_key(&AgentId(COORDINATOR.into()))
    });
    assert_eq!(tags(&h.snap), before);

    // An untagged message after the restart is untagged; the thread's tag does not leak onto it.
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the untagged message", |s| {
        tags(s).contains(&(EntryKind::User, None))
    });
    h.quit();
}

#[test]
fn a_task_follows_its_slices_pull_request_to_review_done_and_back() {
    let (dir, repo, paths) = repo_with_task_slices(&["api"], false);
    GH.with(|g| *g.borrow_mut() = Some(fake_gh(dir.path())));
    let mut h = Harness::start_in(fixture("plain_turn"), paths, Some(repo));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "api"));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::InProgress));

    // No pull request: nothing moves.
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("the first lookup", |s| {
        s.worktrees
            .iter()
            .any(|w| w.pr == dovetail_api::worktree::PrLookup::None)
    });
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::InProgress));

    // Open: review.
    set_pr(dir.path(), "api", "OPEN");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("review", |s| task_status(s, 1) == Some(TaskStatus::Review));

    // Closed without merging: back to in progress.
    set_pr(dir.path(), "api", "CLOSED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("back in progress", |s| {
        task_status(s, 1) == Some(TaskStatus::InProgress)
    });

    // Reopened, then merged: review, then done.
    set_pr(dir.path(), "api", "OPEN");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("review again", |s| {
        task_status(s, 1) == Some(TaskStatus::Review)
    });
    set_pr(dir.path(), "api", "MERGED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("done", |s| task_status(s, 1) == Some(TaskStatus::Done));

    // The user's own word is never overruled: marked to do, a merged PR does not move it.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Status(TaskStatus::Todo)],
    }));
    h.wait_for("to do", |s| task_status(s, 1) == Some(TaskStatus::Todo));
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.drain(Duration::from_millis(300));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::Todo));
    h.quit();
}

/// Decided 2026-11-16: a task the user sends back from review stays in progress until
/// something new happens: its pull request changes, or its slice reports again.
#[test]
fn a_task_sent_back_from_review_stays_in_progress_until_something_new_happens() {
    use dovetail_tools::coordination::ReportState;
    let (dir, repo, paths) = repo_with_task_slices(&["api"], false);
    GH.with(|g| *g.borrow_mut() = Some(fake_gh(dir.path())));
    let mut h = Harness::start_in(fixture("plain_turn"), paths, Some(repo));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "api"));
    set_pr(dir.path(), "api", "OPEN");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("review", |s| task_status(s, 1) == Some(TaskStatus::Review));

    // Sent back while the PR stays open: a new lookup of the same open PR moves nothing.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Status(
            TaskStatus::InProgress,
        )],
    }));
    h.wait_for("sent back", |s| {
        task_status(s, 1) == Some(TaskStatus::InProgress)
    });
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.drain(Duration::from_millis(300));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::InProgress));

    // The slice reports again: the hold ends, and done moves it to review.
    let (text, is_error) = result_text(socket_call(
        &h.socket(),
        tool("slice-api", report(ReportState::Done, "fixed", Some(42))),
    ));
    assert!(!is_error, "{text}");
    h.wait_for("review again", |s| {
        task_status(s, 1) == Some(TaskStatus::Review)
    });

    // Sent back again; then the PR is merged, which is new: done.
    h.send(Command::Task(TaskCommand::Update {
        id: TaskId(1),
        patch: vec![dovetail_api::task::TaskChange::Status(
            TaskStatus::InProgress,
        )],
    }));
    h.wait_for("sent back again", |s| {
        task_status(s, 1) == Some(TaskStatus::InProgress)
    });
    set_pr(dir.path(), "api", "MERGED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("done", |s| task_status(s, 1) == Some(TaskStatus::Done));
    h.quit();
}

#[test]
fn a_task_with_two_slices_follows_the_one_furthest_behind() {
    let (dir, repo, paths) = repo_with_task_slices(&["api", "web"], true);
    GH.with(|g| *g.borrow_mut() = Some(fake_gh(dir.path())));
    let mut h = Harness::start_in(fixture("plain_turn"), paths, Some(repo));
    h.wait_for("the slices", |s| {
        s.agents
            .iter()
            .filter(|a| a.kind == AgentKind::Slice)
            .count()
            == 2
    });
    let looked_up = |s: &Snapshot, state: dovetail_api::worktree::PrState| {
        s.worktrees
            .iter()
            .filter(|w| matches!(&w.pr, dovetail_api::worktree::PrLookup::Found(pr) if pr.state == state))
            .count()
    };

    set_pr(dir.path(), "api", "OPEN");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("one open PR seen", |s| {
        looked_up(s, dovetail_api::worktree::PrState::Open) == 1 && s.worktrees.len() == 2
    });
    h.drain(Duration::from_millis(200));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::InProgress));

    set_pr(dir.path(), "web", "OPEN");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("review", |s| task_status(s, 1) == Some(TaskStatus::Review));

    set_pr(dir.path(), "api", "MERGED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("one merged PR seen", |s| {
        looked_up(s, dovetail_api::worktree::PrState::Merged) == 1
    });
    h.drain(Duration::from_millis(200));
    assert_eq!(task_status(&h.snap, 1), Some(TaskStatus::Review));

    set_pr(dir.path(), "web", "MERGED");
    h.send(Command::Worktree(WorktreeCommand::Refresh));
    h.wait_for("done", |s| task_status(s, 1) == Some(TaskStatus::Done));
    h.quit();
}

/// The coordinator merges and archives in one turn, so no slice turn ends in between: the
/// lookup made as the slice is archived is what shows the merge.
#[test]
fn a_merge_is_seen_when_the_slice_is_archived() {
    let (dir, repo, paths) = repo_with_task_slices(&["api"], false);
    GH.with(|g| *g.borrow_mut() = Some(fake_gh(dir.path())));
    let mut h = Harness::start_in(fixture("plain_turn"), paths, Some(repo));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "api"));
    set_pr(dir.path(), "api", "MERGED");
    let socket = h.socket();
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(COORDINATOR, archive_slice("api")),
    ));
    assert!(!is_error && text.starts_with(ARCHIVED), "{text}");
    h.wait_for("done, and the slice gone", |s| {
        task_status(s, 1) == Some(TaskStatus::Done) && !s.agents.iter().any(|a| a.name == "api")
    });
    h.quit();
}

#[test]
fn the_coordinator_attaches_every_repo_and_a_slice_names_its_repo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, repos) = registered_project(dir.path(), &["api", "web"]);
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths.clone());
    prompt(&h, "hello");
    h.wait_for("the reply", replied);
    let spec = fake.started_specs()[0].clone();
    assert_eq!(spec.cwd, paths.project_home("p"));
    assert_eq!(spec.add_dirs, repos);
    let args = spec.claude_args();
    let attached: Vec<&String> = args
        .iter()
        .zip(args.iter().skip(1))
        .filter(|(flag, _)| *flag == "--add-dir")
        .map(|(_, dir)| dir)
        .collect();
    assert_eq!(attached.len(), 2, "{args:?}");
    assert_eq!(h.snap.project.as_ref().map(|p| p.repos.len()), Some(2));

    // Two repos: a slice must name one, and one the project has.
    let slice = |repo: Option<&str>| {
        Command::Agent(AgentCommand::NewSlice {
            task: None,
            name: "ui".into(),
            brief: "go".into(),
            repo: repo.map(Into::into),
        })
    };
    h.send(slice(None));
    h.send(slice(Some("docs")));
    h.drain(Duration::from_millis(200));
    assert_eq!(h.failures.len(), 2, "{:?}", h.failures);
    assert!(h.failures[0].contains("several repos"), "{:?}", h.failures);
    assert!(h.failures[1].contains("no repo `docs`"), "{:?}", h.failures);

    h.send(slice(Some("web")));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().len() < 2 {
        assert!(Instant::now() < deadline, "the slice never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    let spec = fake.started_specs()[1].clone();
    assert_eq!(spec.cwd, repos[1]);
    assert_eq!(spec.claude.worktree.as_deref(), Some("ui"));
    assert!(spec.add_dirs.is_empty());
    assert!(
        spec.env
            .iter()
            .any(|(k, v)| k == dovetail_tools::env::REPO && v == "web"),
        "{:?}",
        spec.env
    );
    h.quit();
}

/// ADR 0021 point 4: a repo added while the coordinator works is attached once its turn ends:
/// it stops, resumes with the new `--add-dir`, and is told.
#[test]
fn adding_a_repo_restarts_the_coordinator_with_it_attached_after_its_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, repos) = registered_project(dir.path(), &["api"]);
    let docs = committed_repo(dir.path(), "docs");
    // Held before its `result`: the coordinator is mid-turn when the repo is added.
    let fake = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![4],
        ..ReplayOptions::default()
    });
    let mut h = Harness::start_on(fake.clone(), paths.clone());
    prompt(&h, "hello");
    h.wait_for("the reply", replied);

    h.send(Command::Project(ProjectCommand::AddRepo {
        project: dovetail_api::project::ProjectId("p".into()),
        path: docs.clone(),
        name: None,
    }));
    h.wait_for("the project with two repos", |s| {
        s.project.as_ref().is_some_and(|p| p.repos.len() == 2)
            && s.projects
                .iter()
                .any(|p| p.id.0 == "p" && p.repos.len() == 2)
    });
    // Working: not stopped yet.
    h.drain(Duration::from_millis(100));
    assert!(!fake.sent().iter().any(|s| matches!(s, Sent::Shutdown(_))));
    assert_eq!(fake.started_specs().len(), 1);

    fake.resume();
    wait_sent_shutdown(&fake);
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "the coordinator was not restarted"
        );
        h.drain(Duration::from_millis(20));
    }
    let again = fake.started_specs()[1].clone();
    assert!(again.resume, "the same session, resumed");
    assert_eq!(again.add_dirs, vec![repos[0].clone(), docs.clone()]);
    wait_sent_containing(&fake, "repo `docs` attached at");
    h.quit();
}

#[test]
fn a_repo_with_an_open_slice_cannot_be_removed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, _repos) = registered_project(dir.path(), &["api", "web"]);
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths);
    h.send(Command::Agent(AgentCommand::NewSlice {
        task: None,
        name: "ui".into(),
        brief: "go".into(),
        repo: Some("web".into()),
    }));
    h.wait_for("the slice", |s| s.agents.iter().any(|a| a.name == "ui"));
    let project = h.snap.project.clone().expect("open project");
    let id = |name: &str| {
        project
            .repos
            .iter()
            .find(|r| r.name == name)
            .expect("repo")
            .id
    };
    h.send(Command::Project(ProjectCommand::RemoveRepo {
        project: project.id.clone(),
        repo: id("web"),
    }));
    h.drain(Duration::from_millis(200));
    assert!(
        h.failures.iter().any(|f| f.contains("open slices (ui)")),
        "{:?}",
        h.failures
    );
    h.send(Command::Project(ProjectCommand::RemoveRepo {
        project: project.id.clone(),
        repo: id("api"),
    }));
    h.wait_for("api removed", |s| {
        s.project
            .as_ref()
            .is_some_and(|p| p.repos.iter().map(|r| r.name.as_str()).eq(["web"]))
    });
    h.quit();
}

/// ADR 0021 point 8: a coordinator from before, filed under its repo's folder, starts a fresh
/// session in `home/` at the first open, seeded, and Needs you says how to reopen the old one.
#[test]
fn a_coordinator_recorded_in_its_repo_starts_fresh_in_home() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, repos) = registered_project(dir.path(), &["api"]);
    let claude = dir.path().join("claude");
    let old = dovetail_core::session::launch::transcript_path(
        &claude,
        &repos[0],
        &format!("{COORDINATOR}-session"),
    );
    seed(
        &paths,
        session_row(
            COORDINATOR,
            AgentKind::Coordinator,
            None,
            &claude,
            old.clone(),
            None,
        ),
    );
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths.clone());
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().is_empty() {
        assert!(Instant::now() < deadline, "the coordinator never started");
        h.drain(Duration::from_millis(20));
    }
    let spec = fake.started_specs()[0].clone();
    assert!(!spec.resume, "a fresh session");
    assert_ne!(spec.session_id, format!("{COORDINATOR}-session"));
    assert_eq!(spec.cwd, paths.project_home("p"));
    wait_sent_containing(&fake, "Dovetail now runs the coordinator in its own folder");
    h.wait_for("the note in Needs you", |s| {
        s.inbox.iter().any(|i| {
            matches!(&i.kind, InboxKind::Error { text }
                if text.contains("moved to its own folder") && text.contains(&format!("{COORDINATOR}-session")))
        })
    });
    h.quit();
}

fn update(id: i64) -> UpdateTask {
    UpdateTask {
        id: TaskId(id),
        status: None,
        bucket: None,
        p_level: None,
        title: None,
        notes: None,
        effort: None,
        criterion: None,
    }
}

fn write_recipe_for(paths: &Paths, project: &str, text: &str) {
    let file = paths.recipe(project);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("projects dir");
    std::fs::write(file, text).expect("recipe");
}

/// A fake `gh`: `gh pr list --head <branch> ...` prints `<dir>/<branch with _ for />.json`, or
/// `[]` when there is no such file.
fn fake_gh(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("gh");
    let text = format!(
        "#!/bin/sh\nbranch=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --head ]; then branch=$2; fi\n  \
         shift\ndone\nfile=\"{}/$(echo \"$branch\" | tr / _).json\"\nif [ -f \"$file\" ]; then cat \
         \"$file\"; else echo '[]'; fi\n",
        dir.display()
    );
    std::fs::write(&script, text).expect("fake gh");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

fn set_pr(dir: &Path, slice: &str, state: &str) {
    let text = format!(
        "[{{\"number\": 42, \"state\": \"{state}\", \"url\": \"https://example.test/pr/42\"}}]"
    );
    std::fs::write(dir.join(format!("dovetail_{slice}.json")), text).expect("pr file");
}

/// Slices `names` in a git repo, each on its own task (ids from 1, in order), all in progress.
/// With `shared`, every slice works on task 1.
fn repo_with_task_slices(names: &[&str], shared: bool) -> (TempDir, PathBuf, Paths) {
    use dovetail_api::task::{NewTask, TaskChange};
    let (dir, repo, paths) = repo_with_slices(names);
    let db = dovetail_core::db::Db::open(&paths, Some("p")).expect("db");
    let mut rows = db.load_agents().wait().expect("agents");
    for (index, name) in names.iter().enumerate() {
        let task = if shared && index > 0 {
            TaskId(1)
        } else {
            let created = db
                .create_task(
                    NewTask {
                        title: format!("task for {name}"),
                        p_level: None,
                        bucket: None,
                        notes: String::new(),
                        follow_up_of: None,
                        pr: None,
                        related: Vec::new(),
                        effort: None,
                        criterion: None,
                    },
                    false,
                )
                .wait()
                .expect("task");
            let id = created[0].id;
            db.update_task(id, vec![TaskChange::Status(TaskStatus::InProgress)])
                .wait()
                .expect("status");
            id
        };
        let row = rows
            .iter_mut()
            .find(|r| r.agent.name == *name)
            .expect("slice row");
        row.agent.task = Some(task);
        db.upsert_agent(row.clone()).wait().expect("agent");
    }
    drop(db);
    (dir, repo, paths)
}

/// Project `p`, registered in the registry with a repo for each of `names`, and the paths
/// under `dir` it lives in. The next harness opens it.
fn registered_project(dir: &Path, names: &[&str]) -> (Paths, Vec<PathBuf>) {
    let paths = Paths {
        data: dir.join("data"),
        config: dir.join("config"),
        state: dir.join("state"),
        runtime: dir.join("run"),
    };
    let repos: Vec<PathBuf> = names.iter().map(|n| committed_repo(dir, n)).collect();
    let db = dovetail_core::db::Db::open(&paths, None).expect("registry");
    let mut project = db
        .create_project("p".into(), "work".into(), None, None, None)
        .wait()
        .expect("project");
    for repo in &repos {
        let new = dovetail_core::projects::repo_at(repo, None).expect("repo");
        project = db.add_repo("p".into(), new).wait().expect("add");
    }
    drop(db);
    PROJECT.with(|p| *p.borrow_mut() = Some(project));
    (paths, repos)
}

fn replied(s: &Snapshot) -> bool {
    s.conversations
        .get(&AgentId(COORDINATOR.into()))
        .is_some_and(|t| t.entries.iter().any(|e| e.kind == EntryKind::Assistant))
}

// --- ADR 0031: the project's working directory ---

/// Project `p` as [`registered_project`], with `working_dir` (created) as its folder.
fn registered_project_in(dir: &Path, names: &[&str], working_dir: &Path) -> (Paths, Vec<PathBuf>) {
    let (paths, repos) = registered_project(dir, names);
    std::fs::create_dir_all(working_dir).unwrap();
    let db = dovetail_core::db::Db::open(&paths, None).expect("registry");
    let project = db
        .set_working_dir("p".into(), Some(working_dir.canonicalize().unwrap()))
        .wait()
        .expect("working dir");
    drop(db);
    PROJECT.with(|p| *p.borrow_mut() = Some(project));
    (paths, repos)
}

/// The coordinator's first launch, after a prompt.
fn first_coordinator_spec(paths: Paths) -> (Harness, dovetail_driver::FakeDriver) {
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths);
    prompt(&h, "hello");
    h.wait_for("the reply", replied);
    (h, fake)
}

/// Setup 1: a standalone folder, the repo elsewhere: the coordinator runs in the folder and
/// gets the repo with `--add-dir`.
#[test]
fn a_standalone_working_dir_runs_the_coordinator_there_with_every_repo_attached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wd = dir.path().join("Notes");
    let (paths, repos) = registered_project_in(dir.path(), &["api"], &wd);
    let (h, fake) = first_coordinator_spec(paths);
    let spec = fake.started_specs()[0].clone();
    assert_eq!(spec.cwd, wd.canonicalize().unwrap());
    assert_eq!(spec.add_dirs, repos);
    h.quit();
}

/// Setup 2: a parent folder holding one repo: only the repo outside it is attached.
#[test]
fn a_parent_working_dir_attaches_only_the_repos_outside_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("Work")).unwrap();
    let wd = dir.path().join("Work");
    let (paths, repos) = registered_project_in(dir.path(), &["Work/api", "web"], &wd);
    let (h, fake) = first_coordinator_spec(paths);
    let spec = fake.started_specs()[0].clone();
    assert_eq!(spec.cwd, wd.canonicalize().unwrap());
    assert_eq!(spec.add_dirs, vec![repos[1].clone()]);
    h.quit();
}

/// Setup 3, set from the TUI: the coordinator's next start is a fresh session in the repo root
/// with nothing attached twice, `.dovetail/` goes into `.git/info/exclude` (never
/// `.gitignore`), and the old `home/` is left as it was.
#[test]
fn setting_the_repo_root_as_working_dir_restarts_the_coordinator_there() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, repos) = registered_project(dir.path(), &["api"]);
    let repo = repos[0].clone();
    std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    let home = paths.project_home("p");
    let (mut h, fake) = first_coordinator_spec(paths.clone());
    assert_eq!(fake.started_specs()[0].cwd, home);
    std::fs::write(home.join("mine.txt"), "keep me").unwrap();

    h.send(Command::Project(ProjectCommand::SetWorkingDir {
        id: dovetail_api::project::ProjectId("p".into()),
        path: Some(repo.clone()),
    }));
    h.wait_for("the new folder", |s| {
        s.project
            .as_ref()
            .is_some_and(|p| p.working_dir.as_ref() == Some(&repo))
    });
    // The replayed session has exited after its turn: the fresh start waits for the next one.
    prompt(&h, "again");
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "the coordinator was not restarted"
        );
        h.drain(Duration::from_millis(20));
    }
    let again = fake.started_specs()[1].clone();
    assert!(!again.resume, "a fresh session in the new folder");
    assert_eq!(again.cwd, repo);
    assert!(again.add_dirs.is_empty(), "{:?}", again.add_dirs);
    wait_sent_containing(&fake, "working directory changed from");
    h.wait_for("the activity note naming the old folder", |s| {
        s.activity
            .iter()
            .any(|a| a.text.contains(&home.display().to_string()) && a.text.contains("untouched"))
    });
    assert_eq!(
        h.snap.project.as_ref().and_then(|p| p.working_dir.clone()),
        Some(repo.clone())
    );

    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.matches(".dovetail/").count(), 1, "{exclude}");
    assert_eq!(
        std::fs::read_to_string(repo.join(".gitignore")).unwrap(),
        "target/\n"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("mine.txt")).unwrap(),
        "keep me"
    );
    h.quit();
}

/// A folder that does not exist yet is created; one another project has is refused, naming it.
#[test]
fn set_working_dir_creates_a_new_folder_and_refuses_another_projects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, _repos) = registered_project(dir.path(), &["api"]);
    let taken = dir.path().join("Taken");
    std::fs::create_dir_all(&taken).unwrap();
    let db = dovetail_core::db::Db::open(&paths, None).expect("registry");
    db.create_project(
        "q".into(),
        "other".into(),
        None,
        Some(taken.canonicalize().unwrap()),
        None,
    )
    .wait()
    .expect("q");
    drop(db);
    let mut h = Harness::start_on(fixture("plain_turn"), paths);
    let p = dovetail_api::project::ProjectId("p".into());

    h.send(Command::Project(ProjectCommand::SetWorkingDir {
        id: p.clone(),
        path: Some(taken.clone()),
    }));
    h.drain(Duration::from_millis(300));
    assert!(
        h.failures
            .iter()
            .any(|f| f.contains("already the working directory of project q")),
        "{:?}",
        h.failures
    );

    let fresh = dir.path().join("Brand/new");
    h.send(Command::Project(ProjectCommand::SetWorkingDir {
        id: p,
        path: Some(fresh.clone()),
    }));
    h.wait_for("the new folder", |s| {
        s.project
            .as_ref()
            .and_then(|p| p.working_dir.as_ref())
            .is_some_and(|d| d.ends_with("Brand/new"))
    });
    assert!(fresh.is_dir());
    h.quit();
}

/// ADR 0031 §5: a working directory removed outside Dovetail is never recreated empty; the
/// coordinator does not start and the user is told.
#[test]
fn a_vanished_working_dir_stops_the_coordinator_from_starting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wd = dir.path().join("Gone");
    let (paths, _repos) = registered_project_in(dir.path(), &["api"], &wd);
    std::fs::remove_dir(&wd).unwrap();
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths);
    prompt(&h, "hello");
    h.wait_until("the refusal to start", |h| {
        h.failures.iter().any(|f| f.contains("does not exist"))
    });
    assert!(fake.started_specs().is_empty());
    assert!(!wd.exists());
    h.quit();
}

/// ADR 0031 amendment (transitional): a working directory without git and no repos is not a
/// research project; its slices run in the folder itself, without a worktree.
#[test]
fn a_non_git_working_dir_project_runs_slices_in_the_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = test_paths(dir.path());
    let wd = dir.path().join("helix");
    std::fs::create_dir_all(&wd).unwrap();
    let wd = wd.canonicalize().unwrap();
    let db = dovetail_core::db::Db::open(&paths, None).expect("registry");
    let project = db
        .create_project("p".into(), "helix".into(), None, Some(wd.clone()), None)
        .wait()
        .expect("project");
    drop(db);
    assert!(!project.is_research());
    PROJECT.with(|p| *p.borrow_mut() = Some(project));
    let fake = fixture("plain_turn");
    let mut h = Harness::start_on(fake.clone(), paths);
    assert_eq!(
        h.snap.project.as_ref().map(|p| p.kind),
        Some(dovetail_api::project::ProjectKind::Code)
    );
    h.send(Command::Agent(AgentCommand::NewSlice {
        task: None,
        name: "ui".into(),
        brief: "go".into(),
        repo: None,
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the slice never started: {:?}",
            h.failures
        );
        h.drain(Duration::from_millis(20));
    }
    let spec = fake.started_specs()[0].clone();
    assert_eq!(spec.cwd, wd);
    assert_eq!(spec.claude.worktree, None);
    h.quit();
}

/// ADR 0031 §5: a working directory set while the coordinator works restarts it once its turn
/// ends, as a fresh session in the new folder seeded with the open tasks.
#[test]
fn a_working_dir_set_mid_turn_restarts_the_coordinator_fresh_after_its_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (paths, repos) = registered_project(dir.path(), &["api"]);
    let fake = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![4],
        ..ReplayOptions::default()
    });
    let mut h = Harness::start_on(fake.clone(), paths.clone());
    prompt(&h, "hello");
    h.wait_for("the reply", replied);
    let wd = dir.path().canonicalize().unwrap().join("Notes");
    h.send(Command::Project(ProjectCommand::SetWorkingDir {
        id: dovetail_api::project::ProjectId("p".into()),
        path: Some(wd.clone()),
    }));
    h.wait_for("the new folder", |s| {
        s.project
            .as_ref()
            .is_some_and(|p| p.working_dir.as_ref() == Some(&wd))
    });
    // Working: not stopped yet.
    h.drain(Duration::from_millis(100));
    assert!(!fake.sent().iter().any(|s| matches!(s, Sent::Shutdown(_))));

    fake.resume();
    wait_sent_shutdown(&fake);
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.started_specs().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "the coordinator was not restarted"
        );
        h.drain(Duration::from_millis(20));
    }
    let again = fake.started_specs()[1].clone();
    assert!(!again.resume, "a fresh session");
    assert_eq!(again.cwd, wd);
    assert_eq!(again.add_dirs, repos);
    wait_sent_containing(&fake, "working directory changed from");
    h.quit();
}

#[test]
fn effort_lead_starts_with_priming_prompt_guards_defaults_and_closes_cleanly() {
    use dovetail_api::decision::{DecisionCommand, NewDecision};
    use dovetail_api::effort::{
        CriterionState, EffortChange, EffortStatus, UNSORTED_EFFORT, WhereWasI,
    };
    use dovetail_api::task::NewTask;
    use dovetail_tools::{
        Tool,
        coordination::ClaimCriterion,
        coordination::CoordinationTool,
        design::{DeclareVariants, DesignTool},
        report::{LogDecision, ReportTool},
        task::{CreateTask, TaskTool},
    };

    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());

    // Refuses Unsorted.
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort: UNSORTED_EFFORT,
        brief: None,
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.failures.is_empty() && Instant::now() < deadline {
        h.drain(Duration::from_millis(20));
    }
    assert!(
        h.failures
            .iter()
            .any(|f| f.contains("cannot start an effort lead for Unsorted")),
        "{:?}",
        h.failures
    );
    h.failures.clear();

    let effort = create_effort(&mut h, "providers", "providers");
    h.send(Command::Effort(EffortCommand::Update {
        id: effort,
        patch: vec![EffortChange::QuestionOrGoal(
            "Compare payment providers".into(),
        )],
    }));
    h.send(Command::Effort(EffortCommand::AddCriterion {
        effort,
        text: "Fees compared".into(),
    }));
    h.send(Command::Effort(EffortCommand::SetWhereWasI {
        id: effort,
        where_was_i: WhereWasI {
            last_done: "Listed candidates".into(),
            waits_on_you: "Pick region".into(),
            next_step: "Check Stripe fees".into(),
        },
    }));
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "Audit fees".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: Vec::new(),
        effort: Some(effort),
        criterion: None,
    })));
    h.wait_for("task and criterion", |s| {
        !s.tasks.is_empty() && effort_named(s, "providers").is_some_and(|e| !e.criteria.is_empty())
    });
    let task_id = h.snap.tasks[0].id;
    let criterion_id = effort_named(&h.snap, "providers").unwrap().criteria[0].id;
    h.send(Command::Decision(DecisionCommand::Log(NewDecision {
        task: task_id,
        text: "Use EUR baseline".into(),
        why: Some("Primary market".into()),
        alternatives: Vec::new(),
        supersedes: None,
    })));
    h.wait_for("decision logged", |s| !s.decisions.is_empty());

    // Start the effort lead with a user brief.
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort,
        brief: Some("Focus on EU SEPA first".into()),
    }));
    let lead_id = AgentId("effort-providers".into());
    h.wait_for("effort lead started", |s| {
        s.agents.iter().any(|a| {
            a.id == lead_id && a.kind == AgentKind::EffortLead && a.effort_id == Some(effort)
        })
    });
    wait_sent_containing(&fake, "Compare payment providers");
    let sent_prompt = fake
        .sent()
        .into_iter()
        .find_map(|s| match s {
            Sent::User(t) if t.contains("Compare payment providers") => Some(t),
            _ => None,
        })
        .expect("priming prompt sent");
    for expected in [
        "effort lead for `providers`",
        "Compare payment providers",
        "Fees compared",
        "Listed candidates",
        "Pick region",
        "Check Stripe fees",
        "Audit fees",
        "Use EUR baseline",
        "Focus on EU SEPA first",
        ".coordinator",
    ] {
        assert!(
            sent_prompt.contains(expected),
            "priming prompt missing {expected:?}:\n{sent_prompt}"
        );
    }

    // Duplicate effort lead is refused.
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort,
        brief: None,
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.failures.is_empty() && Instant::now() < deadline {
        h.drain(Duration::from_millis(20));
    }
    assert!(
        h.failures
            .iter()
            .any(|f| f.contains("already has an active effort lead")),
        "{:?}",
        h.failures
    );
    h.failures.clear();

    // MCP tool checks for Role::EffortLead.
    let socket = h.socket();
    // tasks_create defaults to the effort lead's effort_id.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Task(TaskTool::Create(CreateTask {
                title: "Check Wise fees".into(),
                p_level: None,
                bucket: None,
                notes: String::new(),
                follow_up_of: None,
                related: Vec::new(),
                effort: None,
                criterion: None,
            })),
        ),
    ));
    assert!(!is_error, "{text}");
    h.wait_for("created task", |s| {
        s.tasks.iter().any(|t| t.title == "Check Wise fees")
    });
    let created = h
        .snap
        .tasks
        .iter()
        .find(|t| t.title == "Check Wise fees")
        .unwrap();
    assert_eq!(created.effort, effort);

    // coordination_claim_criterion is allowed.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Coordination(CoordinationTool::ClaimCriterion(ClaimCriterion {
                title: None,
                criterion: criterion_id,
                evidence: "fee table".into(),
            })),
        ),
    ));
    assert!(!is_error, "{text}");
    h.wait_for("criterion claimed", |s| {
        effort_named(s, "providers").is_some_and(|e| e.criteria[0].state == CriterionState::Claimed)
    });

    // core_log_decision without task is refused (same as Coordinator); with task succeeds.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Report(ReportTool::LogDecision(LogDecision {
                task: None,
                decision: "No task".into(),
                why: None,
                alternatives: Vec::new(),
                supersedes: None,
            })),
        ),
    ));
    assert!(is_error, "expected error without task, got: {text}");
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Report(ReportTool::LogDecision(LogDecision {
                task: Some(task_id),
                decision: "Pick SEPA instant".into(),
                why: None,
                alternatives: Vec::new(),
                supersedes: None,
            })),
        ),
    ));
    assert!(!is_error, "{text}");

    // design_declare_variants is NOT in EffortLead's suites.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Design(DesignTool::DeclareVariants(DeclareVariants {
                slots: Vec::new(),
            })),
        ),
    ));
    assert!(
        is_error && text.contains("not in this session's tool suites"),
        "{text}"
    );

    // Close effort lead cleanly without affecting the effort's tasks.
    let task_count = h.snap.tasks.len();
    h.send(Command::Agent(AgentCommand::CloseSlice {
        agent: lead_id.clone(),
    }));
    h.wait_for("effort lead closed", |s| {
        !s.agents.iter().any(|a| a.id == lead_id)
    });
    assert_eq!(h.snap.tasks.len(), task_count);

    // Closed effort refuses StartEffortLead.
    h.send(Command::Effort(EffortCommand::Update {
        id: effort,
        patch: vec![EffortChange::Status(EffortStatus::Closed)],
    }));
    h.wait_for("effort closed", |s| {
        effort_named(s, "providers").is_some_and(|e| e.status == EffortStatus::Closed)
    });
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort,
        brief: None,
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.failures.is_empty() && Instant::now() < deadline {
        h.drain(Duration::from_millis(20));
    }
    assert!(
        h.failures.iter().any(|f| f.contains("is closed")),
        "{:?}",
        h.failures
    );
    h.quit();
}

#[test]
fn slice_report_wakes_active_effort_lead_and_mirrors_silently_to_coordinator() {
    use dovetail_api::task::NewTask;
    use dovetail_tools::{
        Tool,
        coordination::{CoordinationTool, Report, ReportState},
    };

    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    let effort = create_effort(&mut h, "providers", "providers");
    h.send(Command::Task(TaskCommand::Create(NewTask {
        title: "Audit fees".into(),
        p_level: None,
        bucket: None,
        notes: String::new(),
        follow_up_of: None,
        pr: None,
        related: Vec::new(),
        effort: Some(effort),
        criterion: None,
    })));
    h.wait_for("task", |s| !s.tasks.is_empty());
    let task_id = h.snap.tasks[0].id;

    // Start an effort lead and a slice on that effort's task.
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort,
        brief: None,
    }));
    let lead_id = AgentId("effort-providers".into());
    h.wait_for("effort lead", |s| s.agents.iter().any(|a| a.id == lead_id));

    h.send(Command::Agent(AgentCommand::NewSlice {
        task: Some(task_id),
        name: "fees".into(),
        brief: "check fees".into(),
        repo: None,
    }));
    h.wait_for("slice ready", |s| s.agents.iter().any(|a| a.name == "fees"));
    let slice_id = h
        .snap
        .agents
        .iter()
        .find(|a| a.name == "fees")
        .unwrap()
        .id
        .clone();

    // Wait for initial priming/brief turns to settle, then record coordinator conversation & specs.
    h.drain(Duration::from_millis(150));
    let coord_id = AgentId(COORDINATOR.into());
    let coord_specs_before = fake
        .started_specs()
        .iter()
        .filter(|s| {
            s.name
                .as_deref()
                .is_some_and(|n| n.ends_with(".coordinator"))
        })
        .count();

    // Slice reports progress -> wakes ONLY the effort lead, mirrors silent [effort] line to coordinator.
    let socket = h.socket();
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            &slice_id.0,
            Tool::Coordination(CoordinationTool::Report(Report {
                state: ReportState::Progress,
                summary: "Stripe fees verified".into(),
                pr: None,
            })),
        ),
    ));
    assert!(!is_error, "{text}");
    assert!(text.contains("effort-providers"), "{text}");

    wait_sent_containing(&fake, "Stripe fees verified");
    h.wait_for("mirrored to coordinator", |s| {
        s.conversations.get(&coord_id).is_some_and(|c| {
            c.entries.iter().any(|e| {
                e.kind == EntryKind::AgentMessage
                    && e.effort == Some(effort)
                    && e.text.contains("Stripe fees verified")
            })
        })
    });
    // Coordinator was NOT woken (still no coordinator session started).
    let coord_specs_after = fake
        .started_specs()
        .iter()
        .filter(|s| {
            s.name
                .as_deref()
                .is_some_and(|n| n.ends_with(".coordinator"))
        })
        .count();
    assert_eq!(
        coord_specs_before, coord_specs_after,
        "project coordinator must not be woken when an effort lead is active"
    );

    // Effort lead reports milestone to project coordinator -> DOES wake coordinator with effort tag.
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            "effort-providers",
            Tool::Coordination(CoordinationTool::Report(Report {
                state: ReportState::Progress,
                summary: "Milestone 1 complete".into(),
                pr: None,
            })),
        ),
    ));
    assert!(!is_error, "{text}");
    wait_sent_containing(&fake, "Report from effort lead effort-providers");
    h.wait_for("coordinator woken with effort lead report", |s| {
        s.conversations.get(&coord_id).is_some_and(|c| {
            c.entries.iter().any(|e| {
                e.kind == EntryKind::AgentMessage
                    && e.effort == Some(effort)
                    && e.text.contains("Milestone 1 complete")
            })
        })
    });
    let coord_specs_after_lead = fake
        .started_specs()
        .iter()
        .filter(|s| {
            s.name
                .as_deref()
                .is_some_and(|n| n.ends_with(".coordinator"))
        })
        .count();
    assert!(
        coord_specs_after_lead > coord_specs_before,
        "effort lead report must wake the project coordinator"
    );
    h.quit();
}

#[test]
fn efforts_mcp_tools_manage_efforts_criteria_where_was_i_and_tasks() {
    use dovetail_api::effort::{
        CriterionId, CriterionState, EffortChange, EffortId, EffortKind, EffortStatus,
        UNSORTED_EFFORT,
    };
    use dovetail_tools::coordination::ClaimCriterion;
    use dovetail_tools::effort::{
        AddCriterion, CreateEffort, EffortTool, ListEfforts, RemoveCriterion, SetWhereWasI,
        UpdateCriterion, UpdateEffort,
    };
    use dovetail_tools::task::CreateTask;

    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let socket = h.socket();
    let call = |agent: &str, t: Tool| result_text(socket_call(&socket, tool(agent, t)));

    // Create two efforts over MCP.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::Create(CreateEffort {
            name: "Guest Checkout!".into(),
            kind: EffortKind::Feature,
            question_or_goal: "A buyer can pay without an account".into(),
        })),
    );
    assert!(
        !is_error && text.contains("effort 2 (guest-checkout)"),
        "{text}"
    );
    h.wait_for("guest-checkout effort", |s| {
        effort_named(s, "guest-checkout").is_some()
    });
    let effort_a = effort_named(&h.snap, "guest-checkout").unwrap().id;

    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::Create(CreateEffort {
            name: "Billing Cleanup".into(),
            kind: EffortKind::Cleanup,
            question_or_goal: "Remove old webhooks".into(),
        })),
    );
    assert!(
        !is_error && text.contains("effort 3 (billing-cleanup)"),
        "{text}"
    );
    h.wait_for("billing-cleanup effort", |s| {
        effort_named(s, "billing-cleanup").is_some()
    });
    let effort_b = effort_named(&h.snap, "billing-cleanup").unwrap().id;

    // Duplicate effort name is refused.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::Create(CreateEffort {
            name: "guest_checkout".into(),
            kind: EffortKind::Fix,
            question_or_goal: String::new(),
        })),
    );
    assert!(is_error && text.contains("already an effort"), "{text}");

    // Update name, kind, and question_or_goal.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::Update(UpdateEffort {
            id: effort_a,
            name: Some("Guest Pay".into()),
            kind: Some(EffortKind::Experiment),
            question_or_goal: Some("Try frictionless guest checkout".into()),
        })),
    );
    assert!(!is_error && text.contains("effort 2 (guest-pay)"), "{text}");
    h.wait_for("updated effort", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| {
            e.kind == EffortKind::Experiment
                && e.question_or_goal == "Try frictionless guest checkout"
        })
    });

    // Renaming Unsorted is refused.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::Update(UpdateEffort {
            id: UNSORTED_EFFORT,
            name: Some("misc".into()),
            kind: None,
            question_or_goal: None,
        })),
    );
    assert!(
        is_error && text.contains("Unsorted cannot be renamed"),
        "{text}"
    );

    // Partial update & clearing of "where was I".
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::SetWhereWasI(SetWhereWasI {
            effort: effort_a,
            last_done: Some("API merged".into()),
            waits_on_you: Some("Review PR #42".into()),
            next_step: Some("Receipt email".into()),
        })),
    );
    assert!(!is_error && text.contains("effort 2 (guest-pay)"), "{text}");
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::SetWhereWasI(SetWhereWasI {
            effort: effort_a,
            last_done: None,
            waits_on_you: Some(String::new()),
            next_step: Some("Ship to staging".into()),
        })),
    );
    assert!(!is_error, "{text}");
    h.wait_for("partial where_was_i", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| {
            e.where_was_i.last_done == "API merged"
                && e.where_was_i.waits_on_you.is_empty()
                && e.where_was_i.next_step == "Ship to staging"
        })
    });

    // Add criteria: c1 will become Met, c2 will stay Open/Claimed and be removed.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::AddCriterion(AddCriterion {
            effort: effort_a,
            text: "pay as guest".into(),
        })),
    );
    assert!(
        !is_error && text.contains("criterion 1") && text.contains("effort 2 (guest-pay)"),
        "{text}"
    );
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::AddCriterion(AddCriterion {
            effort: effort_a,
            text: "receipt email sent".into(),
        })),
    );
    assert!(!is_error && text.contains("criterion 2"), "{text}");
    h.wait_for("two criteria", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| e.criteria.len() == 2)
    });
    let c1 = CriterionId(1);
    let c2 = CriterionId(2);

    // Claim c1, user approves it -> Met.
    let (_, is_error) = call(
        COORDINATOR,
        Tool::Coordination(CoordinationTool::ClaimCriterion(ClaimCriterion {
            title: None,
            criterion: c1,
            evidence: "PR #41".into(),
        })),
    );
    assert!(!is_error);
    h.send(Command::Effort(EffortCommand::ApproveCriterion { id: c1 }));
    h.wait_for("c1 met", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| e.criteria[0].state == CriterionState::Met)
    });

    // Rewording a Met criterion is allowed and preserves state & evidence.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::UpdateCriterion(UpdateCriterion {
            id: c1,
            text: "pay as guest end to end".into(),
        })),
    );
    assert!(!is_error && text.contains("effort 2 (guest-pay)"), "{text}");
    h.wait_for("c1 reworded", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| {
            e.criteria[0].text == "pay as guest end to end"
                && e.criteria[0].state == CriterionState::Met
                && e.criteria[0].evidence.as_deref() == Some("PR #41")
        })
    });

    // Removing a Met criterion is refused.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::RemoveCriterion(RemoveCriterion { id: c1 })),
    );
    assert!(
        is_error && text.contains("met") && text.contains("return it to open"),
        "{text}"
    );

    // Create a task tied to effort_a and c2 via tasks_create.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Create(CreateTask {
            title: "Build receipt mailer".into(),
            notes: "Use Postmark".into(),
            p_level: Some(PLevel::P1),
            bucket: Some(Bucket::Next),
            follow_up_of: None,
            related: vec![],
            effort: Some(effort_a),
            criterion: Some(c2),
        })),
    );
    assert!(!is_error && text.contains("effort 2 (guest-pay)"), "{text}");
    h.wait_for("task created in effort_a", |s| {
        s.tasks.iter().any(|t| {
            t.title == "Build receipt mailer" && t.effort == effort_a && t.criterion == Some(c2)
        })
    });
    let task_id = h
        .snap
        .tasks
        .iter()
        .find(|t| t.title == "Build receipt mailer")
        .unwrap()
        .id;

    // Mismatched criterion on tasks_create is refused.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Create(CreateTask {
            title: "Wrong effort".into(),
            notes: String::new(),
            p_level: None,
            bucket: None,
            follow_up_of: None,
            related: vec![],
            effort: Some(effort_b),
            criterion: Some(c2),
        })),
    );
    assert!(is_error && text.contains("belongs to effort 2"), "{text}");

    // tasks_list and tasks_get show effort & criterion.
    let (list_text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::List(ListTasks::default())),
    );
    assert!(!is_error, "{list_text}");
    assert!(
        list_text.contains("effort:guest-pay · criterion:2"),
        "{list_text}"
    );
    let (get_text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Get(GetTask { id: task_id })),
    );
    assert!(!is_error, "{get_text}");
    assert!(get_text.contains("Effort: 2 (guest-pay)"), "{get_text}");
    assert!(
        get_text.contains("Criterion: 2 — receipt email sent"),
        "{get_text}"
    );

    // efforts_list shows open efforts, criteria + evidence, where_was_i, and tasks; omits closed.
    h.send(Command::Effort(EffortCommand::Update {
        id: effort_b,
        patch: vec![EffortChange::Status(EffortStatus::Closed)],
    }));
    h.wait_for("effort_b closed", |s| {
        effort_named(s, "billing-cleanup").is_some_and(|e| e.status == EffortStatus::Closed)
    });
    let (open_efforts, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::List(ListEfforts {
            include_closed: false,
        })),
    );
    assert!(!is_error, "{open_efforts}");
    for want in [
        "## Effort 2: guest-pay [experiment · open]",
        "Goal: Try frictionless guest checkout",
        "- Last done: API merged",
        "- Next step: Ship to staging",
        "- [1] [met] pay as guest end to end — evidence: PR #41",
        "- [2] [open] receipt email sent",
        "Build receipt mailer",
    ] {
        assert!(
            open_efforts.contains(want),
            "missing {want:?} in:\n{open_efforts}"
        );
    }
    assert!(!open_efforts.contains("billing-cleanup"), "{open_efforts}");
    let (all_efforts, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::List(ListEfforts {
            include_closed: true,
        })),
    );
    assert!(!is_error, "{all_efforts}");
    assert!(
        all_efforts.contains("## Effort 3: billing-cleanup [cleanup · closed]"),
        "{all_efforts}"
    );

    // Removing an open criterion clears criterion_id on tasks serving it and emits TaskEvent::Upserted.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::RemoveCriterion(RemoveCriterion { id: c2 })),
    );
    assert!(
        !is_error
            && text.contains("effort 2 (guest-pay)")
            && text.contains("cleared criterion on 1 task"),
        "{text}"
    );
    h.wait_for("criterion removed and task cleared", |s| {
        effort_named(s, "guest-pay").is_some_and(|e| e.criteria.len() == 1)
            && s.tasks
                .iter()
                .any(|t| t.id == task_id && t.criterion.is_none())
    });

    // tasks_update: set criterion, clear criterion with null, move effort, refuse closed effort.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Update(UpdateTask {
            criterion: Some(Some(c1)),
            ..update(task_id.0)
        })),
    );
    assert!(!is_error && text.contains("criterion:1"), "{text}");

    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Update(UpdateTask {
            criterion: Some(None),
            ..update(task_id.0)
        })),
    );
    assert!(!is_error && !text.contains("criterion:"), "{text}");

    // Re-attach c1 then move to Unsorted without specifying criterion -> clears criterion cleanly.
    let (_, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Update(UpdateTask {
            criterion: Some(Some(c1)),
            ..update(task_id.0)
        })),
    );
    assert!(!is_error);
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Update(UpdateTask {
            effort: Some(UNSORTED_EFFORT),
            ..update(task_id.0)
        })),
    );
    assert!(
        !is_error && text.contains("effort:unsorted") && !text.contains("criterion:"),
        "{text}"
    );

    // Moving a task to a closed effort fails without applying title changes.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Task(TaskTool::Update(UpdateTask {
            effort: Some(effort_b),
            title: Some("Should not change".into()),
            ..update(task_id.0)
        })),
    );
    assert!(is_error && text.contains("is closed"), "{text}");
    assert!(
        h.snap
            .tasks
            .iter()
            .any(|t| t.id == task_id && t.title == "Build receipt mailer")
    );

    // Slice role is denied all efforts_* tools.
    h.send(Command::Agent(AgentCommand::NewSlice {
        repo: None,
        task: Some(task_id),
        name: "work".into(),
        brief: "go".into(),
    }));
    h.wait_for("slice started", |s| {
        s.agents.iter().any(|a| a.name == "work")
    });
    for denied in [
        Tool::Effort(EffortTool::List(ListEfforts::default())),
        Tool::Effort(EffortTool::Create(CreateEffort {
            name: "nope".into(),
            kind: EffortKind::Fix,
            question_or_goal: String::new(),
        })),
        Tool::Effort(EffortTool::Update(UpdateEffort {
            id: effort_a,
            name: None,
            kind: Some(EffortKind::Fix),
            question_or_goal: None,
        })),
        Tool::Effort(EffortTool::AddCriterion(AddCriterion {
            effort: effort_a,
            text: "nope".into(),
        })),
        Tool::Effort(EffortTool::UpdateCriterion(UpdateCriterion {
            id: c1,
            text: "nope".into(),
        })),
        Tool::Effort(EffortTool::RemoveCriterion(RemoveCriterion { id: c1 })),
        Tool::Effort(EffortTool::SetWhereWasI(SetWhereWasI {
            effort: effort_a,
            last_done: Some("nope".into()),
            waits_on_you: None,
            next_step: None,
        })),
    ] {
        let name = denied.name();
        let (text, is_error) = call("slice-work", denied);
        assert!(
            is_error && text.contains("not in this session's tool suites"),
            "{name}: {text}"
        );
    }

    // EffortLead IS allowed efforts_* tools.
    h.send(Command::Agent(AgentCommand::StartEffortLead {
        effort: effort_a,
        brief: None,
    }));
    h.wait_for("effort lead started", |s| {
        s.agents
            .iter()
            .any(|a| a.kind == AgentKind::EffortLead && a.effort_id == Some(effort_a))
    });
    let lead_id = h
        .snap
        .agents
        .iter()
        .find(|a| a.kind == AgentKind::EffortLead && a.effort_id == Some(effort_a))
        .unwrap()
        .id
        .0
        .clone();
    let (text, is_error) = call(
        &lead_id,
        Tool::Effort(EffortTool::List(ListEfforts::default())),
    );
    assert!(!is_error && text.contains("guest-pay"), "{text}");

    // Unknown effort id on SetWhereWasI fails cleanly.
    let (text, is_error) = call(
        COORDINATOR,
        Tool::Effort(EffortTool::SetWhereWasI(SetWhereWasI {
            effort: EffortId(999),
            last_done: Some("x".into()),
            waits_on_you: None,
            next_step: None,
        })),
    );
    assert!(is_error && text.contains("no effort 999"), "{text}");

    h.quit();
}
