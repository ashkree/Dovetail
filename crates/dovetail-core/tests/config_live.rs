//! Task #59: `config_propose` and live reloads of `config.toml`.

mod common;

use common::*;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dovetail_api::Snapshot;
use dovetail_api::inbox::{CONFIG_CHANGE_PERMISSION, InboxCommand, InboxId, PermissionAnswer};
use dovetail_api::{Command, inbox::InboxKind};
use dovetail_core::config::Config;
use dovetail_core::memory::Scopes;
use dovetail_driver::{FakeDriver, ReplayOptions};
use dovetail_tools::Tool;
use dovetail_tools::config::{ConfigChange, ConfigTool, ProposeConfig};
use serde_json::{Value, json};

const FILE: &str = "\
# Mine: keep this comment
max_slices = 3 # three is plenty
reading_width = 100

[memory]
coordinator_gb = 4
";

fn propose(changes: &[(&str, Value)]) -> Tool {
    Tool::Config(ConfigTool::Propose(ProposeConfig {
        changes: changes
            .iter()
            .map(|(key, value)| ConfigChange {
                key: (*key).into(),
                value: value.clone(),
            })
            .collect(),
        why: "room for more slices".into(),
    }))
}

fn config_item(s: &Snapshot) -> Option<(InboxId, Value)> {
    s.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Permission { tool, input, .. } if tool == CONFIG_CHANGE_PERMISSION => {
            Some((i.id, input.clone()))
        }
        _ => None,
    })
}

fn config_file(h: &Harness) -> PathBuf {
    h.paths.config.join("config.toml")
}

fn start_with_file(scopes: Option<Scopes>) -> Harness {
    start_with(fixture("plain_turn"), scopes)
}

/// The harness's config folder does not exist before the core starts; the core makes it, then
/// watches it. Writes the file (again, until the watch is in place) and waits for the reload.
fn start_with(driver: FakeDriver, scopes: Option<Scopes>) -> Harness {
    let mut h = Harness::start_scoped(driver, true, Config::default(), scopes);
    for _ in 0..50 {
        if h.paths.config.is_dir() {
            std::fs::write(config_file(&h), FILE).unwrap();
        }
        h.drain(Duration::from_millis(200));
        if h.snap.reading_width == 100 {
            return h;
        }
    }
    panic!("config.toml was never reloaded");
}

fn answer(h: &Harness, item: InboxId, yes: bool) {
    let answer = if yes {
        PermissionAnswer::Allow
    } else {
        PermissionAnswer::Deny { message: None }
    };
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer,
    }));
}

#[test]
fn an_approved_proposal_writes_the_file_with_its_comments_and_applies_live() {
    let mut h = start_with_file(None);
    let (text, is_error) = h.call(propose(&[
        ("max_slices", json!(5)),
        ("max_efforts", json!(6)),
        ("claude", json!("/opt/claude")),
    ]));
    assert!(!is_error, "{text}");
    h.wait_for("the item", |s| config_item(s).is_some());
    let (item, input) = config_item(&h.snap).unwrap();
    let diff = input["diff"].as_str().unwrap();
    assert!(
        diff.contains("- max_slices = 3 # three is plenty\n+ max_slices = 5 # three is plenty"),
        "{diff}"
    );
    let applies: Vec<&str> = input["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["applies"].as_str().unwrap())
        .collect();
    assert_eq!(
        applies,
        ["applies now", "applies now", "needs a Dovetail restart"]
    );
    // Nothing is written before the answer.
    assert_eq!(std::fs::read_to_string(config_file(&h)).unwrap(), FILE);

    answer(&h, item, true);
    h.wait_for("the new effort limit", |s| s.effort_limit == 6);
    let written = std::fs::read_to_string(config_file(&h)).unwrap();
    assert!(written.starts_with("# Mine: keep this comment\nmax_slices = 5 # three is plenty\n"));
    assert!(written.contains("claude = \"/opt/claude\""), "{written}");
    let note = h.wait_for_note("config_propose: the user approved");
    assert!(note.contains("max_slices: 3 → 5 (applies now)"), "{note}");
    assert!(
        note.contains("claude: (unset) → \"/opt/claude\" (needs a Dovetail restart)"),
        "{note}"
    );
    h.quit();
}

#[test]
fn a_declined_proposal_changes_nothing() {
    let mut h = start_with_file(None);
    h.call(propose(&[("max_efforts", json!(9))]));
    h.wait_for("the item", |s| config_item(s).is_some());
    let (item, _) = config_item(&h.snap).unwrap();
    let limit = h.snap.effort_limit;
    answer(&h, item, false);
    h.wait_for("the item gone", |s| config_item(s).is_none());
    h.wait_for_note("config_propose: the user declined");
    assert_eq!(std::fs::read_to_string(config_file(&h)).unwrap(), FILE);
    assert_eq!(h.snap.effort_limit, limit);
    h.quit();
}

#[test]
fn bad_proposals_are_refused_before_the_user_sees_them() {
    let mut h = start_with_file(None);
    let (text, is_error) = h.call(propose(&[("memory.slicegb", json!(2))]));
    assert!(
        is_error && text.contains("not a Dovetail setting"),
        "{text}"
    );
    let (text, is_error) = h.call(propose(&[("max_slices", json!("lots"))]));
    assert!(is_error && text.contains("not be a valid config"), "{text}");
    let (text, is_error) = h.call(propose(&[]));
    assert!(is_error && text.contains("changes"), "{text}");
    h.drain(Duration::from_millis(100));
    assert!(config_item(&h.snap).is_none());
    h.quit();
}

#[test]
fn mcp_and_profile_changes_carry_a_warning() {
    let mut h = start_with_file(None);
    h.call(propose(&[
        (
            "mcp.files",
            json!({"command": "npx", "args": ["files-mcp"]}),
        ),
        ("default_profile", json!("work")),
        ("profiles.work", json!("/p/work")),
    ]));
    h.wait_for("the item", |s| config_item(s).is_some());
    let (_, input) = config_item(&h.snap).unwrap();
    let cautions = input["cautions"].to_string();
    assert!(cautions.contains("command Dovetail will run"), "{cautions}");
    assert!(cautions.contains("Claude account is billed"), "{cautions}");
    h.quit();
}

#[test]
fn a_hand_edit_reloads_and_invalid_toml_keeps_the_running_config() {
    let mut h = start_with_file(None);
    std::fs::write(config_file(&h), "reading_width = 88\nmax_efforts = 2\n").unwrap();
    h.wait_for("the hand edit", |s| {
        s.reading_width == 88 && s.effort_limit == 2
    });
    h.wait_for("the reload in the feed", |s| {
        s.activity
            .iter()
            .any(|a| a.text.starts_with("config.toml reloaded:"))
    });

    // Broken: the running settings stay, and a warning says why.
    std::fs::write(config_file(&h), "reading_width = = 70\n").unwrap();
    h.wait_for("the warning", |s| {
        s.warnings.iter().any(|w| w.id.0 == "config-invalid")
    });
    assert_eq!(h.snap.reading_width, 88);
    // A proposal cannot edit a file that does not parse.
    let (text, is_error) = h.call(propose(&[("max_efforts", json!(3))]));
    assert!(is_error && text.contains("not valid TOML"), "{text}");

    // Fixed: the warning goes.
    std::fs::write(config_file(&h), "reading_width = 70\n").unwrap();
    h.wait_for("the fix", |s| {
        s.reading_width == 70 && !s.warnings.iter().any(|w| w.id.0 == "config-invalid")
    });
    h.quit();
}

/// A `systemctl` that logs its arguments.
fn fake_systemctl(dir: &Path) -> (PathBuf, PathBuf) {
    let log = dir.join("systemctl.log");
    let script = dir.join("systemctl");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

#[test]
fn a_new_memory_cap_reaches_running_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let (script, log) = fake_systemctl(tmp.path());
    SYSTEMCTL.with(|s| *s.borrow_mut() = Some(script.into_os_string()));
    let scopes = Scopes::Available {
        slice_dir: tmp.path().join("slice"),
        escape_dollars: false,
    };
    // Held mid-turn, so the session is running when the cap changes.
    let fake = fixture("plain_turn").with_options(ReplayOptions {
        pause_before: vec![2],
        ..ReplayOptions::default()
    });
    let mut h = start_with(fake.clone(), Some(scopes));
    prompt(&h, "hello");
    h.wait_for("the coordinator working", |s| {
        coordinator_of(s).status == dovetail_api::agent::AgentStatus::Working
    });
    h.call(propose(&[("memory.coordinator_gb", json!(6))]));
    h.wait_for("the item", |s| config_item(s).is_some());
    let (item, input) = config_item(&h.snap).unwrap();
    assert_eq!(input["changes"][0]["applies"], "applies now");
    answer(&h, item, true);
    let note = h.wait_for_note("config_propose: the user approved");
    assert!(
        note.contains("Memory caps set on 1 running session"),
        "{note}"
    );
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        logged.trim(),
        "--user set-property --runtime dovetail-p-coordinator.scope MemoryMax=6442450944"
    );
    fake.resume();
    h.quit();
}
