//! Helpers (ADR 0038, milestone 6 of the pipeline plan): a job without an area, from start to
//! close, and what becomes of the slices from before.

mod common;

use std::time::Duration;

use common::areas::*;
use common::*;
use dovetail_api::agent::{AgentCommand, AgentId, AgentKind, AgentStatus};
use dovetail_api::area::{AreaCommand, JobSize, JobState, MAX_AREAS, Stage, StageResult};
use dovetail_api::conversation::ConversationCommand;
use dovetail_api::inbox::InboxKind;
use dovetail_api::model::DriverKind;
use dovetail_api::task::{TaskId, TaskStatus};
use dovetail_api::{Command, Snapshot};
use dovetail_core::config::Config;
use dovetail_core::db::{Db, ModelChoice, QueuedSlice};
use dovetail_tools::Tool;
use dovetail_tools::area::{AreaTool, DecideJob, JobDecision, ListAreas, StartJob, UpdateArea};

const SHORT: Duration = Duration::from_millis(300);

fn small(h: &Harness, task: i64) -> String {
    let (text, failed) = h.call(give(helper_job(task, None, None)));
    assert!(!failed, "{text}");
    text
}

fn name_of(s: &Snapshot, n: i64) -> Option<String> {
    let id = helper(n);
    let found = s.agents.iter().find(|a| a.id == id);
    found.map(|a| a.name.clone())
}

#[test]
fn a_helper_does_its_job_in_a_copy_and_is_gone_after_it() {
    let (_dir, mut h) = start(open_sessions());
    assert!(small(&h, 1).starts_with("started"));
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, 2);
    assert!(h.snap.areas[0].helper);
    let who = name_of(&h.snap, 1);
    assert_eq!(who.as_deref(), Some("Helper 1"));
    assert_eq!(h.fake.started_specs()[1].cwd, copy_of(&h));
    // It is no area: the coordinator sees it on a line of its own and cannot change it.
    let (text, _) = h.call(Tool::Area(AreaTool::List(ListAreas {})));
    assert!(text.contains("Helper 1"), "{text}");
    let (text, failed) = h.call(Tool::Area(AreaTool::Update(UpdateArea {
        area: "Helper 1".into(),
        name: None,
        paths: None,
        notes: Some("x".into()),
    })));
    assert!(failed && text.contains("no area"), "{text}");

    commit(&copy_of(&h), "a");
    let (text, failed) = finish(&h, &helper(1), StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    h.wait_for("landing", |s| {
        at(s, 1, JobState::Running, Some(Stage::Land))
    });
    // It has no notes to write.
    let (text, failed) = finish(&h, &helper(1), StageResult::Pass, "", "");
    assert!(!failed, "{text}");
    end_latest(&h);
    h.wait_for("the helper gone", |s| {
        s.areas.is_empty() && name_of(s, 1).is_none()
    });

    // The next one has the same name, and nothing else of the first.
    make_task_named(&mut h, "another");
    small(&h, 2);
    h.wait_for("the next helper", |s| name_of(s, 2).is_some());
    assert_eq!(name_of(&h.snap, 2).as_deref(), Some("Helper 1"));
    wait_specs(&h.fake, 3);
    let spec = h.fake.started_specs()[2].clone();
    assert!(!spec.resume, "a fresh session");
}

#[test]
fn a_helper_is_no_area_and_shares_the_places_with_areas_and_old_slices() {
    let (_dir, repo, paths) = repo_with_slices(&["old"]);
    install_skill(&paths, "land-on-main");
    write_recipe(&paths, "skills = [\"land-on-main\"]\n");
    let db = Db::open(&paths, Some("p")).expect("db");
    let mut row = db.load_agents().wait().expect("rows").remove(0);
    row.session_id = Some("old-session".into());
    row.transcript_path = Some(paths.data.join("old-session.jsonl"));
    db.upsert_agent(row).wait().expect("row");
    drop(db);
    let config = Config {
        max_areas_on: Some(2),
        code_copies: Some(4),
        ..Config::default()
    };
    let mut h = Harness::start_with(open_sessions(), paths, Some(repo), config);
    for title in ["one", "two", "three"] {
        make_task_named(&mut h, title);
    }
    for n in 0..MAX_AREAS {
        let (text, failed) = create(&h, &format!("area{n}"), "");
        assert!(!failed, "{text}");
    }
    // The slice at work has one of the two places, so the second helper waits.
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: AgentId("slice-old".into()),
        text: "finish it".into(),
        attachments: Vec::new(),
        effort: None,
    }));
    wait_specs(&h.fake, 1);
    assert!(small(&h, 1).starts_with("started"));
    wait_specs(&h.fake, 2);
    let text = small(&h, 2);
    assert!(text.starts_with("queued"), "{text}");
    h.drain(SHORT);
    assert!(at(&h.snap, 2, JobState::Queued, None));
    h.send(Command::Agent(AgentCommand::CloseSlice {
        agent: AgentId("slice-old".into()),
    }));
    end_session(&h, 1);
    h.wait_for("the second helper", |s| {
        at(s, 2, JobState::Running, Some(Stage::Build))
    });
}

#[test]
fn a_stopped_helper_keeps_its_branch_and_the_user_can_go_on_with_one_that_waits() {
    let (_dir, mut h) = start(open_sessions());
    small(&h, 1);
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, 2);
    commit(&copy_of(&h), "a");
    let branch = job(&h.snap, 1).unwrap().branch.clone().expect("a branch");
    let (text, failed) = finish(&h, &helper(1), StageResult::Blocked, "", "");
    assert!(!failed, "{text}");
    h.wait_for("it waits", |s| {
        at(s, 1, JobState::Waiting, Some(Stage::Build))
    });
    assert!(name_of(&h.snap, 1).is_some(), "it stays for the answer");
    let (text, failed) = h.call(Tool::Area(AreaTool::DecideJob(DecideJob {
        job: job(&h.snap, 1).unwrap().id,
        decision: JobDecision::Continue,
        message: "try again".into(),
    })));
    assert!(!failed, "{text}");
    h.wait_for("it goes on", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    h.send(Command::Area(AreaCommand::StopJob {
        job: job(&h.snap, 1).unwrap().id,
    }));
    h.drain(SHORT);
    let open = h.fake.started_specs().len();
    for n in 2..=open {
        end_session(&h, n);
    }
    h.wait_for("the helper gone", |s| s.areas.is_empty());
    assert!(branch_exists(&h.repo, &branch));
}

#[test]
fn the_user_starts_a_helper_on_new_work() {
    let (_dir, mut h) = start(open_sessions());
    start_helper(&h, None, "fix the typo");
    h.wait_for("the helper", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    let task = h.snap.tasks.iter().find(|t| t.title == "fix the typo");
    let task = task.expect("its task").clone();
    assert_eq!(job(&h.snap, 1).unwrap().task, task.id);
    assert_eq!(job(&h.snap, 1).unwrap().stages, [Stage::Build, Stage::Land]);
    h.wait_for("the task under way", |s| {
        s.tasks
            .iter()
            .any(|t| t.id == task.id && t.status == TaskStatus::InProgress)
    });
}

/// An old slice between two turns is open, and takes no place from a helper.
#[test]
fn an_old_slice_that_is_idle_takes_no_place() {
    let (_dir, repo, paths) = repo_with_slices(&["old"]);
    let db = Db::open(&paths, Some("p")).expect("db");
    let mut row = db.load_agents().wait().expect("rows").remove(0);
    row.session_id = Some("old-session".into());
    row.transcript_path = Some(paths.data.join("old-session.jsonl"));
    db.upsert_agent(row).wait().expect("row");
    drop(db);
    let config = Config {
        max_areas_on: Some(1),
        ..Config::default()
    };
    let mut h = Harness::start_with(fixture("plain_turn"), paths, Some(repo), config);
    make_task(&mut h);
    h.send(Command::Conversation(ConversationCommand::Prompt {
        agent: AgentId("slice-old".into()),
        text: "hello".into(),
        attachments: Vec::new(),
        effort: None,
    }));
    h.wait_for("the slice's turn", |s| finished_turns(s) == 1);
    h.wait_for("the slice idle", |s| {
        let mut agents = s.agents.iter();
        agents.any(|a| a.id.0 == "slice-old" && a.status == AgentStatus::Idle)
    });
    let text = small(&h, 1);
    assert!(text.starts_with("started"), "{text}");
}

#[test]
fn the_user_gives_a_task_once_and_their_words_and_model_reach_the_helper() {
    let (_dir, repo, paths) = repo_with_slices(&[]);
    let config = Config {
        default_model: Some("opus".into()),
        ..Config::default()
    };
    let mut h = Harness::start_with(open_sessions(), paths, Some(repo), config);
    make_task(&mut h);
    start_helper(&h, Some(1), "the footer link");
    h.wait_for("the helper", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    assert_eq!(job(&h.snap, 1).unwrap().brief, "the footer link\n\ngo");
    wait_specs(&h.fake, 1);
    assert_eq!(h.fake.started_specs()[0].model.as_deref(), Some("opus"));
    // Pressed twice: nobody starts a second one on it.
    start_helper(&h, Some(1), "again");
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|t| t.contains("already"))
    });
    assert_eq!(h.snap.areas.len(), 1);
}

#[test]
fn a_helper_on_agy_is_reviewed_by_claude_code() {
    let (_dir, repo, paths) = repo_with_slices(&[]);
    install_skill(&paths, "land-on-main");
    write_recipe(&paths, "skills = [\"land-on-main\"]\n");
    std::fs::create_dir_all(&paths.config).unwrap();
    let sizes = "[pipeline]\nchecked = [\"build\", \"review\", \"land\"]\n";
    std::fs::write(paths.config.join("pipeline.toml"), sizes).unwrap();
    let claude = open_sessions();
    let agy = agy_fixture("plain_turn").with_options(dovetail_driver::ReplayOptions {
        pause_before: vec![0],
        ..Default::default()
    });
    let mut h = Harness::start_both(
        claude.clone(),
        agy.clone(),
        paths,
        Some(repo),
        Config::default(),
    );
    make_task(&mut h);
    let job = StartJob {
        driver: Some(DriverKind::Agy),
        size: JobSize::named("checked"),
        ..helper_job(1, Some("gemini-3.8-flash"), None)
    };
    let (text, failed) = h.call(give(job));
    assert!(!failed, "{text}");
    wait_specs(&agy, 1);
    h.wait_for("the build", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    commit(&copy_of(&h), "a");
    let (text, failed) = finish(&h, &helper(1), StageResult::Pass, "A page.", "");
    assert!(!failed, "{text}");
    agy.send_event(exited());
    h.wait_for("the reviewer", |s| reviewer(s).is_some());
    let found = h.snap.agents.iter().find(|a| a.kind == AgentKind::Reviewer);
    assert_eq!(found.unwrap().driver, DriverKind::Claude);
    assert_eq!(agy.started_specs().len(), 1);
}

fn waiting(name: &str, task: Option<i64>, model: Option<&str>, driver: DriverKind) -> QueuedSlice {
    QueuedSlice {
        id: 0,
        task: task.map(TaskId),
        name: name.into(),
        brief: format!("{name}'s brief"),
        by_coordinator: true,
        repo: None,
        model_choice: model.map(|model| ModelChoice {
            model: model.into(),
            effort: None,
        }),
        driver,
    }
}

/// The update to helpers: what waited for a place goes to helpers, and what cannot is not lost.
#[test]
fn slices_that_waited_at_the_update_become_helpers() {
    let (_dir, paths) = folder_with_slices(1, &[]);
    let db = Db::open(&paths, Some("p")).expect("db");
    for queued in [
        waiting("api", Some(1), Some("haiku"), DriverKind::Claude),
        waiting("lost", None, None, DriverKind::Agy),
    ] {
        db.enqueue_slice(queued).wait().expect("queued");
    }
    drop(db);

    let fake = open_sessions();
    let mut h = Harness::start_on(fake.clone(), paths.clone());
    h.wait_for("the helper", |s| {
        at(s, 1, JobState::Running, Some(Stage::Build))
    });
    assert_eq!(job(&h.snap, 1).unwrap().brief, "api's brief");
    h.wait_for_note("slice api was waiting for its turn");
    h.wait_for_note("lost's brief");
    assert_eq!(h.snap.areas.len(), 1, "no helper for the one without agy");
    wait_specs(&fake, 2);
    assert!(fake.started_specs().iter().any(|s| {
        s.name.as_deref() == Some("p.Helper 1") && s.model.as_deref() == Some("haiku")
    }));
    let _state = h.quit();
    let db = Db::open(&paths, Some("p")).expect("db");
    assert!(db.load_queue().wait().expect("queue").is_empty());
}

/// An approval from before the update, which no answer can start any more.
#[test]
fn a_slice_waiting_for_a_yes_at_the_update_points_to_helpers() {
    let (_dir, paths) = folder_with_slices(0, &[]);
    // A first run makes the coordinator's row, which the item needs.
    let h = Harness::start_on(fixture("plain_turn"), paths.clone());
    let _state = h.quit();
    rusqlite::Connection::open(paths.state_db("p"))
        .unwrap()
        .execute(
            "INSERT INTO inbox_items (agent_id, kind, payload, created_ms) VALUES \
             ('coordinator', 'permission', ?1, 1)",
            [r#"{"permission":{"tool":"start_slice","input":{"name":"api"},"reason":null,"suggestions":[]}}"#],
        )
        .unwrap();
    let mut h = Harness::start_on(fixture("plain_turn"), paths);
    h.wait_for_note("the start of slice api, which waited for the user's yes, expired");
    let asks = |k: &InboxKind| matches!(k, InboxKind::Permission { .. });
    assert!(!h.snap.inbox.iter().any(|i| asks(&i.kind)));
}

#[test]
fn an_old_max_slices_is_named_once() {
    let config: Config = toml::from_str("max_slices = 4\n").expect("still read");
    let mut h = Harness::start(fixture("plain_turn"), true, config);
    h.wait_for("the notice", |s| {
        s.activity
            .iter()
            .any(|a| a.text.starts_with("max_slices in config.toml does nothing"))
    });
}

/// The recipe's heavy checks are told to a worker, and its session has what the command needs.
#[test]
fn a_worker_is_told_the_heavy_checks_and_how_to_run_them() {
    let (_dir, h) = start_landing(
        open_sessions(),
        "land-on-main",
        "[checks]\nheavy = [\"npm run typecheck\"]\n",
    );
    small(&h, 1);
    wait_specs(&h.fake, 2);
    let spec = h.fake.started_specs()[1].clone();
    let told = std::fs::read_to_string(spec.append_system_prompt_file.unwrap()).unwrap();
    assert!(told.contains("heavy -- npm run typecheck`"), "{told}");
    let env = spec.env;
    let lock = env
        .iter()
        .find(|(k, _)| k == dovetail_tools::env::HEAVY_LOCK)
        .map(|(_, v)| v.clone());
    assert_eq!(
        lock.as_deref(),
        h.paths.heavy_lock().to_str(),
        "one lock for every project"
    );
    assert!(env.iter().any(|(k, _)| k == dovetail_tools::env::HEAVY_GB));
}
