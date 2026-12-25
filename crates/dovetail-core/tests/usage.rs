//! What `usage.db` holds after recorded sessions are replayed, and the cost shown for an agent
//! (`docs/plan/logging-and-usage.md`, step 1).

mod common;

use common::*;

use dovetail_api::Command;
use dovetail_api::agent::AgentId;
use dovetail_api::model::DriverKind;
use dovetail_api::status::{DriverUsage, LimitWindow, StatusCommand, UsageGroup};
use dovetail_api::tracking::project::ProjectCommand;
use dovetail_core::config::Config;
use dovetail_core::paths::Paths;
use dovetail_driver::{FakeDriver, ReplayOptions};
use dovetail_tools::Tool;
use dovetail_tools::report::{ReportStatus, ReportTool};
use rusqlite::Connection;
use std::time::Duration;

/// One row of `turns`.
#[derive(Debug)]
struct Turn {
    project: String,
    agent: String,
    role: String,
    driver: String,
    model: String,
    account: String,
    /// Input, output, cache read, cache creation.
    tokens: [i64; 4],
    cost: Option<f64>,
    ended: String,
}

fn turns(paths: &Paths) -> Vec<Turn> {
    let conn = Connection::open(paths.usage_db()).expect("usage.db");
    let mut stmt = conn
        .prepare(
            "SELECT project, agent, role, driver, model, account, input_tokens, output_tokens, \
             cache_read_tokens, cache_creation_tokens, cost_usd, ended FROM turns ORDER BY id",
        )
        .expect("turns");
    stmt.query_map([], |r| {
        Ok(Turn {
            project: r.get(0)?,
            agent: r.get(1)?,
            role: r.get(2)?,
            driver: r.get(3)?,
            model: r.get(4)?,
            account: r.get(5)?,
            tokens: [r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?],
            cost: r.get(10)?,
            ended: r.get(11)?,
        })
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// Rows of `limits` as (driver, account, name, percent, reset).
fn limits(paths: &Paths) -> Vec<(String, String, String, i64, Option<i64>)> {
    let conn = Connection::open(paths.usage_db()).expect("usage.db");
    let mut stmt = conn
        .prepare("SELECT driver, account, name, used_percent, resets_at_ms FROM limits ORDER BY id")
        .expect("limits");
    stmt.query_map([], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

fn total(turns: &[Turn]) -> f64 {
    turns.iter().filter_map(|t| t.cost).sum()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-7
}

#[test]
fn a_resumed_session_costs_its_total_and_not_the_earlier_part_twice() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the first turn", |s| finished_turns(s) == 1);
    assert!(near(coordinator_of(&h.snap).cost_usd, 0.0370902));
    let paths = h.paths.clone();
    let _state = h.quit();

    let resumed = fixture("resume");
    let mut h = Harness::start_on(resumed.clone(), paths.clone());
    prompt(&h, "again");
    h.wait_for("the resumed turn's cost", |s| {
        coordinator_of(s).cost_usd > 0.04
    });
    assert!(resumed.started_specs()[0].resume);
    let shown = coordinator_of(&h.snap).cost_usd;
    assert!(near(shown, 0.0652599), "shown {shown}, not 0.1023501");
    let _run = h.quit();

    let turns = turns(&paths);
    assert_eq!(turns.len(), 2);
    assert!(near(total(&turns), 0.0652599), "{turns:?}");
    let first = &turns[0];
    assert_eq!(first.project, "p");
    assert_eq!(first.agent, COORDINATOR);
    assert_eq!(first.role, "coordinator");
    assert_eq!(first.driver, "claude");
    assert_eq!(first.model, "claude-sonnet-5-5");
    assert_eq!(first.account, "default");
    assert_eq!(first.ended, "ok");
}

#[test]
fn a_stray_result_adds_nothing_and_a_helpers_tokens_are_in() {
    let mut h = Harness::start(fixture("double_result"), true, Config::default());
    prompt(&h, "start a background subagent");
    h.wait_for("the work to end", |s| finished_turns(s) == 1);
    h.wait_for("the cost", |s| near(coordinator_of(s).cost_usd, 0.0990239));
    h.drain(Duration::from_millis(200));
    assert!(near(coordinator_of(&h.snap).cost_usd, 0.0990239));
    let paths = h.paths.clone();
    let _state = h.quit();

    let turns = turns(&paths);
    assert_eq!(turns.len(), 2, "three results, two turns: {turns:?}");
    assert!(near(total(&turns), 0.0990239));
    // All that the session's last result totals. The helper's own calls are 15,531 of the cache
    // reads and 17,119 of the cache writes.
    let tokens = turns.iter().fold([0; 4], |mut sum, t| {
        for (s, n) in sum.iter_mut().zip(t.tokens) {
            *s += n;
        }
        sum
    });
    assert_eq!(tokens, [12, 281, 70964, 28693]);
}

#[test]
fn an_interrupted_turn_is_saved_as_interrupted() {
    let mut h = Harness::start(fixture("interrupt"), true, Config::default());
    prompt(&h, "sleep");
    prompt(&h, "after");
    h.wait_for("both turns' cost", |s| {
        near(coordinator_of(s).cost_usd, 0.0474246)
    });
    let paths = h.paths.clone();
    let _state = h.quit();
    let ended: Vec<_> = turns(&paths).into_iter().map(|t| t.ended).collect();
    assert_eq!(ended, ["interrupted", "ok"]);
}

fn usage_report(driver: DriverKind, group: &str, used_fraction: f64, reset: i64) -> DriverUsage {
    DriverUsage {
        driver,
        plan: None,
        groups: vec![UsageGroup {
            name: group.into(),
            models: String::new(),
            windows: vec![LimitWindow {
                name: "5-hour".into(),
                used_fraction,
                resets_at_ms: Some(reset),
            }],
        }],
        note: None,
        failed: false,
    }
}

#[test]
fn a_gemini_turn_is_saved_without_a_cost_and_its_limits_by_pool() {
    let dir = real_tempdir();
    let paths = test_paths(dir.path());
    let mut row = session_row(
        COORDINATOR,
        dovetail_api::agent::AgentKind::Coordinator,
        None,
        dir.path(),
        dovetail_core::session::launch::agy_transcript_path("old-agy-id"),
        None,
    );
    row.agent.driver = DriverKind::Agy;
    row.session_id = Some("old-agy-id".into());
    seed(&paths, row);
    let agy = agy_fixture("plain_turn");
    let reset = 1_700_000_040_000;
    agy.set_usage(usage_report(DriverKind::Agy, "Gemini Models", 0.15, reset));
    let mut h = Harness::start_both(
        fixture("plain_turn"),
        agy,
        paths.clone(),
        None,
        Config::default(),
    );
    prompt(&h, "Reply with the single word: pong");
    h.wait_for("the turn", |s| finished_turns(s) == 1);
    h.wait_for("the limits", |s| s.agy_usage.is_some());
    assert_eq!(coordinator_of(&h.snap).cost_usd, 0.0);
    let _state = h.quit();

    let turns = turns(&paths);
    assert_eq!(turns.len(), 1, "{turns:?}");
    assert_eq!(turns[0].driver, "agy");
    assert_eq!(turns[0].account, "default");
    assert_eq!(turns[0].tokens, [8526, 1, 0, 0]);
    assert_eq!(turns[0].cost, None);
    assert!(!turns[0].model.is_empty());
    let pool = "Gemini Models: 5-hour".to_owned();
    assert_eq!(
        limits(&paths),
        [("agy".into(), "default".into(), pool, 15, Some(reset))]
    );
}

#[test]
fn claudes_limits_are_saved_once_whether_a_turn_or_usage_reports_them() {
    let dir = real_tempdir();
    let paths = test_paths(dir.path());
    std::fs::create_dir_all(paths.recipe("p").parent().unwrap()).unwrap();
    std::fs::write(paths.recipe("p"), "profile = \"work\"\n").unwrap();
    let mut config = Config::default();
    let home = dir.path().join("claude-work");
    std::fs::create_dir_all(&home).unwrap();
    // Logged in: the address is known to the app, and must not be saved.
    std::fs::write(
        home.join(".claude.json"),
        r#"{"oauthAccount": {"emailAddress": "someone@example.com"}}"#,
    )
    .unwrap();
    config
        .profiles
        .insert("work".into(), home.to_string_lossy().into_owned());
    let fake = fixture("plain_turn");
    // The recording's 5-hour limit, as `:usage` words it: a reset a moment earlier.
    let reset = 1_793_584_200_000;
    let report = |used| usage_report(DriverKind::Claude, "Claude Code", used, reset - 210);
    fake.set_usage(report(0.11));
    let mut h = Harness::start_with(fake.clone(), paths.clone(), None, config);
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the turn", |s| finished_turns(s) == 1);
    h.send(Command::Status(StatusCommand::LoadUsage));
    while h.usage_loaded.is_empty() {
        h.drain(Duration::from_millis(20));
    }
    fake.set_usage(report(0.12));
    h.send(Command::Status(StatusCommand::LoadUsage));
    while h.usage_loaded.len() < 2 {
        h.drain(Duration::from_millis(20));
    }
    let _state = h.quit();

    let row = |name: &str, used, reset| {
        let (driver, account) = ("claude".to_owned(), "work".to_owned());
        (driver, account, name.to_owned(), used, Some(reset))
    };
    assert_eq!(
        limits(&paths),
        [
            row("5-hour", 11, reset),
            row("Weekly", 17, 1_794_128_400_000),
            row("5-hour", 12, reset),
        ]
    );
    assert_eq!(turns(&paths)[0].account, "work");
    for file in ["usage.db", "usage.db-wal"] {
        let bytes = std::fs::read(paths.data.join(file)).unwrap_or_default();
        let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(!has("example.com"), "an email address is in {file}");
        assert!(!has("alpha"), "message text is in {file}");
    }
}

#[test]
fn a_folder_kept_as_a_project_takes_its_usage_along() {
    let mut h = Harness::start(fixture("plain_turn"), false, Config::default());
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the turn", |s| finished_turns(s) == 1);
    let path = h.repo.clone();
    h.send(Command::Project(ProjectCommand::Register { path }));
    h.wait_for("the project", |s| {
        !s.warnings.iter().any(|w| w.id.0 == "unregistered")
    });
    let id = h.snap.project.as_ref().unwrap().id.0.clone();
    let paths = h.paths.clone();
    let _state = h.quit();
    assert_eq!(turns(&paths)[0].project, id);
}

#[test]
fn a_usage_db_from_a_newer_dovetail_warns_once_and_the_app_works() {
    let dir = real_tempdir();
    let paths = test_paths(dir.path());
    std::fs::create_dir_all(&paths.data).unwrap();
    Connection::open(paths.usage_db())
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let mut h = Harness::start_on(fixture("plain_turn"), paths.clone());
    let warnings = |h: &Harness| {
        let of_usage = h.snap.warnings.iter().filter(|w| w.id.0 == "usage");
        of_usage.map(|w| w.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(warnings(&h).len(), 1, "{:?}", h.snap.warnings);
    assert!(warnings(&h)[0].starts_with("usage is not being recorded"));
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the turn", |s| finished_turns(s) == 1);
    assert!(near(coordinator_of(&h.snap).cost_usd, 0.0370902));
    assert_eq!(warnings(&h).len(), 1);
    let _state = h.quit();
    let version: u32 = Connection::open(paths.usage_db())
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 99, "left as it was");
}

const INIT: &str =
    r#"{"type":"system","subtype":"init","session_id":"s","cwd":"/tmp","permissionMode":"auto"}"#;

/// A row of `features`: source, name, count.
fn features(paths: &Paths) -> Vec<(String, String, i64)> {
    let conn = Connection::open(paths.usage_db()).expect("usage.db");
    let mut stmt = conn
        .prepare("SELECT source, name, count FROM features ORDER BY source, name")
        .expect("features");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn what_is_said_in_chats_tool_calls_and_errors_is_never_in_usage_db() {
    const SECRET: &str = "the otter keeps its key under a flat stone";
    let failing = [
        INIT.to_owned(),
        serde_json::json!({"type": "result", "subtype": "success", "is_error": true,
            "result": SECRET, "total_cost_usd": 0.01,
            "modelUsage": {"m": {"costUSD": 0.01, "outputTokens": 1}},
            "permission_denials": [{"tool_name": "Bash", "tool_use_id": "t",
                "tool_input": {"command": SECRET}}]})
        .to_string(),
    ];
    let fake = FakeDriver::from_ndjson(&failing.join("\n")).expect("lines");
    let mut h = Harness::start(fake, true, Config::default());
    prompt(&h, SECRET);
    h.wait_for("the failed turn", |s| coordinator_of(s).cost_usd > 0.0);
    let status = SECRET.to_owned();
    let call = Tool::Report(ReportTool::ReportStatus(ReportStatus { status }));
    let (text, is_error) = result_text(socket_call(&h.socket(), tool(COORDINATOR, call)));
    assert!(!is_error, "{text}");
    let paths = h.paths.clone();
    let _state = h.quit();

    // All of it was recorded, the counts at the quit.
    let count = |source: &str, name: &str| (source.to_owned(), name.to_owned(), 1);
    assert_eq!(
        features(&paths),
        [
            count("command", "chat.prompt"),
            count("tool", "core_report_status")
        ]
    );
    assert_eq!(turns(&paths).len(), 1);
    assert_eq!(
        problems(&paths).len(),
        2,
        "a refused call and a failed turn"
    );
    for file in ["usage.db", "usage.db-wal"] {
        let bytes = std::fs::read(paths.data.join(file)).unwrap_or_default();
        assert!(!bytes.windows(9).any(|w| w == b"the otter"), "in {file}");
    }
}

#[test]
fn a_start_forgets_problems_older_than_30_days() {
    let dir = real_tempdir();
    let paths = test_paths(dir.path());
    let db = dovetail_core::db::Db::open(&paths, None).unwrap();
    db.open_usage().wait().unwrap();
    drop(db);
    Connection::open(paths.usage_db())
        .unwrap()
        .execute_batch(
            "INSERT INTO problems (at_ms, project, kind) \
             SELECT (unixepoch() - days * 86400) * 1000, 'p', days || ' days' \
             FROM (SELECT 31 AS days UNION ALL SELECT 29)",
        )
        .unwrap();
    let _state = Harness::start_on(fixture("plain_turn"), paths.clone()).quit();
    assert_eq!(problems(&paths), [(None, "29 days".into(), None, None)]);
}

/// Out of memory and a failed upgrade need more around them: see
/// `a_session_killed_for_memory_…`, `an_oom_count_that_arrives_after_the_exit_…` (`sessions`) and
/// `a_failed_build_is_an_error_item_with_the_tail` (`app`).
#[test]
fn each_kind_of_problem_is_saved_once() {
    let lines = |lines: &[&str]| {
        let text = [&[INIT], lines].concat().join("\n");
        FakeDriver::from_ndjson(&text).expect("lines")
    };
    let failed = r#"{"type":"result","subtype":"success","is_error":true,"result":"no"}"#;
    let over = r#"{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":
        {"utilization":1.0,"status":"rejected","resetsAt":4102444800}}}}"#;
    let dying = lines(&[failed]).with_options(ReplayOptions {
        kill_first_before: Some((1, 11)),
        ..ReplayOptions::default()
    });
    // Each with the text that says the core has dealt with it, and the signal saved.
    let cases = [
        ("turn_failed", lines(&[failed]), "ended with an error", None),
        (
            "limit_reached",
            lines(&[&over.replace('\n', ""), failed]),
            "ended with an error",
            None,
        ),
        // Refused in an event of its own, and again in the turn's result.
        (
            "tool_refused",
            fixture("permission_denied_no_prompt_tool"),
            "Not allowed: ",
            None,
        ),
        ("crashed", dying, "ended unexpectedly", Some(11)),
        (
            "failed_to_start",
            fixture("plain_turn"),
            "\"missing\"",
            None,
        ),
    ];
    for (kind, fake, said, signal) in cases {
        let dir = real_tempdir();
        let paths = test_paths(dir.path());
        if kind == "failed_to_start" {
            std::fs::create_dir_all(paths.recipe("p").parent().unwrap()).unwrap();
            std::fs::write(paths.recipe("p"), "profile = \"missing\"\n").unwrap();
        }
        let mut h = Harness::start_on(fake, paths.clone());
        prompt(&h, "go");
        h.wait_for(kind, |s| {
            let chat = s.conversations.get(&AgentId(COORDINATOR.into()));
            let notices = chat.iter().flat_map(|c| &c.entries).map(|e| &e.text);
            notices.chain(&error_texts(s)).any(|t| t.contains(said))
        });
        let _state = h.quit();
        let expected = (Some(COORDINATOR.to_owned()), kind.to_owned(), None, signal);
        assert_eq!(problems(&paths), [expected]);
    }
}
