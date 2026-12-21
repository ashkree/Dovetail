//! The efforts tree (ADR 0032 §3): `<leader>e`, `:efforts` or the `efforts` tab show the
//! project's efforts, their tasks and their agents across the main region. `h`/`l` fold and
//! unfold (and keep region focus where there is nothing to fold), `Enter` opens an agent's
//! conversation or a task's detail and folds an effort. It replaces the v1 board.

mod support;

use dovetail_api::{
    Command, ServerMsg, Snapshot,
    agents::agent::{AgentCommand, AgentKind, AgentStatus},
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
    while let Some(d) = app.next_deadline_ms() {
        app.on_timeout(d);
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
fn o_toggles_an_effort() {
    let mut app = efforts();
    to_row(&mut app, "business-surface");
    type_keys(&mut app, "o");
    assert!(!main_text(&mut app).contains("get_decision 500"));
    type_keys(&mut app, "o");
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
    let screen = render(&mut app, 200, 40);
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
    let screen = render(&mut app, 200, 40);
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
    let screen = render(&mut app, 200, 40);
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
fn capital_x_closes_and_capital_o_reopens_the_selected_effort_and_the_footer_says_so() {
    let mut app = app_with(efforts_world());
    press(&mut app, "lj");
    select(&mut app, "business-surface");
    assert_eq!(
        press(&mut app, "X"),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::Status(EffortStatus::Closed)],
        })]
    );
    assert_eq!(
        press(&mut app, "O"),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::Status(EffortStatus::Open)],
        })]
    );
    let screen = render(&mut app, 200, 40);
    assert!(screen.contains("X O"), "{screen}");
    // Unsorted cannot be closed: no command.
    select(&mut app, UNSORTED_EFFORT_NAME);
    assert!(press(&mut app, "X").is_empty());
}

#[test]
fn m_on_a_task_opens_effort_picker_and_emits_task_move() {
    let mut app = app_with(efforts_world());
    press(&mut app, "lj");
    select(&mut app, "business surface");
    type_keys(&mut app, "m");
    let screen = render(&mut app, 200, 40);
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
    let screen = render(&mut app, 200, 40);
    for old_bucket in ["Now (", "Next (", "Later (", "Done ("] {
        assert!(!screen.contains(old_bucket), "{screen}");
    }
    assert!(screen.contains("● "), "{screen}");
}

// --- Stage 2: EffortDetailBuffer ---

/// Efforts world enriched with criterion evidence and a populated "Where was I" card.
fn effort_detail_world() -> Snapshot {
    let mut snap = efforts_world();
    let business = snap
        .efforts
        .iter_mut()
        .find(|e| e.id == BUSINESS)
        .expect("business effort");
    business.where_was_i = WhereWasI {
        last_done: "Merged route tests in PR #41".into(),
        waits_on_you: "Approve OpenAPI spec criterion".into(),
        next_step: "Fix get_decision 500 on empty payload".into(),
    };
    business.criteria[1].evidence = Some("PR #42 · schema diff green".into());
    snap
}

#[test]
fn enter_on_effort_in_efforts_tree_opens_detail_and_esc_returns() {
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 50);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("effort · business-surface"), "{screen}");
    assert!(screen.contains("Where was I"), "{screen}");
    assert!(screen.contains("Merged route tests in PR #41"), "{screen}");
    assert!(
        screen.contains("Approve OpenAPI spec criterion"),
        "{screen}"
    );
    assert!(screen.contains("Acceptance criteria"), "{screen}");
    assert!(screen.contains("PR #42 · schema diff green"), "{screen}");
    assert!(screen.contains("Effort lead"), "{screen}");
    assert!(screen.contains("⚑ no criterion"), "{screen}");

    // Esc returns to EffortsTreeBuffer.
    app.on_key(esc(), 60);
    assert!(render(&mut app, 140, 40).contains("efforts · business"));
}

#[test]
fn enter_on_effort_in_sidebar_opens_detail_and_esc_returns_to_conversation() {
    let mut app = app_with(effort_detail_world());
    press(&mut app, "lj");
    select(&mut app, "eval-keys");
    app.on_key(enter(), 50);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("effort · eval-keys"), "{screen}");
    assert!(
        screen.contains("Which key flow lets evals run without a real key?"),
        "{screen}"
    );
    // Esc returns to Conversation without rendering an effort strip above it.
    app.on_key(esc(), 60);
    assert_eq!(app.focused_effort(), Some(EVAL_KEYS));
    let back = render(&mut app, 140, 40);
    assert!(!back.contains("effort · eval-keys"), "{back}");
    assert!(!back.contains("eval-keys (research)"), "{back}");
}

#[test]
fn effort_detail_criteria_actions_and_edit_goal_emit_commands() {
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 50);
    let _ = render(&mut app, 140, 40);
    app.take_commands();

    // First criterion (#1) is Met: y reports a note and sends nothing.
    type_keys(&mut app, "y");
    assert!(app.take_commands().is_empty());
    assert_eq!(app.note(), Some("criterion is already met"));

    // Move down to criterion #2 (Claimed): y emits ApproveCriterion.
    type_keys(&mut app, "j");
    type_keys(&mut app, "y");
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::ApproveCriterion {
            id: CriterionId(2),
        })]
    );

    // r on criterion #2 prompts for optional reason and emits ReturnCriterion.
    type_keys(&mut app, "r");
    type_keys(&mut app, "missing edge cases");
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::ReturnCriterion {
            id: CriterionId(2),
            reason: Some("missing edge cases".into()),
        })]
    );

    // Move down to criterion #3 (Open): Enter also approves it.
    type_keys(&mut app, "j");
    app.on_key(enter(), 110);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::ApproveCriterion {
            id: CriterionId(3),
        })]
    );

    // c prompts for new criterion text and emits AddCriterion.
    type_keys(&mut app, "c");
    type_keys(&mut app, "Audit log entries recorded");
    app.on_key(enter(), 120);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::AddCriterion {
            effort: BUSINESS,
            text: "Audit log entries recorded".into(),
        })]
    );

    // e opens goal prompt prefilled with existing goal; append and submit.
    type_keys(&mut app, "e");
    type_keys(&mut app, " end-to-end");
    app.on_key(enter(), 130);
    assert_eq!(
        app.take_commands(),
        vec![Command::Effort(EffortCommand::Update {
            id: BUSINESS,
            patch: vec![EffortChange::QuestionOrGoal(
                "Businesses manage their own decisions end-to-end".into(),
            )],
        })]
    );
}

#[test]
fn effort_detail_enter_on_task_opens_task_detail_and_esc_returns_to_effort_detail() {
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 50);
    let _ = render(&mut app, 140, 40);

    // 3 criteria (indices 0, 1, 2), then tasks (index 3 is first task).
    type_keys(&mut app, "jjj");
    app.on_key(enter(), 60);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("task · #"), "{screen}");
    assert!(!screen.contains("effort · business-surface"), "{screen}");

    // First Esc returns cleanly to EffortDetailBuffer.
    app.on_key(esc(), 70);
    let back = render(&mut app, 140, 40);
    assert!(back.contains("effort · business-surface"), "{back}");

    // Second Esc returns to EffortsTreeBuffer.
    app.on_key(esc(), 80);
    assert!(render(&mut app, 140, 40).contains("efforts · business"));
}

#[test]
fn conversation_never_draws_effort_strip_on_focus_switch_and_strip_command_is_gone() {
    let mut app = app_with(effort_detail_world());
    let initial = render(&mut app, 140, 40);
    assert!(!initial.contains("business-surface (feature)"), "{initial}");
    assert!(!initial.contains("[criteria 1/3]"), "{initial}");
    assert!(
        !initial.contains("waits on you: Approve OpenAPI spec criterion"),
        "{initial}"
    );

    // Switching focused effort updates focused_effort without drawing any strip above the chat.
    type_keys(&mut app, ":effort focus eval-keys");
    app.on_key(enter(), 100);
    assert_eq!(app.focused_effort(), Some(EVAL_KEYS));
    let switched = render(&mut app, 140, 40);
    assert!(!switched.contains("eval-keys (research)"), "{switched}");
    assert!(!switched.contains("[criteria "), "{switched}");

    // `:effort strip` is no longer a known command or in the command palette list.
    assert!(dovetail_tui::keymap::command::parse("effort strip").is_err());
    assert!(
        dovetail_tui::keymap::command::unique_commands()
            .iter()
            .all(|c| c.name != "effort strip")
    );
}

#[test]
fn efforts_tree_renders_goal_criteria_and_waits_on_you_and_truncates_when_narrow() {
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");

    let screen = main_text(&mut app);
    let effort_line = line_with(&screen, "business-surface");
    assert!(effort_line.contains("Businesses manage"), "{effort_line}");
    assert!(effort_line.contains("criteria 1/3 met"), "{effort_line}");
    assert!(
        screen.contains("waits on you: Approve OpenAPI spec criterion"),
        "{screen}"
    );
    // The waits-on-you sub-line sits between the effort row and its first task.
    let effort_pos = screen.find("business-surface").expect("effort row");
    let waits_pos = screen
        .find("waits on you: Approve OpenAPI spec criterion")
        .expect("waits sub-line");
    let task_pos = screen.find("get_decision 500").expect("first task row");
    assert!(effort_pos < waits_pos && waits_pos < task_pos, "{screen}");
    // An effort with an empty waits_on_you renders no waits sub-line.
    assert_eq!(screen.matches("waits on you:").count(), 1, "{screen}");

    // Navigation (`j`, `l`, `h`) skips the non-selectable waits-on-you sub-line.
    to_row(&mut app, "business-surface");
    type_keys(&mut app, "l");
    assert!(
        cursor_row(&mut app).contains("get_decision 500"),
        "l on open effort should jump past waits-on-you to first task: {}",
        cursor_row(&mut app)
    );
    type_keys(&mut app, "h");
    assert!(
        cursor_row(&mut app).contains("get_decision 500"),
        "first h folds task"
    );
    type_keys(&mut app, "h");
    assert!(
        cursor_row(&mut app).contains("business-surface"),
        "second h should jump past waits-on-you to parent effort: {}",
        cursor_row(&mut app)
    );
    // Folding the effort hides the waits-on-you sub-line; unfolding restores it.
    type_keys(&mut app, "h");
    assert!(!main_text(&mut app).contains("waits on you:"));
    type_keys(&mut app, "l");
    assert!(main_text(&mut app).contains("waits on you: Approve OpenAPI spec criterion"));

    // A long waits-on-you text truncates cleanly to the pane width with `…`.
    let mut snap = effort_detail_world();
    snap.efforts
        .iter_mut()
        .find(|e| e.id == BUSINESS)
        .expect("business")
        .where_was_i
        .waits_on_you =
        "Approve the full OpenAPI v2 specification and sign off on every error code".into();
    let mut narrow_app = app_with(snap);
    leader(&mut narrow_app, "e");
    let narrow = render(&mut narrow_app, 80, 34);
    let waits_line = line_with(&narrow, "waits on you:");
    assert!(waits_line.contains('…'), "{waits_line}");
}

#[test]
fn mock_core_effort_detail_flow() {
    let core = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
    let mut app = app_with(core.state().clone());
    leader(&mut app, "e");
    app.on_key(enter(), 50);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("effort · "), "{screen}");
    assert!(screen.contains("Acceptance criteria"), "{screen}");
    app.on_key(esc(), 60);
    app.on_key(esc(), 70);
    let back = render(&mut app, 140, 40);
    assert!(!back.contains("effort · "), "{back}");
}

#[test]
fn snapshot_effort_detail() {
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 50);
    insta::assert_snapshot!(render(&mut app, 140, 40));
}

// --- Stage 3: Opt-in effort lead sessions ---

#[test]
fn effort_lead_renders_under_its_effort_in_sidebar_and_efforts_tree_and_enter_opens_it() {
    let mut snap = efforts_world();
    let mut lead = agent(
        "effort-business-surface",
        AgentKind::EffortLead,
        AgentStatus::Idle,
        None,
    );
    lead.effort_id = Some(BUSINESS);
    snap.agents.push(lead);
    let mut app = app_with(snap);

    // Sidebar: effort lead appears under business-surface (not pinned at top above it).
    let side = render(&mut app, 200, 40);
    let effort_pos = side.find("business-surface").expect("effort row");
    let lead_pos = side
        .find("effort-business-surface")
        .expect("effort lead row");
    let task_pos = side.find("get_decision 500").expect("first task row");
    assert!(
        effort_pos < lead_pos && lead_pos < task_pos,
        "effort lead should appear right under its effort and before its tasks:\n{side}"
    );

    // Full-width <leader>e efforts tree: effort lead also renders directly under its effort.
    leader(&mut app, "e");
    let main = main_text(&mut app);
    let m_effort = main.find("business-surface").expect("effort row");
    let m_lead = main
        .find("effort-business-surface")
        .expect("effort lead row");
    let m_task = main.find("get_decision 500").expect("first task row");
    assert!(
        m_effort < m_lead && m_lead < m_task,
        "effort lead should appear right under its effort in <leader>e:\n{main}"
    );

    // Enter on the effort lead row opens its conversation.
    to_row(&mut app, "effort-business-surface");
    app.on_key(enter(), 100);
    assert_eq!(
        app.open_agent().map(|a| a.0.as_str()),
        Some("effort-business-surface")
    );
    assert_eq!(app.focus(), RegionId::Main);
}

#[test]
fn l_and_effort_chat_emit_start_effort_lead_and_dd_closes_effort_lead() {
    let mut snap = efforts_world();
    let mut app = app_with(snap.clone());

    // Focus sidebar tree, select business-surface, press L -> StartEffortLead.
    press(&mut app, "lj");
    select(&mut app, "business-surface");
    assert_eq!(
        press(&mut app, "L"),
        vec![Command::Agent(AgentCommand::StartEffortLead {
            effort: BUSINESS,
            brief: None,
        })]
    );

    // `:effort chat` with a brief emits StartEffortLead with brief.
    type_keys(&mut app, ":effort chat check API routes");
    app.on_key(enter(), 200);
    assert_eq!(
        app.take_commands(),
        vec![Command::Agent(AgentCommand::StartEffortLead {
            effort: BUSINESS,
            brief: Some("check API routes".into()),
        })]
    );

    // On Unsorted, L is refused (no command emitted).
    select(&mut app, UNSORTED_EFFORT_NAME);
    assert!(press(&mut app, "L").is_empty());

    // With an active effort lead, `dd` on its row emits CloseSlice.
    let mut lead = agent(
        "effort-business-surface",
        AgentKind::EffortLead,
        AgentStatus::Idle,
        None,
    );
    lead.effort_id = Some(BUSINESS);
    snap.agents.push(lead);
    let mut app = app_with(snap);
    press(&mut app, "lj");
    select(&mut app, "effort-business-surface");
    assert_eq!(
        press(&mut app, "dd"),
        vec![Command::Agent(AgentCommand::CloseSlice {
            agent: agent_id("effort-business-surface"),
        })]
    );
}

#[test]
fn folded_effort_in_sidebar_shows_indicator_when_lead_is_working_or_needs_you() {
    let mut snap = efforts_world();
    let mut lead = agent(
        "effort-eval-keys",
        AgentKind::EffortLead,
        AgentStatus::Working,
        None,
    );
    lead.effort_id = Some(EVAL_KEYS);
    snap.agents.push(lead);
    let mut app = app_with(snap);

    // eval-keys is folded by default (business-surface is focused); shows working glyph `◐`.
    let screen = render(&mut app, 200, 40);
    let line = line_with(&screen, "eval-keys");
    assert!(
        line.contains("◐"),
        "expected working indicator on folded effort row: {line}"
    );
}

#[test]
fn effort_detail_shows_active_lead_enter_opens_it_and_l_starts_one() {
    // Without an active lead: shows hint and L emits StartEffortLead.
    let mut app = app_with(effort_detail_world());
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 50);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("L to start"), "{screen}");
    assert_eq!(
        press(&mut app, "L"),
        vec![Command::Agent(AgentCommand::StartEffortLead {
            effort: BUSINESS,
            brief: None,
        })]
    );

    // With an active effort lead: EffortDetail renders it and Enter opens its conversation.
    let mut snap = effort_detail_world();
    let mut lead = agent(
        "effort-business-surface",
        AgentKind::EffortLead,
        AgentStatus::Working,
        None,
    );
    lead.effort_id = Some(BUSINESS);
    snap.agents.push(lead);
    let mut app = app_with(snap);
    leader(&mut app, "e");
    to_row(&mut app, "business-surface");
    app.on_key(enter(), 60);
    let screen = render(&mut app, 140, 40);
    assert!(screen.contains("effort-business-surface"), "{screen}");
    // 3 criteria (indices 0, 1, 2), then the active effort lead (index 3).
    type_keys(&mut app, "jjj");
    app.on_key(enter(), 70);
    assert_eq!(
        app.open_agent().map(|a| a.0.as_str()),
        Some("effort-business-surface")
    );
}
