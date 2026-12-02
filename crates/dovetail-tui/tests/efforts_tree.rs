//! The efforts tree (ADR 0032 §3): `<leader>e`, `:efforts` or the `efforts` tab show the
//! project's efforts, their tasks and their agents across the main region. `h`/`l` fold and
//! unfold (and keep region focus where there is nothing to fold), `Enter` opens an agent's
//! conversation or a task's detail and folds an effort. It replaces the v1 board.

mod support;

use dovetail_api::{
    Command, ServerMsg, Snapshot,
    app::AppCommand,
    research::{ResearchSummary, RoundSummary},
    tracking::effort::{
        Criterion, CriterionId, CriterionState, Effort, EffortChange, EffortCommand, EffortId,
        EffortKind, EffortStatus, NewEffort, UNSORTED_EFFORT, UNSORTED_EFFORT_NAME, WhereWasI,
    },
    tracking::project::{RepoId, RepoSummary},
    tracking::task::{TaskChange, TaskCommand, TaskId, TaskStatus},
};
use dovetail_tui::App;
use dovetail_tui::layout::region::{RegionId, layout};
use support::*;

const BUSINESS: EffortId = EffortId(2);
const EVAL_KEYS: EffortId = EffortId(3);
const LEGACY: EffortId = EffortId(4);

fn effort(id: EffortId, name: &str, kind: EffortKind, goal: &str) -> Effort {
    Effort {
        id,
        name: name.into(),
        kind,
        question_or_goal: goal.into(),
        status: EffortStatus::Open,
        where_was_i: WhereWasI::default(),
        criteria: vec![],
    }
}

fn criterion(id: i64, effort: EffortId, text: &str, state: CriterionState) -> Criterion {
    Criterion {
        id: CriterionId(id),
        effort,
        text: text.into(),
        state,
        evidence: None,
    }
}

/// The b.png world sorted into efforts: business-surface (#1 serving a criterion, #2 serving
/// none) with slice-4 and slice-7 working on it; eval-keys, a research effort with no criteria
/// (#3, with research filed); legacy-api, closed (#5, done); and #4 still in Unsorted.
fn efforts_world() -> Snapshot {
    let mut snap = world();
    let mut business = effort(
        BUSINESS,
        "business-surface",
        EffortKind::Feature,
        "Businesses manage their own decisions",
    );
    business.criteria = vec![
        criterion(
            1,
            BUSINESS,
            "Routes are covered by tests",
            CriterionState::Met,
        ),
        criterion(2, BUSINESS, "OpenAPI spec matches", CriterionState::Claimed),
        criterion(3, BUSINESS, "No 500 on get_decision", CriterionState::Open),
    ];
    let mut legacy = effort(
        LEGACY,
        "legacy-api",
        EffortKind::Cleanup,
        "Drop the v0 routes",
    );
    legacy.status = EffortStatus::Closed;
    snap.efforts = vec![
        effort(
            UNSORTED_EFFORT,
            UNSORTED_EFFORT_NAME,
            EffortKind::Cleanup,
            "Tasks not sorted into an effort yet",
        ),
        business,
        effort(
            EVAL_KEYS,
            "eval-keys",
            EffortKind::Research,
            "Which key flow lets evals run without a real key?",
        ),
        legacy,
    ];
    for (id, effort, criterion) in [
        (1, BUSINESS, Some(1)),
        (2, BUSINESS, None),
        (3, EVAL_KEYS, None),
        (5, LEGACY, None),
    ] {
        let task = snap
            .tasks
            .iter_mut()
            .find(|t| t.id == TaskId(id))
            .expect("task");
        task.effort = effort;
        task.criterion = criterion.map(CriterionId);
    }
    snap.research.push(ResearchSummary {
        task: TaskId(3),
        dir: "/data/research/3-eval-key-flow".into(),
        rounds: vec![RoundSummary {
            id: 1,
            n: 1,
            brief: "Compare key flows".into(),
            dir: "rounds/01-2026-11-01".into(),
            opened_ms: NOW_MS,
            closed_ms: Some(NOW_MS),
            findings: 3,
            queued: false,
        }],
        findings: 3,
        quick_findings: 0,
        sources: 5,
        report_ms: None,
        kind: None,
    });
    if let Some(project) = snap.project.as_mut() {
        project.repos = vec![RepoSummary {
            id: RepoId(1),
            name: "business-api".into(),
            path: "/src/business".into(),
        }];
    }
    snap
}

fn leader(app: &mut App, keys: &str) {
    app.on_key(key(' '), 0);
    for (i, c) in keys.chars().enumerate() {
        app.on_key(key(c), 1 + i as u64);
    }
}

/// The efforts world with the efforts tree open and focused.
fn efforts() -> App {
    let mut app = app_with(efforts_world());
    leader(&mut app, "e");
    app
}

/// The text of the efforts tree's row under the cursor (the row the selection background sits
/// on, in the main region).
fn cursor_row(app: &mut App) -> String {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).expect("terminal");
    terminal.draw(|f| app.draw(f)).expect("draw");
    let buffer = terminal.backend().buffer();
    let main = layout(buffer.area, false, true).main;
    for y in main.y..main.y + main.height {
        if buffer[(main.x + 3, y)].bg != ratatui::style::Color::Reset {
            return (main.x..main.x + main.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string();
        }
    }
    String::new()
}

/// Moves the cursor onto the first row whose text holds `needle`.
fn to_row(app: &mut App, needle: &str) {
    type_keys(app, "gg");
    for _ in 0..40 {
        if cursor_row(app).contains(needle) {
            return;
        }
        app.on_key(key('j'), 5);
    }
    panic!("no efforts tree row containing {needle:?}");
}

/// The screen line holding `needle`.
fn line_with(screen: &str, needle: &str) -> String {
    screen
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} not on screen:\n{screen}"))
        .to_string()
}

/// The main region of a 160-column screen, so the side column's tree never answers for it.
fn main_text(app: &mut App) -> String {
    render(app, 160, 40)
        .lines()
        .map(|l| l.chars().take(100).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

// --- opening ---

#[test]
fn leader_e_opens_the_efforts_tree_focused_and_again_goes_back() {
    let mut app = efforts();
    assert_eq!(app.focus(), RegionId::Main);
    let screen = render(&mut app, 160, 40);
    assert!(screen.contains("efforts · business · 2 open"), "{screen}");
    leader(&mut app, "e");
    assert!(!render(&mut app, 160, 40).contains("efforts · business"));
}

#[test]
fn the_efforts_command_opens_it_and_esc_goes_back() {
    let mut app = app_with(efforts_world());
    type_keys(&mut app, ":efforts");
    app.on_key(enter(), 100);
    assert!(render(&mut app, 160, 40).contains("efforts · business"));
    app.on_key(esc(), 101);
    assert!(!render(&mut app, 160, 40).contains("efforts · business"));
}

// --- rows ---

#[test]
fn efforts_show_kind_status_goal_criteria_and_running_slices() {
    let mut app = efforts();
    let screen = main_text(&mut app);
    let row = line_with(&screen, "business-surface");
    assert!(row.contains("feature · open"), "{row}");
    assert!(row.contains("Businesses manage"), "{row}");
    assert!(row.contains("criteria 1/3 met · 2 running"), "{row}");
    let row = line_with(&screen, "eval-keys");
    assert!(row.contains("research · open"), "{row}");
    assert!(row.contains("no criteria"), "{row}");
}

#[test]
fn tasks_show_status_needs_you_drift_and_research() {
    let mut app = efforts();
    let screen = main_text(&mut app);
    let row = line_with(&screen, "get_decision 500");
    assert!(row.contains("in progress"), "{row}");
    assert!(row.contains("needs you"), "{row}");
    assert!(row.contains("⚑ no criterion"), "{row}");
    // #1 serves a criterion: no drift flag.
    let row = line_with(&screen, "business surface");
    assert!(!row.contains("no criterion"), "{row}");
    // A research effort with no criteria flags nothing.
    let row = line_with(&screen, "idea: eval key flow");
    assert!(row.contains("to do"), "{row}");
    assert!(!row.contains("no criterion"), "{row}");
    assert!(row.contains("3 findings"), "{row}");
}

#[test]
fn a_slice_row_shows_its_kind_repo_and_branch() {
    let mut app = efforts();
    let row = line_with(&main_text(&mut app), "slice-7");
    assert!(
        row.contains("slice  business-api ⎇ dovetail/slice-7"),
        "{row}"
    );
}

#[test]
fn unsorted_comes_last() {
    let mut app = efforts();
    let screen = main_text(&mut app);
    let at = |needle: &str| screen.find(needle).expect(needle);
    assert!(at(UNSORTED_EFFORT_NAME) > at("legacy-api"), "{screen}");
    assert!(at("legacy-api") > at("eval-keys"), "{screen}");
    assert!(at("docs sweep") > at(UNSORTED_EFFORT_NAME), "{screen}");
}

#[test]
fn unsorted_is_hidden_when_empty() {
    let mut snap = efforts_world();
    for task in snap
        .tasks
        .iter_mut()
        .filter(|t| t.effort == UNSORTED_EFFORT)
    {
        task.effort = EVAL_KEYS;
    }
    let mut app = app_with(snap);
    leader(&mut app, "e");
    let screen = main_text(&mut app);
    assert!(!screen.contains(UNSORTED_EFFORT_NAME), "{screen}");
    assert!(screen.contains("docs sweep"), "{screen}");
}

#[test]
fn a_task_of_an_effort_the_snapshot_does_not_list_shows_under_unsorted() {
    let mut snap = efforts_world();
    snap.tasks[3].effort = EffortId(99);
    let mut app = app_with(snap);
    leader(&mut app, "e");
    let screen = main_text(&mut app);
    assert!(screen.find("docs sweep") > screen.find(UNSORTED_EFFORT_NAME));
}

#[test]
fn with_no_efforts_every_task_is_in_unsorted() {
    let mut app = app_with(world());
    leader(&mut app, "e");
    let screen = main_text(&mut app);
    assert!(screen.contains(UNSORTED_EFFORT_NAME), "{screen}");
    assert!(screen.contains("business surface"), "{screen}");
}

// --- folding ---

#[test]
fn a_closed_effort_starts_folded_and_l_unfolds_it() {
    let mut app = efforts();
    assert!(!main_text(&mut app).contains("release notes"));
    to_row(&mut app, "legacy-api");
    type_keys(&mut app, "l");
    assert!(main_text(&mut app).contains("release notes"));
}

#[test]
fn h_folds_an_effort_and_l_unfolds_it() {
    let mut app = efforts();
    to_row(&mut app, "business-surface");
    type_keys(&mut app, "h");
    let screen = main_text(&mut app);
    assert!(!screen.contains("get_decision 500"), "{screen}");
    assert!(
        line_with(&screen, "business-surface").contains("▸"),
        "{screen}"
    );
    type_keys(&mut app, "l");
    assert!(main_text(&mut app).contains("get_decision 500"));
}

#[test]
fn h_on_a_leaf_goes_to_the_parent_and_l_on_an_open_node_to_its_first_child() {
    let mut app = efforts();
    to_row(&mut app, "idea: eval key flow");
    type_keys(&mut app, "h");
    assert!(cursor_row(&mut app).contains("eval-keys"));
    type_keys(&mut app, "l");
    assert!(cursor_row(&mut app).contains("idea: eval key flow"));
}

#[test]
fn l_on_a_leaf_keeps_its_region_focus() {
    let mut app = efforts();
    to_row(&mut app, "idea: eval key flow");
    type_keys(&mut app, "l");
    assert!(app.focus().is_side(), "{:?}", app.focus());
}

#[test]
fn o_and_enter_toggle_an_effort() {
    let mut app = efforts();
    to_row(&mut app, "business-surface");
    type_keys(&mut app, "o");
    assert!(!main_text(&mut app).contains("get_decision 500"));
    app.on_key(enter(), 50);
    assert!(main_text(&mut app).contains("get_decision 500"));
}

#[test]
fn folding_a_task_hides_its_agents() {
    let mut app = efforts();
    to_row(&mut app, "get_decision 500");
    type_keys(&mut app, "h");
    assert!(!main_text(&mut app).contains("slice-7"));
}

// --- live updates ---

#[test]
fn the_cursor_stays_on_its_row_across_live_updates() {
    let mut app = efforts();
    to_row(&mut app, "idea: eval key flow");
    // A new task lands above it, and another moves from the effort before it to Unsorted.
    let mut snap = app.snapshot().clone();
    let mut added = snap.tasks[0].clone();
    added.id = TaskId(6);
    added.title = "route docs".into();
    snap.tasks.push(added);
    snap.tasks
        .iter_mut()
        .find(|t| t.id == TaskId(2))
        .expect("task")
        .effort = UNSORTED_EFFORT;
    app.on_server(ServerMsg::Snapshot(snap));
    assert!(cursor_row(&mut app).contains("idea: eval key flow"));
}

#[test]
fn a_row_that_disappears_leaves_the_cursor_nearby() {
    let mut app = efforts();
    to_row(&mut app, "idea: eval key flow");
    let mut snap = app.snapshot().clone();
    snap.tasks
        .iter_mut()
        .find(|t| t.id == TaskId(3))
        .expect("task")
        .status = TaskStatus::Archived;
    app.on_server(ServerMsg::Snapshot(snap));
    assert!(!cursor_row(&mut app).is_empty());
}

// --- actions ---

#[test]
fn enter_on_an_agent_opens_its_conversation() {
    let mut app = efforts();
    to_row(&mut app, "slice-7");
    app.on_key(enter(), 50);
    assert_eq!(app.open_agent().map(|a| a.0.as_str()), Some("slice-7"));
    assert_eq!(app.focus(), RegionId::Main);
    assert!(!render(&mut app, 160, 40).contains("efforts · business"));
}

#[test]
fn enter_on_a_task_opens_its_detail_and_esc_returns_to_the_efforts_tree() {
    let mut app = efforts();
    to_row(&mut app, "docs sweep");
    app.on_key(enter(), 50);
    let screen = render(&mut app, 160, 40);
    assert!(!screen.contains("efforts · business"), "{screen}");
    assert!(screen.contains("docs sweep"), "{screen}");
    app.on_key(esc(), 51);
    assert!(render(&mut app, 160, 40).contains("efforts · business"));
}

#[test]
fn s_cycles_the_status_of_the_task_under_the_cursor() {
    let mut app = efforts();
    to_row(&mut app, "idea: eval key flow");
    assert_eq!(
        press(&mut app, "s"),
        [Command::Task(TaskCommand::Update {
            id: TaskId(3),
            patch: vec![TaskChange::Status(TaskStatus::InProgress)],
        })]
    );
}

#[test]
fn s_on_an_effort_asks_for_a_task() {
    let mut app = efforts();
    to_row(&mut app, "eval-keys");
    assert!(press(&mut app, "s").is_empty());
    assert_eq!(app.note(), Some("select a task first"));
}

#[test]
fn e_on_a_slice_row_opens_its_worktree_and_on_a_task_edits_the_title() {
    let mut app = efforts();
    to_row(&mut app, "slice-7");
    assert_eq!(
        press(&mut app, "e"),
        [Command::App(AppCommand::OpenEditor {
            path: "/wt/slice-7".into(),
        })]
    );
    let mut app = efforts();
    to_row(&mut app, "docs sweep");
    assert!(press(&mut app, "e").is_empty());
    assert!(render(&mut app, 160, 40).contains("docs sweep"));
}

#[test]
fn y_on_a_slice_row_copies_its_worktree_path() {
    let mut app = efforts();
    to_row(&mut app, "slice-4");
    assert_eq!(
        press(&mut app, "y"),
        [Command::App(AppCommand::Copy {
            text: "/wt/slice-4".into(),
        })]
    );
}

#[test]
fn y_on_a_task_row_has_no_worktree_to_copy() {
    let mut app = efforts();
    to_row(&mut app, "docs sweep");
    assert!(press(&mut app, "y").is_empty());
    assert_eq!(app.note(), Some("no slice worktree here"));
}

#[test]
fn a_opens_quick_capture() {
    let mut app = efforts();
    to_row(&mut app, "docs sweep");
    type_keys(&mut app, "a");
    assert!(render(&mut app, 160, 40).contains("linked to"));
}

// --- snapshots ---

#[test]
fn snapshot_efforts_tree_at_80() {
    let mut app = efforts();
    insta::assert_snapshot!(render(&mut app, 80, 34));
}

#[test]
fn snapshot_efforts_tree_at_120() {
    let mut app = efforts();
    insta::assert_snapshot!(render(&mut app, 120, 34));
}

#[test]
fn snapshot_efforts_tree_at_200() {
    let mut app = efforts();
    insta::assert_snapshot!(render(&mut app, 200, 34));
}

// --- Stage 1: sidebar effort tree & in-TUI effort management ---

#[test]
fn sidebar_expands_focused_effort_and_folds_others_with_no_v1_buckets() {
    let mut app = app_with(efforts_world());
    assert_eq!(app.focused_effort(), Some(BUSINESS));
    let screen = render(&mut app, 120, 40);
    for old_bucket in ["Now (", "Next (", "Later (", "Done ("] {
        assert!(
            !screen.contains(old_bucket),
            "v1 bucket {old_bucket:?} must not appear in sidebar: {screen}"
        );
    }
    // Focused effort is expanded with its accent marker, criteria count, and tasks.
    assert!(screen.contains("● business-surface"), "{screen}");
    assert!(screen.contains("1/3"), "{screen}");
    assert!(screen.contains("business surface"), "{screen}");
    // Other efforts (open, closed, and Unsorted) are folded by default.
    assert!(screen.contains("▸ eval-keys"), "{screen}");
    assert!(!screen.contains("idea: eval key flow"), "{screen}");
    assert!(screen.contains("▸ legacy-api"), "{screen}");
    assert!(!screen.contains("release notes"), "{screen}");
    assert!(screen.contains("▸ unsorted"), "{screen}");
    assert!(!screen.contains("docs sweep"), "{screen}");
}

#[test]
fn sidebar_hides_unsorted_when_it_has_no_open_tasks() {
    let mut snap = efforts_world();
    // Move open task #4 out of Unsorted; leave no open tasks in Unsorted.
    snap.tasks
        .iter_mut()
        .find(|t| t.id == TaskId(4))
        .expect("task 4")
        .effort = EVAL_KEYS;
    let mut app = app_with(snap);
    let screen = render(&mut app, 120, 40);
    assert!(
        !screen.contains("unsorted"),
        "Unsorted with no open tasks should be hidden: {screen}"
    );
}

#[test]
fn enter_on_a_folded_effort_in_sidebar_focuses_and_expands_it() {
    let mut app = app_with(efforts_world());
    assert_eq!(app.focused_effort(), Some(BUSINESS));
    // Focus SideBottom tree.
    press(&mut app, "lj");
    select(&mut app, "eval-keys");
    assert_eq!(app.selected_effort(), Some(EVAL_KEYS));
    app.on_key(enter(), 10);
    assert_eq!(app.focused_effort(), Some(EVAL_KEYS));
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("● eval-keys"), "{screen}");
    assert!(screen.contains("idea: eval key flow"), "{screen}");
    // Previously focused effort folds back automatically.
    assert!(screen.contains("▸ business-surface"), "{screen}");
    assert!(!screen.contains("get_decision 500"), "{screen}");
}

#[test]
fn capital_a_and_colon_effort_commands_emit_effort_commands() {
    let mut app = app_with(efforts_world());
    // Focus SideBottom tree and press `A`: opens command line prefilled with `effort new `.
    press(&mut app, "lj");
    type_keys(&mut app, "A");
    type_keys(&mut app, "auth --kind fix Fix login");
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Create(NewEffort {
            name: "auth".into(),
            kind: EffortKind::Fix,
            question_or_goal: "Fix login".into(),
        }))]
    );

    // Select business-surface and test rename, goal, close, reopen.
    select(&mut app, "business-surface");
    type_keys(&mut app, ":effort rename core-surface");
    app.on_key(enter(), 200);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Rename {
            id: BUSINESS,
            name: "core-surface".into(),
        })]
    );

    type_keys(&mut app, ":effort goal New goal");
    app.on_key(enter(), 300);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::QuestionOrGoal("New goal".into())],
        })]
    );

    type_keys(&mut app, ":effort close");
    app.on_key(enter(), 400);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::Status(EffortStatus::Closed)],
        })]
    );

    type_keys(&mut app, ":effort reopen");
    app.on_key(enter(), 500);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::Status(EffortStatus::Open)],
        })]
    );
}

#[test]
fn m_on_a_task_opens_effort_picker_and_emits_task_move() {
    let mut app = app_with(efforts_world());
    press(&mut app, "lj");
    select(&mut app, "business surface");
    type_keys(&mut app, "m");
    let screen = render(&mut app, 120, 40);
    assert!(screen.contains("Move #1 to effort"), "{screen}");
    assert!(screen.contains("eval-keys"), "{screen}");
    // Closed efforts are not offered.
    assert!(!screen.contains("legacy-api"), "{screen}");
    type_keys(&mut app, "eval");
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Task(TaskCommand::Move {
            id: TaskId(1),
            effort: EVAL_KEYS,
            criterion: None,
        })]
    );
}

#[test]
fn mock_core_sidebar_starts_with_focused_effort_expanded() {
    let core = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
    let mut app = app_with(core.state().clone());
    assert!(app.focused_effort().is_some());
    let screen = render(&mut app, 120, 40);
    for old_bucket in ["Now (", "Next (", "Later (", "Done ("] {
        assert!(!screen.contains(old_bucket), "{screen}");
    }
    assert!(screen.contains("● "), "{screen}");
}
