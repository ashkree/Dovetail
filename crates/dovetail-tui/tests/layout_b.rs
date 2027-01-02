//! Snapshot of Layout B from the b.png world, plus structure checks.

mod support;

use dovetail_tui::layout::region::RegionId;
use support::*;

#[test]
fn layout_b_at_120_columns() {
    let mut app = app_with(world());
    insta::assert_snapshot!(render(&mut app, 120, 32));
}

#[test]
fn layout_b_at_80_columns() {
    let mut app = app_with(world());
    insta::assert_snapshot!(render(&mut app, 80, 28));
}

#[test]
fn the_status_bar_leaves_counts_to_the_side_panel() {
    let mut app = app_with(world());
    let screen = render(&mut app, 120, 32);
    let bar = screen.lines().last().expect("status bar");
    assert!(bar.contains("NORMAL"), "{bar}");
    assert!(bar.contains("business"), "{bar}");
    for gone in ["tasks", "agents", "⚠", "2.1G"] {
        assert!(!bar.contains(gone), "{gone} left the status bar: {bar}");
    }
    assert!(screen.contains("┌ overview "), "{screen}");
    assert!(screen.contains("Needs you 3"), "{screen}");
    assert!(screen.contains("┌ screens "), "{screen}");
}

#[test]
fn the_selected_row_is_highlighted_only_when_its_region_has_focus() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = app_with(world());
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).expect("terminal");
    // Focus the side panel: its first item (under the Needs you heading) has a background.
    app.on_key(key('l'), 0);
    terminal.draw(|f| app.draw(f)).expect("draw");
    let panel =
        dovetail_tui::layout::region::layout(terminal.backend().buffer().area, false, true, false)
            .side_top;
    let (side_x, row) = (panel.x, panel.y + 2);
    let cell = &terminal.backend().buffer()[(side_x + 3, row)];
    assert_ne!(cell.bg, ratatui::style::Color::Reset);
    // Focus the main region: the panel's selection loses its background.
    app.on_key(key('h'), 0);
    terminal.draw(|f| app.draw(f)).expect("draw");
    let cell = &terminal.backend().buffer()[(side_x + 3, row)];
    assert_eq!(cell.bg, ratatui::style::Color::Reset);
}

/// `core_report_status` lines show dim on a running agent's second line, after its name, cut
/// to the pane (live check, 2026-11-06).
#[test]
fn status_lines_show_under_running_agents_and_are_cut_when_narrow() {
    let mut snap = world();
    for a in &mut snap.agents {
        if a.name == "slice-4" {
            a.status_line =
                "rebasing the business surface onto main after the schema change".into();
        }
    }
    let mut app = app_with(snap.clone());
    let wide = render(&mut app, 200, 32);
    insta::assert_snapshot!(wide);
    assert!(wide.contains("rebasing the business"));
    let mut app = app_with(snap);
    let narrow = render(&mut app, 80, 28);
    assert!(narrow.contains("slice-4 · rebasing"), "{narrow}");
    assert!(
        !narrow.contains("schema change"),
        "cut in a narrow pane: {narrow}"
    );
}

/// Live check 2026-11-06: Dovetail's own Permission items and "always allow" hints showed raw
/// JSON and type names. The inbox rows, then each item opened in full (the main pane).
#[test]
fn dovetail_permission_items_read_as_plain_lines() {
    use dovetail_api::activity::inbox::{InboxId, InboxItem, InboxKind, RuleSuggestion};
    let mut snap = world();
    snap.inbox.clear();
    let item = |id, agent: &str, tool: &str, input, suggestions| InboxItem {
        options: Vec::new(),
        round: None,
        title: None,
        id: InboxId(id),
        agent: agent_id(agent),
        at_ms: NOW_MS,
        kind: InboxKind::Permission {
            tool: tool.into(),
            input,
            reason: None,
            suggestions,
        },
    };
    snap.inbox.push(item(
        1,
        "coordinator",
        dovetail_api::activity::inbox::START_JOB_PERMISSION,
        serde_json::json!({"brief": "reply ok", "name": "a helper", "task": 1,
            "stages": "Build, Land"}),
        vec![],
    ));
    snap.inbox.push(item(
        2,
        "slice-4",
        dovetail_api::activity::inbox::REMOVE_WORKTREE_PERMISSION,
        serde_json::json!({"branch": "dovetail/demo-1", "uncommitted": [],
            "unpushed_commits": 1, "worktree": "/w/demo-1"}),
        vec![],
    ));
    snap.inbox.push(item(
        3,
        "slice-7",
        "Write",
        serde_json::json!({"file_path": "/w/a.txt", "content": "hi"}),
        vec![RuleSuggestion {
            label: "switch to acceptEdits".into(),
            raw: serde_json::json!({"type": "setMode", "mode": "acceptEdits"}),
        }],
    ));
    let mut app = app_with(snap);
    type_keys(&mut app, " n");
    let side = |screen: &str| -> String {
        screen
            .lines()
            .skip_while(|l| !l.contains("┌ overview"))
            .take(8)
            .map(|l| l.chars().skip(75).collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let main = |screen: &str| -> String {
        screen
            .lines()
            .skip(1)
            .take(14)
            .map(|l| l.chars().take(75).collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut views = vec![side(&render(&mut app, 120, 40))];
    for _ in 0..3 {
        app.on_key(enter(), 0);
        views.push(main(&render(&mut app, 120, 40)));
        app.on_key(esc(), 0);
        assert_eq!(app.focus(), RegionId::SideTop, "Esc goes back to the panel");
        type_keys(&mut app, "j");
    }
    let all = views.join("\n----\n");
    assert!(!all.contains('{'), "no raw JSON:\n{all}");
    assert!(all.contains("job for a helper on #1"), "{all}");
    assert!(all.contains("dovetail/demo-1 · 1 unpushed commit"), "{all}");
    assert!(all.contains("no uncommitted changes"), "{all}");
    assert!(all.contains("A → always allow: switch to"), "{all}");
    assert!(!all.contains("setMode"), "{all}");
    insta::assert_snapshot!(all);
}

/// Task #5: long items filled the inbox. Each is one row, cut with …; Enter shows it in full.
fn long_items() -> dovetail_api::Snapshot {
    use dovetail_api::activity::inbox::{InboxId, InboxItem, InboxKind};
    let mut snap = world();
    snap.inbox.clear();
    let item = |id: u64, agent: &str, kind| InboxItem {
        options: Vec::new(),
        round: None,
        title: None,
        id: InboxId(id),
        agent: agent_id(agent),
        at_ms: NOW_MS - id as i64 * 60_000,
        kind,
    };
    snap.inbox.push(item(
        1,
        "slice-4",
        InboxKind::Question {
            text: "Should the new route live under /v2/decisions or stay under /api? \
                   The old clients still call /api, and moving it means a redirect.\n\n\
                   - /v2 matches the OpenAPI spec draft\n\
                   - /api keeps the gateway config as it is\n\n\
                   I'd go with /v2 and add the redirect in the same PR."
                .into(),
        },
    ));
    snap.inbox.push(item(
        2,
        "slice-7",
        InboxKind::Permission {
            tool: "Bash".into(),
            input: serde_json::json!({"command":
                "FS_EVAL_VIRTUAL_KEY=dev cargo test -p api get_decision -- --nocapture --test-threads=1"}),
            reason: Some("Bash commands with environment variables need approval".into()),
            suggestions: vec![],
        },
    ));
    snap.inbox.push(item(
        3,
        "slice-7",
        InboxKind::Error {
            text: "Claude Code exited with status 1: the session ran out of memory while \
                   compiling the workspace and was killed by the cgroup limit (2G)."
                .into(),
        },
    ));
    snap.inbox.push(item(
        4,
        "slice-4",
        InboxKind::FinishedTurn {
            preview: "Handler wired to the registry and the route tests pass. \
                      Next I'll update the OpenAPI spec."
                .into(),
        },
    ));
    snap
}

#[test]
fn long_items_wrap_to_two_lines_newest_first_and_keep_the_rest_for_the_detail() {
    let mut app = app_with(long_items());
    type_keys(&mut app, " n");
    let screen = render(&mut app, 120, 32);
    let col = screen
        .lines()
        .find_map(|l| l.find("┌ overview").map(|b| l[..b].chars().count()))
        .expect("panel");
    let rows: Vec<String> = screen
        .lines()
        .skip_while(|l| !l.contains("┌ overview "))
        .skip(1)
        .map(|l| l.chars().skip(col + 1).collect::<String>())
        .collect();
    let kinds: Vec<usize> = [
        "question · slice-4",
        "permission · Bash · slice-7",
        "error · slice-7",
        "finished turn · slice-4",
    ]
    .iter()
    .map(|k| rows.iter().position(|r| r.contains(k)).expect(k))
    .collect();
    assert!(
        kinds.windows(2).all(|w| w[0] < w[1]),
        "newest first: {rows:#?}"
    );
    // Each title takes at most two lines above its kind line.
    let mut above = 0;
    for kind in &kinds {
        assert!(*kind - above <= 3, "{rows:#?}");
        above = *kind + 1;
    }
    assert!(
        !screen.contains("gateway config"),
        "full text stays in the detail"
    );
    insta::assert_snapshot!(screen);
}

#[test]
fn enter_shows_a_long_item_in_full_with_its_keys() {
    let mut app = app_with(long_items());
    // Newest first: the question is the first row.
    type_keys(&mut app, " n");
    app.on_key(enter(), 0);
    assert_eq!(app.focus(), RegionId::Main);
    let screen = render(&mut app, 120, 32);
    assert!(screen.contains("gateway config"), "{screen}");
    insta::assert_snapshot!(screen);
    // The answer keys work in the detail too.
    assert_eq!(press(&mut app, "r"), vec![], "r opens a prompt");
    type_keys(&mut app, "/v2 please");
    app.on_key(enter(), 1);
    assert_eq!(
        app.take_commands(),
        vec![dovetail_api::Command::Inbox(
            dovetail_api::activity::inbox::InboxCommand::AnswerQuestion {
                item: dovetail_api::activity::inbox::InboxId(1),
                text: "/v2 please".into()
            }
        )]
    );
}

#[test]
fn y_in_a_permission_items_detail_allows_it() {
    let mut app = app_with(long_items());
    type_keys(&mut app, " nj");
    app.on_key(enter(), 0);
    let screen = render(&mut app, 120, 32);
    assert!(screen.contains("--test-threads=1"), "{screen}");
    assert_eq!(
        press(&mut app, "y"),
        vec![dovetail_api::Command::Inbox(
            dovetail_api::activity::inbox::InboxCommand::AnswerPermission {
                item: dovetail_api::activity::inbox::InboxId(2),
                answer: dovetail_api::activity::inbox::PermissionAnswer::Allow
            }
        )]
    );
}

#[test]
fn focus_mode_hides_the_side_column_and_l_brings_it_back() {
    let mut app = app_with(world());
    press(&mut app, " z");
    assert!(app.focus_mode());
    let screen = render(&mut app, 100, 30);
    assert!(!screen.contains("┌ overview "), "{screen}");
    press(&mut app, "l");
    assert!(!app.focus_mode());
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("┌ overview "), "{screen}");
}

#[test]
fn picking_inbox_item_from_finder_in_focus_mode_exits_focus_mode() {
    let mut app = app_with(world());
    press(&mut app, " z");
    assert!(app.focus_mode());
    // Open the finder (<leader><leader>), filter to the question inbox item, and pick it.
    type_keys(&mut app, "  route prefix");
    app.on_key(enter(), 0);
    assert!(!app.focus_mode());
    assert_eq!(app.focus(), RegionId::SideTop);
    let screen = render(&mut app, 120, 32);
    assert!(screen.contains("┌ overview "), "{screen}");
}
