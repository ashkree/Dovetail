//! The state.db merge (ADR 0033 point 4, plan M5): two seeded temp databases, one merged into
//! the other.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dovetail_api::{
    inbox::InboxKind,
    research::{Evidence, FindingId, ProposalKind, SourceId},
    task::TaskId,
};
use dovetail_core::db::{Db, MergeError, MergeOptions, MergeReport, merge_state};
use rusqlite::Connection;

use common::test_paths;

/// The base: 3 tasks, an effort `web`, a coordinator and a slice, and one source the from
/// project also has.
const INTO: &str = r#"
INSERT INTO efforts (id, name, kind, created_ms, updated_ms) VALUES (2, 'web', 'feature', 1, 1);
INSERT INTO criteria (id, effort_id, text, created_ms) VALUES (1, 2, 'into-c1', 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (1, 'into-1', 'todo', 0, 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id, criterion_id) VALUES (2, 'into-2', 'todo', 1, 2, 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id, follow_up_of) VALUES (3, 'into-3', 'todo', 2, 1, 1);
INSERT INTO decisions (id, task_id, at_ms, author, text) VALUES (1, 1, 1, 'user', 'into-d1');
INSERT INTO agents (id, kind, name, status, permission_mode, task_list_id)
  VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto', 'dovetail-into-coordinator');
INSERT INTO agents (id, kind, name, status, permission_mode, task_id)
  VALUES ('slice-a', 'slice', 'a', 'idle', 'auto', 2);
INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text) VALUES (1, 'coordinator', 1, 'user', 'hi');
INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text) VALUES (2, 'coordinator', 2, 'assistant', 'hello');
INSERT INTO activity (id, at_ms, kind, text) VALUES (1, 1, 'lifecycle', 'into');
INSERT INTO messages (id, at_ms, from_agent, to_agent, text) VALUES (1, 1, 'slice-a', 'coordinator', 'm');
INSERT INTO inbox_items (id, agent_id, kind, payload, created_ms)
  VALUES (1, 'coordinator', 'question', '{"question":{"text":"q"}}', 1);
INSERT INTO coordinator_notes (id, text, created_ms) VALUES (1, 'into note', 1);
INSERT INTO kept_worktrees (path, kept_ms) VALUES ('/w/shared', 1);
INSERT INTO todo_items VALUES ('dovetail-into-coordinator', '1', 'coordinator');
INSERT INTO maps (id, task_id, title, type, current_version, drawn_by, created_ms, updated_ms)
  VALUES ('checkout', NULL, 'Checkout', 'structure', 1, 'coordinator', 1, 1);
INSERT INTO map_versions VALUES ('checkout', 1, '{}', 'coordinator', 1);
INSERT INTO research_rounds (id, task_id, n, opened_ms, brief, dir) VALUES (1, 1, 1, 1, 'b', 'rounds/01');
INSERT INTO findings (id, task_id, round_id, n, agent_id, label, path, body, body_from, created_ms)
  VALUES (1, 1, 1, 1, 'coordinator:t0', 'l', 'p', 'b', 'result', 1);
INSERT INTO sources (id, kind, locator, tool, content, cached, content_hash, fetched_ms)
  VALUES (1, 'web', 'https://shared', 'WebFetch', 'c', 1, 'h-shared', 1);
INSERT INTO finding_sources VALUES (1, 1, 'tu');
INSERT INTO blocks (id, effort_id, title, layout, created_ms) VALUES (1, 2, 'b', 'free_area', 1);
INSERT INTO cards (id, effort_id, block_id, kind, text, added_by, created_ms) VALUES (1, 2, 1, 'idea', 'i', 'user', 1);
INSERT INTO unfiled_findings (id, agent_id, label, path, body, body_from, created_ms)
  VALUES (1, 'coordinator:t0', 'u', 'findings/01-u.md', 'b', 'result', 1);
"#;

/// The merged-in project: 4 tasks (one in Unsorted), an effort also called `web`, research with
/// an open round, and a row in every table.
const FROM: &str = r#"
INSERT INTO efforts (id, name, kind, created_ms, updated_ms) VALUES (2, 'web', 'feature', 1, 1);
INSERT INTO efforts (id, name, kind, created_ms, updated_ms) VALUES (3, 'research-x', 'research', 1, 1);
INSERT INTO criteria (id, effort_id, text, created_ms) VALUES (1, 2, 'from-c1', 1);
INSERT INTO criteria (id, effort_id, text, created_ms) VALUES (2, 3, 'from-c2', 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (1, 'from-1', 'todo', 0, 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id, criterion_id) VALUES (2, 'from-2', 'todo', 1, 2, 1);
INSERT INTO tasks (id, title, status, sort_order, effort_id, criterion_id, follow_up_of)
  VALUES (3, 'from-3', 'doing', 2, 3, 2, 2);
INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (4, 'from-4', 'todo', 3, 3);
INSERT INTO task_deps VALUES (3, 2);
INSERT INTO task_related VALUES (1, 4);
INSERT INTO decisions (id, task_id, at_ms, author, text) VALUES (1, 2, 1, 'coordinator', 'from-d1 about #2');
INSERT INTO decisions (id, task_id, at_ms, author, text, supersedes) VALUES (2, 3, 2, 'user', 'from-d2', 1);
INSERT INTO agents (id, kind, name, status, permission_mode, task_list_id, created_ms)
  VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto', 'dovetail-from-coordinator', 1);
INSERT INTO agents (id, kind, name, status, permission_mode, task_id, task_list_id, worktree_path, branch, created_ms)
  VALUES ('slice-a', 'slice', 'a', 'working', 'auto', 3, 'dovetail-from-task-3', '/w/from-a', 'dovetail/a', 2);
INSERT INTO agents (id, kind, name, parent_id, status, permission_mode, tool_use_id, created_ms)
  VALUES ('coordinator:toolu_1', 'subagent', 'researcher', 'coordinator', 'idle', 'auto', 'toolu_1', 3);
INSERT INTO agents (id, kind, name, status, permission_mode, closed_ms, created_ms)
  VALUES ('slice-old', 'slice', 'old', 'idle', 'auto', 5, 4);
INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text, effort_id) VALUES (1, 'coordinator', 1, 'user', 'see #3', 3);
INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text) VALUES (2, 'slice-a', 2, 'assistant', 'ok');
INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text) VALUES (3, 'coordinator', 3, 'assistant', 'done');
INSERT INTO activity (id, at_ms, kind, agent_id, text) VALUES (1, 1, 'lifecycle', 'slice-a', 'started');
INSERT INTO activity (id, at_ms, kind, agent_id, text) VALUES (2, 2, 'lifecycle', NULL, 'note');
INSERT INTO messages (id, at_ms, from_agent, to_agent, text, msg_id) VALUES (1, 1, 'coordinator', 'slice-a', 'go', 'x');
INSERT INTO slice_queue (id, task_id, name, brief, created_ms) VALUES (1, 4, 'queued-b', 'do b', 1);
INSERT INTO coordinator_notes (id, text, created_ms) VALUES (1, 'slice a finished', 1);
INSERT INTO kept_worktrees (path, kept_ms) VALUES ('/w/shared', 2);
INSERT INTO kept_worktrees (path, kept_ms) VALUES ('/w/from-only', 2);
INSERT INTO todo_items VALUES ('dovetail-from-task-3', '1', 'slice-a');
INSERT INTO todo_items VALUES ('dovetail-from-coordinator', '1', 'coordinator');
INSERT INTO maps (id, task_id, title, type, current_version, drawn_by, created_ms, updated_ms)
  VALUES ('checkout', 2, 'Checkout', 'structure', 1, 'coordinator', 1, 1);
INSERT INTO map_versions VALUES ('checkout', 1, '{}', 'coordinator', 1);
INSERT INTO research_rounds (id, task_id, n, opened_ms, closed_ms, brief, dir) VALUES (1, 3, 1, 1, 2, 'b1', 'rounds/01');
INSERT INTO research_rounds (id, task_id, n, opened_ms, brief, dir) VALUES (2, 3, 2, 3, 'b2', 'rounds/02');
INSERT INTO findings (id, task_id, round_id, n, agent_id, label, path, body, body_from, created_ms)
  VALUES (1, 3, 1, 1, 'coordinator:toolu_1', 'one', 'rounds/01/findings/01-one.md', 'b', 'result', 1);
INSERT INTO findings (id, task_id, round_id, n, agent_id, label, path, body, body_from, created_ms)
  VALUES (2, 3, 2, 1, 'coordinator:toolu_1', 'two', 'rounds/02/findings/01-two.md', 'b', 'result', 1);
INSERT INTO sources (id, kind, locator, tool, content, cached, content_hash, fetched_ms)
  VALUES (1, 'web', 'https://shared', 'WebFetch', 'c', 1, 'h-shared', 1);
INSERT INTO sources (id, kind, locator, tool, content, cached, content_hash, fetched_ms)
  VALUES (2, 'web', 'https://from-only', 'WebFetch', 'c', 1, 'h-from', 1);
INSERT INTO finding_sources VALUES (1, 1, 'tu1');
INSERT INTO finding_sources VALUES (1, 2, 'tu2');
INSERT INTO finding_sources VALUES (2, 2, 'tu3');
INSERT INTO reports (id, task_id, round_id, at_ms, body) VALUES (1, 3, 1, 1, 'Claim [F1], from [S2] and [S1]; #3 stays.');
INSERT INTO decision_evidence VALUES (2, 'finding', 1);
INSERT INTO decision_evidence VALUES (2, 'source', 2);
INSERT INTO unfiled_findings (id, agent_id, label, path, body, body_from, created_ms)
  VALUES (1, 'coordinator:toolu_1', 'loose', 'findings/01-loose.md', 'b', 'result', 1);
INSERT INTO unfiled_finding_sources VALUES (1, 2, 'tu4');
INSERT INTO blocks (id, effort_id, title, layout, created_ms) VALUES (1, 3, 'q', 'question_tree', 1);
INSERT INTO cards (id, effort_id, block_id, kind, ref_kind, ref_id, added_by, created_ms)
  VALUES (1, 3, 1, 'finding', 'finding', '1', 'coordinator', 1);
INSERT INTO cards (id, effort_id, block_id, kind, ref_kind, ref_id, added_by, created_ms)
  VALUES (2, 3, 1, 'task', 'task', '3', 'user', 1);
INSERT INTO cards (id, effort_id, block_id, kind, ref_kind, ref_id, added_by, created_ms)
  VALUES (3, 3, NULL, 'decision', 'decision', '2', 'user', 1);
INSERT INTO cards (id, effort_id, block_id, kind, ref_kind, ref_id, added_by, created_ms)
  VALUES (4, 3, NULL, 'source', 'source', '1', 'user', 1);
INSERT INTO cards (id, effort_id, block_id, kind, ref_kind, ref_id, added_by, created_ms)
  VALUES (5, 3, NULL, 'map', 'map', 'checkout', 'user', 1);
INSERT INTO cards (id, effort_id, block_id, kind, text, added_by, created_ms)
  VALUES (6, 3, NULL, 'idea', 'idea', 'slice-a', 1);
INSERT INTO card_links VALUES (1, 2, 'answers');
INSERT INTO design_variants VALUES ('slice-a', '[]', '{}');
"#;

struct Setup {
    _dir: tempfile::TempDir,
    paths: dovetail_core::paths::Paths,
    into: PathBuf,
    from: PathBuf,
}

/// Opens both projects once through `Db` (the real migrations), then seeds them, with the inbox
/// payloads built from the API types.
fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let paths = test_paths(dir.path());
    for id in ["into", "from"] {
        drop(Db::open(&paths, Some(id)).unwrap());
    }
    let into = paths.state_db("into");
    let from = paths.state_db("from");
    Connection::open(&into)
        .unwrap()
        .execute_batch(INTO)
        .unwrap();
    let conn = Connection::open(&from).unwrap();
    conn.execute_batch(FROM).unwrap();
    let proposal = InboxKind::Proposal {
        task: TaskId(3),
        kind: ProposalKind::Decision,
        text: "pick b".into(),
        evidence: vec![
            Evidence::Finding(FindingId(2)),
            Evidence::Source(SourceId(1)),
        ],
        why: None,
        alternatives: Vec::new(),
    };
    let unfiled = InboxKind::UnfiledFinding {
        finding: 1,
        label: "loose".into(),
        sources: 1,
    };
    let permission = InboxKind::Permission {
        tool: "Bash".into(),
        input: serde_json::json!({"command": "ls"}),
        reason: None,
        suggestions: Vec::new(),
    };
    for (id, kind, payload, resolved) in [
        (1, "proposal", &proposal, None),
        (2, "unfiled_finding", &unfiled, None),
        (3, "permission", &permission, None),
        (4, "permission", &permission, Some(9)),
    ] {
        conn.execute(
            "INSERT INTO inbox_items (id, agent_id, kind, payload, created_ms, resolved_ms, answer) \
             VALUES (?1, 'coordinator', ?2, ?3, 1, ?4, ?5)",
            rusqlite::params![
                id,
                kind,
                serde_json::to_string(payload).unwrap(),
                resolved,
                resolved.map(|_| "allow")
            ],
        )
        .unwrap();
    }
    Setup {
        _dir: dir,
        paths,
        into,
        from,
    }
}

fn opts(dry_run: bool) -> MergeOptions {
    MergeOptions {
        from_project: "from".into(),
        into_project: "into".into(),
        coordinator_suffix: "(from, before merge)".into(),
        drop_repo_ids: false,
        dry_run,
    }
}

/// Every row of every table, as text, sorted: the database's content.
fn dump(path: &Path) -> BTreeMap<String, Vec<String>> {
    let conn = Connection::open(path).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
            let n = stmt.column_count();
            let mut rows: Vec<String> = stmt
                .query_map([], |r| {
                    Ok((0..n)
                        .map(|i| format!("{:?}", r.get::<_, rusqlite::types::Value>(i).unwrap()))
                        .collect::<Vec<_>>()
                        .join("|"))
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            rows.sort();
            (table, rows)
        })
        .collect()
}

fn one<T: rusqlite::types::FromSql>(conn: &Connection, sql: &str) -> T {
    conn.query_row(sql, [], |r| r.get(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn table<'a>(report: &'a MergeReport, name: &str) -> &'a dovetail_core::db::TableCount {
    report
        .tables
        .iter()
        .find(|t| t.table == name)
        .unwrap_or_else(|| panic!("no count for {name}"))
}

#[test]
fn every_row_comes_over_with_counts_checked() {
    let s = setup();
    let before = dump(&s.into);
    let report = merge_state(&s.into, &s.from, &opts(false)).unwrap();
    let after = dump(&s.into);
    let from = dump(&s.from);

    for t in &report.tables {
        let grew = after[t.table].len() - before[t.table].len();
        assert_eq!(grew as u64, t.imported, "{}", t.table);
        assert_eq!(from[t.table].len() as u64, t.source, "{}", t.table);
        assert_eq!(t.imported + t.merged + t.excluded, t.source, "{}", t.table);
    }
    assert_eq!(report.tables.len(), from.len(), "a table has no count");
    // Unsorted folds; the shared source and kept worktree are the into rows.
    assert_eq!(table(&report, "efforts").merged, 1);
    assert_eq!(table(&report, "sources").merged, 1);
    // The note counts only the sources the into project already had, not the ones just imported.
    let shared: Vec<_> = report
        .notes
        .iter()
        .filter(|n| n.contains("are shared"))
        .collect();
    assert_eq!(
        shared,
        ["1 sources the into project already had are shared"]
    );
    assert_eq!(table(&report, "kept_worktrees").merged, 1);
    assert_eq!(table(&report, "tasks").imported, 4);
    assert_eq!(table(&report, "agents").imported, 4);
    // The queued slice start is left out and named.
    assert_eq!(table(&report, "slice_queue").excluded, 1);
    assert_eq!(report.excluded.len(), 1);
    assert_eq!(report.excluded[0].row, "queued-b");
    assert_eq!(after["slice_queue"], before["slice_queue"]);
    // The into rows are all still there, unchanged.
    for (name, rows) in &before {
        for row in rows {
            assert!(after[name].contains(row), "{name}: lost {row}");
        }
    }
    assert!(!report.dry_run);
    assert!(!report.notes.is_empty());
}

#[test]
fn task_numbers_follow_the_bases_and_unsorted_folds() {
    let s = setup();
    let report = merge_state(&s.into, &s.from, &opts(false)).unwrap();
    assert_eq!(
        report.tasks,
        (1..=4)
            .map(|n| (TaskId(n), TaskId(n + 3)))
            .collect::<Vec<_>>()
    );
    let conn = Connection::open(&s.into).unwrap();
    assert_eq!(
        one::<i64>(&conn, "SELECT effort_id FROM tasks WHERE title = 'from-1'"),
        1
    );
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT COUNT(*) FROM efforts WHERE name = 'unsorted'"
        ),
        1
    );
    // The from `web` clashes with the base's and is renamed; `research-x` keeps its name.
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT e.name FROM tasks t JOIN efforts e ON e.id = t.effort_id WHERE t.title = 'from-2'"
        ),
        "web-from"
    );
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT e.name FROM tasks t JOIN efforts e ON e.id = t.effort_id WHERE t.title = 'from-3'"
        ),
        "research-x"
    );
    assert!(report.notes.iter().any(|n| n.contains("web-from")));
    // Imported tasks sort after the base's.
    assert!(
        one::<i64>(
            &conn,
            "SELECT MIN(sort_order) FROM tasks WHERE title LIKE 'from-%'"
        ) > one::<i64>(
            &conn,
            "SELECT MAX(sort_order) FROM tasks WHERE title LIKE 'into-%'"
        )
    );
    // Prose keeps its old numbers.
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT text FROM decisions WHERE text LIKE 'from-d1%'"
        ),
        "from-d1 about #2"
    );
}

/// Each relation, joined: the child row of a from row reaches the from row's new parent.
#[test]
fn every_reference_reaches_the_right_row() {
    let s = setup();
    merge_state(&s.into, &s.from, &opts(false)).unwrap();
    let conn = Connection::open(&s.into).unwrap();
    let checks: &[(&str, &str)] = &[
        (
            "SELECT c.text FROM tasks t JOIN criteria c ON c.id = t.criterion_id WHERE t.title = 'from-3'",
            "from-c2",
        ),
        (
            "SELECT e.name FROM criteria c JOIN efforts e ON e.id = c.effort_id WHERE c.text = 'from-c1'",
            "web-from",
        ),
        (
            "SELECT p.title FROM tasks t JOIN tasks p ON p.id = t.follow_up_of WHERE t.title = 'from-3'",
            "from-2",
        ),
        (
            "SELECT d.title FROM task_deps x JOIN tasks t ON t.id = x.task_id \
             JOIN tasks d ON d.id = x.depends_on WHERE t.title = 'from-3'",
            "from-2",
        ),
        (
            "SELECT b.title FROM task_related r JOIN tasks a ON a.id = r.a \
             JOIN tasks b ON b.id = r.b WHERE a.title = 'from-1'",
            "from-4",
        ),
        (
            "SELECT t.title FROM decisions d JOIN tasks t ON t.id = d.task_id WHERE d.text = 'from-d2'",
            "from-3",
        ),
        (
            "SELECT s.text FROM decisions d JOIN decisions s ON s.id = d.supersedes WHERE d.text = 'from-d2'",
            "from-d1 about #2",
        ),
        (
            "SELECT t.title FROM agents a JOIN tasks t ON t.id = a.task_id WHERE a.id = 'from.slice-a'",
            "from-3",
        ),
        (
            "SELECT p.name FROM agents a JOIN agents p ON p.id = a.parent_id WHERE a.name = 'researcher'",
            "coordinator (from, before merge)",
        ),
        (
            "SELECT e.name FROM conversation_entries c JOIN efforts e ON e.id = c.effort_id \
             WHERE c.text = 'see #3'",
            "research-x",
        ),
        (
            "SELECT a.name FROM conversation_entries c JOIN agents a ON a.id = c.agent_id \
             WHERE c.text = 'ok'",
            "a",
        ),
        (
            "SELECT a.name FROM activity x JOIN agents a ON a.id = x.agent_id WHERE x.text = 'started'",
            "a",
        ),
        (
            "SELECT f.name || '>' || t.name FROM messages m JOIN agents f ON f.id = m.from_agent \
             JOIN agents t ON t.id = m.to_agent WHERE m.text = 'go'",
            "coordinator (from, before merge)>a",
        ),
        (
            "SELECT a.name FROM inbox_items i JOIN agents a ON a.id = i.agent_id \
             WHERE i.kind = 'unfiled_finding'",
            "coordinator (from, before merge)",
        ),
        (
            "SELECT a.name FROM todo_items x JOIN agents a ON a.id = x.agent_id \
             WHERE x.list_id LIKE '%task%'",
            "a",
        ),
        (
            "SELECT t.title FROM maps m JOIN tasks t ON t.id = m.task_id WHERE m.id = 'from.checkout'",
            "from-2",
        ),
        (
            "SELECT m.title FROM map_versions v JOIN maps m ON m.id = v.map_id \
             WHERE v.map_id = 'from.checkout'",
            "Checkout",
        ),
        (
            "SELECT t.title FROM research_rounds r JOIN tasks t ON t.id = r.task_id WHERE r.brief = 'b2'",
            "from-3",
        ),
        (
            "SELECT r.brief || ',' || t.title || ',' || a.name FROM findings f \
             JOIN research_rounds r ON r.id = f.round_id JOIN tasks t ON t.id = f.task_id \
             JOIN agents a ON a.id = f.agent_id WHERE f.label = 'two'",
            "b2,from-3,researcher",
        ),
        (
            "SELECT group_concat(s.locator, ',') FROM (SELECT s.locator FROM finding_sources x \
             JOIN findings f ON f.id = x.finding_id JOIN sources s ON s.id = x.source_id \
             WHERE f.label = 'one' ORDER BY s.locator) s",
            "https://from-only,https://shared",
        ),
        (
            "SELECT t.title || ',' || r.brief FROM reports p JOIN tasks t ON t.id = p.task_id \
             JOIN research_rounds r ON r.id = p.round_id",
            "from-3,b1",
        ),
        (
            "SELECT f.label FROM decision_evidence e JOIN decisions d ON d.id = e.decision_id \
             JOIN findings f ON f.id = e.ref_id WHERE e.kind = 'finding' AND d.text = 'from-d2'",
            "one",
        ),
        (
            "SELECT s.locator FROM decision_evidence e JOIN sources s ON s.id = e.ref_id \
             WHERE e.kind = 'source'",
            "https://from-only",
        ),
        (
            "SELECT u.label || ',' || s.locator FROM unfiled_finding_sources x \
             JOIN unfiled_findings u ON u.id = x.finding_id JOIN sources s ON s.id = x.source_id",
            "loose,https://from-only",
        ),
        (
            "SELECT e.name FROM blocks b JOIN efforts e ON e.id = b.effort_id WHERE b.title = 'q'",
            "research-x",
        ),
        (
            "SELECT b.title FROM cards c JOIN blocks b ON b.id = c.block_id WHERE c.kind = 'finding'",
            "q",
        ),
        (
            "SELECT f.label FROM cards c JOIN findings f ON f.id = CAST(c.ref_id AS INTEGER) \
             WHERE c.ref_kind = 'finding'",
            "one",
        ),
        (
            "SELECT t.title FROM cards c JOIN tasks t ON t.id = CAST(c.ref_id AS INTEGER) \
             WHERE c.ref_kind = 'task'",
            "from-3",
        ),
        (
            "SELECT d.text FROM cards c JOIN decisions d ON d.id = CAST(c.ref_id AS INTEGER) \
             WHERE c.ref_kind = 'decision'",
            "from-d2",
        ),
        (
            "SELECT s.locator FROM cards c JOIN sources s ON s.id = CAST(c.ref_id AS INTEGER) \
             WHERE c.ref_kind = 'source'",
            "https://shared",
        ),
        (
            "SELECT m.id FROM cards c JOIN maps m ON m.id = c.ref_id WHERE c.ref_kind = 'map'",
            "from.checkout",
        ),
        (
            "SELECT a.name FROM cards c JOIN agents a ON a.id = c.added_by WHERE c.kind = 'idea' \
             AND c.text = 'idea'",
            "a",
        ),
        (
            "SELECT t.kind || '>' || f.kind FROM card_links l JOIN cards f ON f.id = l.from_card \
             JOIN cards t ON t.id = l.to_card WHERE l.label = 'answers'",
            "task>finding",
        ),
        (
            "SELECT a.name FROM design_variants v JOIN agents a ON a.id = v.agent_id",
            "a",
        ),
    ];
    for (sql, want) in checks {
        assert_eq!(&one::<String>(&conn, sql), want, "{sql}");
    }
    // Shared and kept rows: the base's.
    assert_eq!(one::<i64>(&conn, "SELECT COUNT(*) FROM sources"), 2);
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT kept_ms FROM kept_worktrees WHERE path = '/w/shared'"
        ),
        1
    );
    assert_eq!(
        one::<i64>(&conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
}

#[test]
fn ids_inside_text_and_json_are_rewritten() {
    let s = setup();
    merge_state(&s.into, &s.from, &opts(false)).unwrap();
    let conn = Connection::open(&s.into).unwrap();
    let id = |sql: &str| one::<i64>(&conn, sql);
    let task3 = id("SELECT id FROM tasks WHERE title = 'from-3'");
    let f1 = id("SELECT id FROM findings WHERE label = 'one'");
    let f2 = id("SELECT id FROM findings WHERE label = 'two'");
    let s2 = id("SELECT id FROM sources WHERE locator = 'https://from-only'");
    let unfiled = id("SELECT id FROM unfiled_findings WHERE label = 'loose'");

    // Task lists: a task's list gets its new number; name-keyed lists are kept apart.
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT task_list_id FROM agents WHERE id = 'from.slice-a'"
        ),
        format!("dovetail-into-task-{task3}")
    );
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT task_list_id FROM agents WHERE id = 'from.coordinator'"
        ),
        "dovetail-into-merged-from-coordinator"
    );
    let lists: Vec<String> = conn
        .prepare("SELECT list_id FROM todo_items ORDER BY list_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        lists,
        [
            "dovetail-into-coordinator".to_owned(),
            "dovetail-into-merged-from-coordinator".to_owned(),
            format!("dovetail-into-task-{task3}"),
        ]
    );

    // Report citations; `#3` in prose stays.
    assert_eq!(
        one::<String>(&conn, "SELECT body FROM reports"),
        format!("Claim [F{f1}], from [S{s2}] and [S1]; #3 stays.")
    );

    // Inbox payloads.
    let payload = |kind: &str| -> InboxKind {
        serde_json::from_str(&one::<String>(
            &conn,
            &format!("SELECT payload FROM inbox_items WHERE kind = '{kind}'"),
        ))
        .unwrap()
    };
    match payload("proposal") {
        InboxKind::Proposal { task, evidence, .. } => {
            assert_eq!(task, TaskId(task3));
            assert_eq!(
                evidence,
                [
                    Evidence::Finding(FindingId(f2)),
                    Evidence::Source(SourceId(1))
                ]
            );
        }
        other => panic!("{other:?}"),
    }
    match payload("unfiled_finding") {
        InboxKind::UnfiledFinding { finding, .. } => assert_eq!(finding, unfiled),
        other => panic!("{other:?}"),
    }
    // The unfiled finding's file name carries its id.
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT path FROM unfiled_findings WHERE label = 'loose'"
        ),
        format!("findings/{unfiled:02}-loose.md")
    );
    // Held notes are marked.
    assert_eq!(
        one::<String>(
            &conn,
            "SELECT text FROM coordinator_notes WHERE text LIKE '%finished'"
        ),
        "(from, before merge) slice a finished"
    );
}

#[test]
fn imported_agents_are_archived_and_open_items_expire() {
    let s = setup();
    merge_state(&s.into, &s.from, &opts(false)).unwrap();
    let conn = Connection::open(&s.into).unwrap();
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT COUNT(*) FROM agents WHERE id LIKE 'from.%' AND closed_ms IS NULL"
        ),
        0
    );
    // An agent closed before keeps its time.
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT closed_ms FROM agents WHERE id = 'from.slice-old'"
        ),
        5
    );
    // Only the base's own agents load as live.
    let db = Db::open(&s.paths, Some("into")).unwrap();
    let mut live: Vec<String> = db
        .load_agents()
        .wait()
        .unwrap()
        .into_iter()
        .map(|r| r.agent.id.0)
        .collect();
    live.sort();
    assert_eq!(live, ["coordinator", "slice-a"]);
    // Open items expire, except the unfiled finding; the base's own question stays open.
    let open: Vec<u64> = db
        .load_open_inbox()
        .wait()
        .unwrap()
        .into_iter()
        .map(|i| i.id.0)
        .collect();
    let unfiled = one::<i64>(
        &conn,
        "SELECT id FROM inbox_items WHERE kind = 'unfiled_finding'",
    );
    assert_eq!(open, [1, unfiled as u64]);
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT COUNT(*) FROM inbox_items WHERE answer = 'expired at merge'"
        ),
        2
    );
    // The open round is closed and no round is queued.
    assert_eq!(
        one::<i64>(
            &conn,
            "SELECT COUNT(*) FROM research_rounds WHERE closed_ms IS NULL OR queued = 1"
        ),
        1,
        "only the base's own open round"
    );
}

#[test]
fn a_dry_run_reports_everything_and_changes_nothing() {
    let s = setup();
    let into_before = dump(&s.into);
    let from_before = dump(&s.from);
    let dry = merge_state(&s.into, &s.from, &opts(true)).unwrap();
    assert!(dry.dry_run);
    assert_eq!(dump(&s.into), into_before);
    assert_eq!(dump(&s.from), from_before);

    let real = merge_state(&s.into, &s.from, &opts(false)).unwrap();
    assert_eq!(
        MergeReport {
            dry_run: false,
            ..dry
        },
        real
    );
    // The from database is only read.
    assert_eq!(dump(&s.from), from_before);
}

#[test]
fn a_failure_mid_import_leaves_the_base_unchanged() {
    let s = setup();
    // Fails on the tenth table, after tasks, agents and chat have gone in.
    Connection::open(&s.into)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_merge BEFORE INSERT ON activity \
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    let before = dump(&s.into);
    let err = merge_state(&s.into, &s.from, &opts(false)).unwrap_err();
    assert!(err.to_string().contains("injected"), "{err}");
    assert_eq!(dump(&s.into), before);
}

#[test]
fn a_dangling_reference_refuses_the_merge() {
    let s = setup();
    Connection::open(&s.from)
        .unwrap()
        .execute_batch("INSERT INTO task_deps VALUES (4, 99)")
        .unwrap();
    let before = dump(&s.into);
    let err = merge_state(&s.into, &s.from, &opts(false)).unwrap_err();
    assert!(
        matches!(
            err,
            MergeError::Dangling {
                table: "task_deps",
                column: "depends_on",
                ..
            }
        ),
        "{err}"
    );
    assert_eq!(dump(&s.into), before);
}

#[test]
fn an_unknown_table_refuses_the_merge() {
    let s = setup();
    Connection::open(&s.from)
        .unwrap()
        .execute_batch("CREATE TABLE added_later (id INTEGER PRIMARY KEY, task_id INTEGER)")
        .unwrap();
    let before = dump(&s.into);
    let err = merge_state(&s.into, &s.from, &opts(false)).unwrap_err();
    assert!(
        matches!(&err, MergeError::NoRule(t) if t == "added_later"),
        "{err}"
    );
    assert!(err.to_string().contains("added_later"));
    assert_eq!(dump(&s.into), before);
}
