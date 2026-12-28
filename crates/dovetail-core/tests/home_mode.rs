//! Integration tests for Home mode (`Resolution::Home`, task #47): bare `dvtl` launches into
//! Home without auto-opening a project, opens `<data>/home/state.db`, populates cross-project
//! Needs you in the initial snapshot, and forwards an optional prompt on `ProjectCommand::Open`.

mod common;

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
use dovetail_driver::{FakeDriver, Sent};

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
            options: Vec::new(),
            round: None,
            title: None,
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
        turn_timeouts: Default::default(),
        systemctl: None,
        systemctl_timeout: None,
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

fn single_turn_ndjson(reply: &str) -> String {
    [
        r#"{"type":"system","subtype":"init","session_id":"s-home","cwd":"/tmp","permissionMode":"dontAsk"}"#.to_owned(),
        format!(
            r#"{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"text","text":"{reply}"}}]}},"parent_tool_use_id":null}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"result":"{reply}","total_cost_usd":0.01}}"#
        ),
    ]
    .join("\n")
}

fn two_turn_ndjson(first: &str, second: &str) -> String {
    [
        r#"{"type":"system","subtype":"init","session_id":"s-home","cwd":"/tmp","permissionMode":"dontAsk"}"#.to_owned(),
        format!(
            r#"{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"text","text":"{first}"}}]}},"parent_tool_use_id":null}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"result":"{first}","total_cost_usd":0.01}}"#
        ),
        r#"{"type":"system","subtype":"init","session_id":"s-home","cwd":"/tmp","permissionMode":"dontAsk"}"#.to_owned(),
        format!(
            r#"{{"type":"assistant","message":{{"id":"m2","content":[{{"type":"text","text":"{second}"}}]}},"parent_tool_use_id":null}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"result":"{second}","total_cost_usd":0.02}}"#
        ),
    ]
    .join("\n")
}

fn test_options(
    dir: &std::path::Path,
    driver: Arc<FakeDriver>,
    launch_cwd: Option<std::path::PathBuf>,
    initial_prompt: Option<String>,
) -> CoreOptions {
    CoreOptions {
        drivers: Drivers::single(driver),
        exe: "/usr/bin/dovetail".into(),
        tasks_dir: Some(dir.join("claude-tasks")),
        editor: None,
        claude: None,
        processes: None,
        memory_caps: false,
        check_claude: false,
        scopes: None,
        upgrade: None,
        opener: None,
        gh: None,
        launch_cwd,
        initial_prompt,
        turn_timeouts: Default::default(),
        systemctl: None,
        systemctl_timeout: None,
    }
}

fn recv_snapshot(link: &dovetail_api::CoreLink) -> dovetail_api::Snapshot {
    let hello = link
        .messages
        .recv_timeout(Duration::from_secs(5))
        .expect("hello");
    assert!(matches!(hello, ServerMsg::Hello { .. }));
    match link
        .messages
        .recv_timeout(Duration::from_secs(5))
        .expect("snapshot")
    {
        ServerMsg::Snapshot(snap) => snap,
        other => panic!("expected snapshot, got {other:?}"),
    }
}

fn wait_until(
    link: &dovetail_api::CoreLink,
    snap: &mut dovetail_api::Snapshot,
    what: &str,
    mut pred: impl FnMut(&dovetail_api::Snapshot, Option<&Event>) -> bool,
) {
    if pred(snap, None) {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rem = deadline
            .checked_duration_since(std::time::Instant::now())
            .unwrap_or_else(|| panic!("timed out waiting for {what}"));
        let msg = link
            .messages
            .recv_timeout(rem)
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
        match msg {
            ServerMsg::Event { seq, event } => {
                let _ = dovetail_api::apply(snap, seq, event.clone());
                if pred(snap, Some(&event)) {
                    return;
                }
            }
            ServerMsg::Snapshot(next) => {
                *snap = next;
                if pred(snap, None) {
                    return;
                }
            }
            ServerMsg::Hello { .. } => {}
        }
    }
}

fn socket_tool_call(
    socket: &std::path::Path,
    agent: &str,
    call: dovetail_tools::Tool,
) -> (String, bool) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(socket).expect("connect socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let req = dovetail_tools::SocketRequest {
        id: 1,
        body: dovetail_tools::SocketRequestBody::ToolCall {
            agent: AgentId(agent.into()),
            tool_use_id: None,
            called_as: None,
            call,
        },
    };
    let line = serde_json::to_string(&req).unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.flush().unwrap();
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).unwrap();
    let resp: dovetail_tools::SocketResponse = serde_json::from_str(&reply).unwrap();
    match resp.body {
        dovetail_tools::SocketResponseBody::ToolResult { text, is_error } => (text, is_error),
        other => panic!("expected ToolResult, got {other:?}"),
    }
}

fn find_home_socket(runtime: &std::path::Path) -> std::path::PathBuf {
    std::fs::read_dir(runtime)
        .expect("read runtime dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("home-") && n.ends_with(".sock"))
        })
        .expect("home socket")
}

#[test]
fn home_lazy_start_config_launch_cwd_persistence_and_coexistence() {
    use dovetail_api::agent::HOME_AGENT;
    use dovetail_api::agents::agent::{AgentKind, AgentStatus};
    use dovetail_api::agents::conversation::{ConversationCommand, EntryKind};
    use dovetail_api::agents::model::ReasoningEffort;
    use dovetail_api::app::AppCommand;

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
    let profile_dir = dir.path().join("claude-home-profile");
    let launch_cwd = dir.path().join("my-folder");
    std::fs::create_dir_all(&launch_cwd).unwrap();

    // The shipped role prompt, installed as `scripts/bootstrap.sh` would.
    let role = include_str!("../../../config/roles/home.md");
    assert!(role.lines().count() < 20, "Decision 8c");
    std::fs::create_dir_all(paths.config.join("roles")).unwrap();
    std::fs::write(paths.role_prompt("home"), role).unwrap();
    for name in ["dovetail-mcp-skills", "land-on-main", "mine"] {
        common::install_skill(&paths, name);
    }

    // The user's own defaults are for projects, not for Home.
    let mut config = Config::parse(
        "default_mcps = [\"theirs\"]\ndefault_skills = [\"mine\", \"land-on-main\"]\n\
         [mcp.theirs]\ncommand = \"npx\"\n",
    )
    .unwrap();
    config
        .profiles
        .insert("greeter".into(), profile_dir.to_string_lossy().into_owned());
    config.home.model = Some("sonnet".into());
    config.home.effort = Some(ReasoningEffort::Low);
    config.home.profile = Some("greeter".into());

    // First launch in Home mode: 0 sessions spawned before first prompt.
    let driver1 = Arc::new(FakeDriver::from_ndjson(&single_turn_ndjson("Welcome home!")).unwrap());
    let (link, core) = dovetail_core::spawn(
        Resolution::Home,
        paths.clone(),
        config.clone(),
        test_options(dir.path(), driver1.clone(), Some(launch_cwd.clone()), None),
    )
    .expect("spawn home core");
    let mut snap = recv_snapshot(&link);
    assert!(
        snap.agents
            .iter()
            .any(|a| a.id.0 == HOME_AGENT && a.kind == AgentKind::Home)
    );
    assert_eq!(
        driver1.started_specs().len(),
        0,
        "lazy-start: 0 sessions spawned before first prompt"
    );

    // Send first prompt to AgentId("home") -> spawns with [home] config + launch_cwd context.
    link.commands
        .send(Command::Conversation(ConversationCommand::Prompt {
            agent: AgentId(HOME_AGENT.into()),
            text: "Add this folder".into(),
            attachments: Vec::new(),
            effort: None,
        }))
        .unwrap();
    wait_until(&link, &mut snap, "home assistant reply", |s, _| {
        s.conversations
            .get(&AgentId(HOME_AGENT.into()))
            .is_some_and(|t| {
                t.entries
                    .iter()
                    .any(|e| e.kind == EntryKind::Assistant && e.text.contains("Welcome home!"))
            })
            && s.agents
                .iter()
                .any(|a| a.id.0 == HOME_AGENT && a.status == AgentStatus::Idle)
    });

    let specs = driver1.started_specs();
    assert_eq!(specs.len(), 1);
    let spec = &specs[0];
    assert_eq!(spec.cwd, paths.home_dir());
    assert_eq!(spec.model.as_deref(), Some("sonnet"));
    assert_eq!(spec.effort, Some(ReasoningEffort::Low));
    assert_eq!(
        spec.permission_mode,
        dovetail_driver::PermissionMode::DontAsk
    );
    assert_eq!(spec.claude.plugin_dirs.len(), 1);
    assert_eq!(
        common::folder_names(&spec.claude.plugin_dirs[0].join("skills")),
        ["dovetail-mcp-skills"]
    );
    let mcp = std::fs::read_to_string(spec.claude.mcp_config_path.as_ref().unwrap()).unwrap();
    assert!(!mcp.contains("theirs"), "{mcp}");
    assert!(spec.env.contains(&(
        "CLAUDE_CONFIG_DIR".into(),
        profile_dir.to_string_lossy().into_owned()
    )));
    assert!(spec.env.contains(&(
        dovetail_tools::env::LAUNCH_CWD.into(),
        launch_cwd.to_string_lossy().into_owned()
    )));
    let prompt_file = spec
        .append_system_prompt_file
        .as_ref()
        .expect("system prompt file with launch_cwd");
    let prompt_text = std::fs::read_to_string(prompt_file).unwrap();
    assert!(
        prompt_text.starts_with(role),
        "role prompt missing from the system prompt: {prompt_text}"
    );
    assert!(
        prompt_text.contains(&launch_cwd.display().to_string()),
        "launch_cwd missing from system prompt: {prompt_text}"
    );

    link.commands
        .send(Command::App(AppCommand::Quit { end_sessions: true }))
        .unwrap();
    assert!(core.wait(Duration::from_secs(10)));

    // Second launch: open a registered project! Verify:
    // 1. AgentId("home") coexists alongside the open project's coordinator.
    // 2. Persistent history was restored from `<data>/home/state.db`.
    // 3. STILL 0 sessions spawned on startup (even though home has a transcript_path!).
    let reg = Db::open(&paths, None).unwrap();
    let project = reg
        .register_research("alpha".into(), "Alpha".into())
        .wait()
        .unwrap()
        .expect("registered alpha");
    drop(reg);

    let driver2 = Arc::new(FakeDriver::from_ndjson("").unwrap());
    let (link2, core2) = dovetail_core::spawn(
        Resolution::Registered(project),
        paths.clone(),
        config,
        test_options(dir.path(), driver2.clone(), None, None),
    )
    .expect("spawn registered project");
    let snap2 = recv_snapshot(&link2);
    assert_eq!(
        driver2.started_specs().len(),
        0,
        "home stays lazy-start across restarts"
    );
    assert!(
        snap2
            .agents
            .iter()
            .any(|a| a.id.0 == dovetail_core::engine::COORDINATOR)
    );
    assert!(
        snap2
            .agents
            .iter()
            .any(|a| a.id.0 == HOME_AGENT && a.kind == AgentKind::Home)
    );
    let home_tail = snap2
        .conversations
        .get(&AgentId(HOME_AGENT.into()))
        .expect("persisted home history");
    assert!(
        home_tail
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::User && e.text == "Add this folder")
    );
    assert!(
        home_tail
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::Assistant && e.text.contains("Welcome home!"))
    );

    link2
        .commands
        .send(Command::App(AppCommand::Quit { end_sessions: true }))
        .unwrap();
    assert!(core2.wait(Duration::from_secs(10)));
}

#[test]
fn home_mcp_tools_gating_list_summary_open_and_create() {
    use dovetail_api::agent::HOME_AGENT;
    use dovetail_api::tracking::effort::{EffortKind, NewEffort};
    use dovetail_api::tracking::project::ProjectKind;
    use dovetail_api::tracking::task::{Bucket, NewTask, PLevel};
    use dovetail_core::engine::COORDINATOR;
    use dovetail_tools::Tool;
    use serde_json::json;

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

    // Register two projects (one code with a git repo, one research) and populate alpha's state.db.
    let repo_dir = dir.path().join("repo-alpha");
    std::fs::create_dir_all(&repo_dir).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .unwrap()
            .success()
    );
    let git_dir = repo_dir.join(".git").canonicalize().unwrap();
    let reg = Db::open(&paths, None).unwrap();
    reg.register_project(
        "alpha".into(),
        "Alpha".into(),
        None,
        Some(dovetail_core::storage::NewRepo {
            name: "repo-alpha".into(),
            path: repo_dir.canonicalize().unwrap(),
            git_common_dir: git_dir,
            fingerprint: None,
        }),
    )
    .wait()
    .unwrap();
    reg.register_research("notes".into(), "Notes".into())
        .wait()
        .unwrap();
    drop(reg);

    let alpha_db = Db::open(&paths, Some("alpha")).unwrap();
    let effort = alpha_db
        .create_effort(NewEffort {
            name: "ship-v2".into(),
            kind: EffortKind::Feature,
            question_or_goal: "Deliver Stage 2".into(),
        })
        .wait()
        .unwrap();
    let effort = alpha_db
        .add_criterion(effort.id, "All tests green".into())
        .wait()
        .unwrap();
    let crit_id = effort.criteria[0].id;
    alpha_db
        .step_criterion(
            crit_id,
            dovetail_core::storage::CriterionStep::Claim {
                evidence: "cargo test".into(),
                title: None,
                at_ms: 0,
            },
        )
        .wait()
        .unwrap();
    alpha_db
        .create_task(
            NewTask {
                title: "Wire Home MCP".into(),
                notes: String::new(),
                p_level: Some(PLevel::P1),
                bucket: Some(Bucket::Now),
                pr: None,
                follow_up_of: None,
                related: Vec::new(),
                effort: Some(effort.id),
                criterion: Some(crit_id),
            },
            false,
        )
        .wait()
        .unwrap();
    alpha_db
        .insert_inbox(InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(1),
            agent: AgentId(COORDINATOR.into()),
            at_ms: 9_000,
            kind: InboxKind::Question {
                text: "Approve release?".into(),
            },
        })
        .wait()
        .unwrap();
    drop(alpha_db);

    let driver = Arc::new(FakeDriver::from_ndjson("").unwrap());
    let (link, core) = dovetail_core::spawn(
        Resolution::Home,
        paths.clone(),
        Config::default(),
        test_options(dir.path(), driver, Some(dir.path().to_path_buf()), None),
    )
    .expect("spawn home core");
    let mut snap = recv_snapshot(&link);
    let socket = find_home_socket(&paths.runtime);

    // 1. Gating: Home denied non-home tools; Coordinator denied home_* tools.
    let (denied_task, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse("tasks_list", json!({})).unwrap(),
    );
    assert!(is_err, "home must be denied tasks_list: {denied_task}");
    assert!(denied_task.contains("not in this session's tool suites"));

    let (denied_coord, is_err) = socket_tool_call(
        &socket,
        COORDINATOR,
        Tool::parse("home_list_projects", json!({})).unwrap(),
    );
    assert!(
        is_err,
        "coordinator must be denied home_list_projects: {denied_coord}"
    );
    assert!(denied_coord.contains("not in this session's tool suites"));

    // 2. home_list_projects: lists alpha & notes, excludes tangents, includes counts.
    let (list_text, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse("home_list_projects", json!({})).unwrap(),
    );
    assert!(!is_err, "{list_text}");
    assert!(list_text.contains("`alpha` (Alpha, code)"), "{list_text}");
    assert!(list_text.contains("open tasks: 1"), "{list_text}");
    assert!(list_text.contains("needs you: 2"), "{list_text}");
    assert!(
        list_text.contains("`notes` (Notes, research)"),
        "{list_text}"
    );
    assert!(!list_text.contains("tangents"), "{list_text}");

    // 3. home_project_summary: returns open efforts, Now/Next tasks, and Needs you.
    let (summary_text, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse("home_project_summary", json!({"project": "alpha"})).unwrap(),
    );
    assert!(!is_err, "{summary_text}");
    assert!(summary_text.contains("`ship-v2`"), "{summary_text}");
    assert!(summary_text.contains("Deliver Stage 2"), "{summary_text}");
    assert!(summary_text.contains("Wire Home MCP"), "{summary_text}");
    assert!(summary_text.contains("Approve release?"), "{summary_text}");
    assert!(summary_text.contains("All tests green"), "{summary_text}");

    // 4. home_create_project: validates invalid code path; valid call emits ConfirmCreate only.
    let (_, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse(
            "home_create_project",
            json!({"name": "Bad", "kind": "code", "path": "/nonexistent/dovetail/path"}),
        )
        .unwrap(),
    );
    assert!(is_err);

    let (create_reply, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse(
            "home_create_project",
            json!({"name": "Research Lab", "kind": "research"}),
        )
        .unwrap(),
    );
    assert!(!is_err, "{create_reply}");
    wait_until(&link, &mut snap, "ConfirmCreate event", |_, ev| {
        matches!(
            ev,
            Some(Event::Project(ProjectEvent::ConfirmCreate {
                name,
                kind: ProjectKind::Research,
                path: None,
            })) if name == "Research Lab"
        )
    });

    // A folder named from where `dvtl` was started reaches the user as a full path.
    let (reply, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse(
            "home_create_project",
            json!({"name": "Beta", "kind": "code", "path": "repo-alpha"}),
        )
        .unwrap(),
    );
    assert!(!is_err, "{reply}");
    wait_until(
        &link,
        &mut snap,
        "ConfirmCreate with a full path",
        |_, ev| {
            matches!(
                ev,
                Some(Event::Project(ProjectEvent::ConfirmCreate { path: Some(path), .. }))
                    if *path == repo_dir
            )
        },
    );

    // `:project add <path>` adds the folder itself: no agent, no question.
    std::fs::create_dir_all(dir.path().join("plain-folder")).unwrap();
    link.commands
        .send(Command::Project(ProjectCommand::Register {
            path: "plain-folder".into(),
        }))
        .unwrap();
    wait_until(&link, &mut snap, "the added project", |s, _| {
        s.projects.iter().any(|p| p.name == "plain-folder")
    });
    assert_eq!(core.switch_requested(), None);

    // 5. home_open_project WITH prompt: emits ConfirmOpen, does NOT switch or quit.
    let (open_prompt_reply, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse(
            "home_open_project",
            json!({"id": "alpha", "prompt": "Look at ship-v2"}),
        )
        .unwrap(),
    );
    assert!(!is_err, "{open_prompt_reply}");
    wait_until(&link, &mut snap, "ConfirmOpen event", |_, ev| {
        matches!(
            ev,
            Some(Event::Project(ProjectEvent::ConfirmOpen { id, name, prompt }))
                if id.0 == "alpha" && name == "Alpha" && prompt == "Look at ship-v2"
        )
    });
    assert_eq!(core.switch_requested(), None);

    // 6. home_open_project WITHOUT prompt: auto-switches immediately.
    let (open_now_reply, is_err) = socket_tool_call(
        &socket,
        HOME_AGENT,
        Tool::parse("home_open_project", json!({"id": "alpha"})).unwrap(),
    );
    assert!(!is_err, "{open_now_reply}");
    wait_until(&link, &mut snap, "Opening event", |_, ev| {
        matches!(
            ev,
            Some(Event::Project(ProjectEvent::Opening { id })) if id.0 == "alpha"
        )
    });
    assert_eq!(core.switch_requested().as_deref(), Some("alpha"));
    assert_eq!(core.switch_prompt(), None);
    assert!(core.wait(Duration::from_secs(10)));
}

#[test]
fn home_supports_live_model_switch_fresh_and_handoff() {
    use dovetail_api::agent::HOME_AGENT;
    use dovetail_api::agents::agent::AgentStatus;
    use dovetail_api::agents::conversation::{ConversationCommand, EntryKind};
    use dovetail_api::agents::journal::JournalCommand;
    use dovetail_api::agents::model::{ModelCommand, ReasoningEffort};
    use dovetail_api::app::AppCommand;
    use dovetail_driver::ReplayOptions;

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

    let driver = Arc::new(
        FakeDriver::from_ndjson(&two_turn_ndjson("Ready!", "Handoff summary."))
            .unwrap()
            .with_options(ReplayOptions {
                pause_before: vec![3],
                ..ReplayOptions::default()
            }),
    );
    let (link, core) = dovetail_core::spawn(
        Resolution::Home,
        paths.clone(),
        Config::default(),
        test_options(dir.path(), driver.clone(), None, None),
    )
    .expect("spawn home core");
    let mut snap = recv_snapshot(&link);

    // 1. Start Home session via prompt.
    link.commands
        .send(Command::Conversation(ConversationCommand::Prompt {
            agent: AgentId(HOME_AGENT.into()),
            text: "Hello".into(),
            attachments: Vec::new(),
            effort: None,
        }))
        .unwrap();
    wait_until(&link, &mut snap, "first home turn done", |s, _| {
        s.conversations
            .get(&AgentId(HOME_AGENT.into()))
            .is_some_and(|t| {
                t.entries
                    .iter()
                    .any(|e| e.kind == EntryKind::Assistant && e.text.contains("Ready!"))
            })
            && s.agents
                .iter()
                .any(|a| a.id.0 == HOME_AGENT && a.status == AgentStatus::Idle)
    });
    assert_eq!(driver.started_specs().len(), 1);

    // 2. Live /model switch on AgentId("home").
    link.commands
        .send(Command::Model(ModelCommand::Set {
            agent: AgentId(HOME_AGENT.into()),
            model: "opus".into(),
            effort: Some(ReasoningEffort::High),
        }))
        .unwrap();
    wait_until(&link, &mut snap, "home model switched", |s, _| {
        s.agents.iter().any(|a| {
            a.id.0 == HOME_AGENT
                && a.model.as_deref() == Some("opus")
                && a.effort == Some(ReasoningEffort::High)
        })
    });

    // 3. :handoff on AgentId("home") asks for handoff and launches a fresh Home session.
    link.commands
        .send(Command::Journal(JournalCommand::HandoffAgent {
            agent: AgentId(HOME_AGENT.into()),
        }))
        .unwrap();
    // Prompt-first order: release the replay only once the handoff prompt is in the live
    // session. With the exit seen first, the core resumes the old session (same id) to ask it,
    // which is right but starts a different sequence of sessions; the coordinator's version of
    // that order is `handoff_after_the_session_exited_asks_the_resumed_session` in `agents.rs`.
    wait_until(&link, &mut snap, "handoff prompt sent", |_, _| {
        driver
            .sent()
            .iter()
            .any(|m| matches!(m, Sent::User(t) if t.contains("fresh coordinator session")))
    });
    driver.resume();
    wait_until(
        &link,
        &mut snap,
        "fresh home session after handoff",
        |_, _| driver.started_specs().len() == 2,
    );
    let specs = driver.started_specs();
    assert_ne!(specs[0].session_id, specs[1].session_id);
    assert!(!specs[1].resume);

    // Wait for the seeded turn on session #2 to produce its reply and return to Idle.
    wait_until(&link, &mut snap, "seeded home session idle", |s, _| {
        let assistant_count = s
            .conversations
            .get(&AgentId(HOME_AGENT.into()))
            .map_or(0, |t| {
                t.entries
                    .iter()
                    .filter(|e| e.kind == EntryKind::Assistant)
                    .count()
            });
        assistant_count >= 3
            && s.agents
                .iter()
                .any(|a| a.id.0 == HOME_AGENT && a.status == AgentStatus::Idle)
    });

    // 4. :fresh on AgentId("home") launches another fresh Home session with no seed.
    driver.resume();
    link.commands
        .send(Command::Journal(JournalCommand::FreshAgent {
            agent: AgentId(HOME_AGENT.into()),
        }))
        .unwrap();
    wait_until(
        &link,
        &mut snap,
        "fresh home session after :fresh",
        |_, _| driver.started_specs().len() == 3,
    );
    assert_ne!(
        driver.started_specs()[1].session_id,
        driver.started_specs()[2].session_id
    );

    link.commands
        .send(Command::App(AppCommand::Quit { end_sessions: true }))
        .unwrap();
    assert!(core.wait(Duration::from_secs(10)));
}

#[test]
fn initial_prompt_auto_sends_to_coordinator_on_project_startup() {
    use dovetail_api::agents::conversation::EntryKind;
    use dovetail_api::app::AppCommand;
    use dovetail_core::engine::COORDINATOR;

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
    let reg = Db::open(&paths, None).unwrap();
    let project = reg
        .register_research("alpha".into(), "Alpha".into())
        .wait()
        .unwrap()
        .expect("registered alpha");
    drop(reg);

    let driver = Arc::new(FakeDriver::from_ndjson(&single_turn_ndjson("On it!")).unwrap());
    let (link, core) = dovetail_core::spawn(
        Resolution::Registered(project),
        paths,
        Config::default(),
        test_options(
            dir.path(),
            driver.clone(),
            None,
            Some("Check the failing test".into()),
        ),
    )
    .expect("spawn registered project");
    let mut snap = recv_snapshot(&link);

    wait_until(
        &link,
        &mut snap,
        "coordinator received initial prompt",
        |s, _| {
            s.conversations
                .get(&AgentId(COORDINATOR.into()))
                .is_some_and(|t| {
                    t.entries
                        .iter()
                        .any(|e| e.kind == EntryKind::User && e.text == "Check the failing test")
                        && t.entries
                            .iter()
                            .any(|e| e.kind == EntryKind::Assistant && e.text.contains("On it!"))
                })
        },
    );
    assert_eq!(driver.started_specs().len(), 1);
    let sent_texts: Vec<String> = driver
        .user_messages()
        .into_iter()
        .filter_map(|v| {
            v.get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_str())
                .map(str::to_owned)
        })
        .collect();
    assert!(
        sent_texts.iter().any(|t| t == "Check the failing test"),
        "expected initial prompt in driver messages, got {sent_texts:?}"
    );

    link.commands
        .send(Command::App(AppCommand::Quit { end_sessions: true }))
        .unwrap();
    assert!(core.wait(Duration::from_secs(10)));
}
