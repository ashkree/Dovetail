//! The side panel (task #69): one list in four sections (Needs you, Running now, Queued, Idle),
//! one cursor through it, Tab between sections and Enter doing what each row's kind means.

mod support;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use dovetail_api::area::AreaCommand;
use dovetail_api::{
    Command, Snapshot,
    activity::inbox::{InboxId, InboxItem, InboxKind},
    agents::agent::{AgentKind, AgentStatus},
    tracking::effort::{
        Criterion, CriterionId, CriterionState, Effort, EffortId, EffortKind, EffortStatus,
        WhereWasI,
    },
    tracking::task::{Bucket, TaskId, TaskStatus},
};
use dovetail_tui::{App, Mode, layout::region::RegionId};
use support::*;

const EVAL_KEYS: EffortId = EffortId(3);

/// The b.png world plus what the other sections need: two coordinator helpers, a Now task
/// nobody started, an idle effort with criteria, and a titled item.
fn panel_world() -> Snapshot {
    let mut snap = world();
    for (id, name) in [("help-1", "scan docs"), ("help-2", "grep callers")] {
        let mut helper = agent(
            id,
            AgentKind::Subagent { background: true },
            AgentStatus::Working,
            None,
        );
        helper.name = name.into();
        helper.parent = Some(agent_id("coordinator"));
        snap.agents.push(helper);
    }
    for a in &mut snap.agents {
        if a.name == "slice-4" {
            a.model = Some("claude-opus-5-5".into());
        }
    }
    let mut wire = snap.tasks[0].clone();
    wire.id = TaskId(6);
    wire.title = "wire the CLI".into();
    wire.status = TaskStatus::Todo;
    wire.bucket = Some(Bucket::Now);
    wire.pr = None;
    snap.tasks.push(wire);
    snap.efforts.push(Effort {
        build: None,
        id: EVAL_KEYS,
        name: "eval-keys".into(),
        kind: EffortKind::Research,
        question_or_goal: "Which key flow lets evals run without a real key?".into(),
        status: EffortStatus::Open,
        where_was_i: WhereWasI::default(),
        criteria: [CriterionState::Met, CriterionState::Open]
            .into_iter()
            .enumerate()
            .map(|(i, state)| Criterion {
                claim_title: None,
                claimed_ms: None,
                id: CriterionId(30 + i as i64),
                effort: EVAL_KEYS,
                text: format!("criterion {i}"),
                state,
                evidence: None,
            })
            .collect(),
    });
    snap.inbox.push(InboxItem {
        options: Vec::new(),
        round: None,
        title: Some("Merge the auth refactor?".into()),
        id: InboxId(9),
        agent: agent_id("slice-7"),
        at_ms: NOW_MS + 1,
        kind: InboxKind::Question {
            text: "The auth refactor is green. Shall I merge it into main now?".into(),
        },
    });
    snap
}

fn tab(app: &mut App, back: bool) {
    let key = if back {
        KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)
    } else {
        KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
    };
    app.on_key(key, 0);
}

/// The side panel's column of the screen, one string per line.
fn panel(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let screen = render(app, width, height);
    let col = screen
        .lines()
        .find_map(|l| l.find("┌ overview").map(|b| l[..b].chars().count()))
        .expect("the panel");
    screen
        .lines()
        .skip_while(|l| !l.contains("┌ overview"))
        .map(|l| l.chars().skip(col).collect())
        .collect()
}

fn line<'a>(lines: &'a [String], needle: &str) -> &'a str {
    lines
        .iter()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?}:\n{}", lines.join("\n")))
}

fn position(lines: &[String], needle: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?}:\n{}", lines.join("\n")))
}

// --- sections ---

#[test]
fn rows_sit_in_needs_you_running_queued_and_idle_in_that_order() {
    let mut app = app_with(panel_world());
    let lines = panel(&mut app, 140, 50);
    let order = [
        "Needs you 4",
        "Merge the auth refactor?",
        "Running now 3",
        "coordinator: 2 helpers running",
        "▾ business-surface",
        "#1 business surface",
        "Queued 1",
        "#6 wire the CLI",
        "Idle 2",
        "eval-keys",
        "unsorted · 1 open task",
    ];
    let at: Vec<usize> = order.iter().map(|n| position(&lines, n)).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{}", lines.join("\n"));
    assert!(line(&lines, "eval-keys").contains("1/2"));
    // The coordinator's helpers are one row; their names stay out of the panel.
    assert!(!lines.iter().any(|l| l.contains("scan docs")));
    insta::assert_snapshot!(lines.join("\n"));
}

#[test]
fn finished_and_archived_work_leaves_the_panel() {
    let mut snap = panel_world();
    snap.efforts[2].status = EffortStatus::Closed;
    for t in &mut snap.tasks {
        if t.id == TaskId(6) {
            t.status = TaskStatus::Done;
        }
    }
    let mut app = app_with(snap);
    let lines = panel(&mut app, 140, 50).join("\n");
    assert!(!lines.contains("eval-keys"), "{lines}");
    assert!(!lines.contains("wire the CLI"), "{lines}");
    assert!(!lines.contains("release notes"), "{lines}");
}

// --- titles ---

#[test]
fn a_titled_item_shows_its_title_and_an_untitled_one_its_first_sentence() {
    let mut app = app_with(panel_world());
    let lines = panel(&mut app, 140, 50);
    let titled = position(&lines, "Merge the auth refactor?");
    assert!(
        lines[titled + 1].contains("question · slice-7"),
        "{}",
        lines[titled + 1]
    );
    assert!(!lines.iter().any(|l| l.contains("Shall I merge")));
    assert!(line(&lines, "Which route prefix should the handler use?").contains('?'));
}

#[test]
fn a_long_title_takes_two_lines_and_is_cut_only_past_them() {
    let mut snap = panel_world();
    snap.inbox.last_mut().expect("item").title = Some(
        "Merge the auth refactor into main once the login, logout and session refresh \
         routes pass against the staging gateway and the docs say so"
            .into(),
    );
    let mut app = app_with(snap);
    let lines = panel(&mut app, 140, 50);
    let first = position(&lines, "Merge the auth refactor");
    assert!(!lines[first].contains('…'), "{}", lines[first]);
    assert!(
        lines[first + 1].trim_end_matches([' ', '│']).ends_with('…'),
        "{}",
        lines[first + 1]
    );
    assert!(
        lines[first + 2].contains("question · slice-7"),
        "{}",
        lines[first + 2]
    );
}

// --- narrow ---

#[test]
fn narrow_panels_drop_the_model_first_then_the_elapsed_time() {
    let row = |width| {
        let mut app = app_with(panel_world());
        line(&panel(&mut app, width, 50), "#1 business surface").to_owned()
    };
    let wide = row(140);
    assert!(wide.contains("opus") && wide.contains("0s"), "{wide}");
    let middle = row(84);
    assert!(
        !middle.contains("opus") && middle.contains("0s"),
        "{middle}"
    );
    let narrow = row(64);
    assert!(
        !narrow.contains("opus") && !narrow.contains("0s"),
        "{narrow}"
    );
}

// --- navigation ---

#[test]
fn tab_jumps_to_the_next_section_and_shift_tab_back_around_the_ends() {
    let mut app = app_with(panel_world());
    press(&mut app, " n");
    assert_eq!(app.focus(), RegionId::SideTop);
    assert!(row_text(&mut app).contains("Merge the auth refactor?"));
    tab(&mut app, false);
    assert!(
        row_text(&mut app).contains("helpers running"),
        "{}",
        row_text(&mut app)
    );
    tab(&mut app, false);
    assert!(
        row_text(&mut app).contains("wire the CLI"),
        "{}",
        row_text(&mut app)
    );
    tab(&mut app, false);
    assert!(
        row_text(&mut app).contains("eval-keys"),
        "{}",
        row_text(&mut app)
    );
    tab(&mut app, false);
    assert!(
        row_text(&mut app).contains("Merge the auth refactor?"),
        "wraps to the top"
    );
    tab(&mut app, true);
    assert!(row_text(&mut app).contains("eval-keys"), "and back around");
    tab(&mut app, true);
    assert!(
        row_text(&mut app).contains("wire the CLI"),
        "{}",
        row_text(&mut app)
    );
}

#[test]
fn enter_on_an_item_opens_its_detail_and_y_answers_it() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "Bash");
    app.on_key(enter(), 0);
    assert_eq!(app.focus(), RegionId::Main);
    assert!(render(&mut app, 140, 40).contains("FS_EVAL_VIRTUAL_KEY"));
    assert_eq!(
        press(&mut app, "y"),
        vec![Command::Inbox(
            dovetail_api::activity::inbox::InboxCommand::AnswerPermission {
                item: InboxId(1),
                answer: dovetail_api::activity::inbox::PermissionAnswer::Allow,
            }
        )]
    );
}

#[test]
fn enter_on_a_running_agent_switches_the_main_pane_to_its_chat() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "#1 business surface");
    app.on_key(enter(), 0);
    assert_eq!(app.open_agent().map(|a| a.0.as_str()), Some("slice-4"));
    assert_eq!(app.focus(), RegionId::Main);
}

#[test]
fn enter_on_the_helpers_row_opens_the_coordinator() {
    let mut app = app_with(panel_world());
    press(&mut app, " c");
    select_panel(&mut app, "#1 business surface");
    app.on_key(enter(), 0);
    select_panel(&mut app, "helpers running");
    app.on_key(enter(), 1);
    assert_eq!(app.open_agent().map(|a| a.0.as_str()), Some("coordinator"));
}

#[test]
fn enter_folds_an_effort_and_o_opens_its_view() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "business-surface");
    app.on_key(enter(), 0);
    let folded = panel(&mut app, 140, 50);
    assert!(line(&folded, "business-surface").contains('▸'));
    assert!(!folded.iter().any(|l| l.contains("#1 business surface")));
    assert!(
        line(&folded, "Running now").contains('3'),
        "the count stays"
    );
    app.on_key(enter(), 1);
    assert!(
        panel(&mut app, 140, 50)
            .iter()
            .any(|l| l.contains("#1 business surface"))
    );
    press(&mut app, "o");
    assert!(render(&mut app, 140, 40).contains("effort · business-surface"));
}

#[test]
fn enter_on_a_queued_task_shows_it_and_s_starts_a_helper_on_it() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "#6 wire the CLI");
    app.on_key(enter(), 0);
    assert!(render(&mut app, 140, 40).contains("task · #6"));
    select_panel(&mut app, "#6 wire the CLI");
    press(&mut app, "s");
    assert_eq!(
        app.mode(),
        Mode::Insert,
        "s asks for the work's name, then its brief"
    );
    type_keys(&mut app, "cli");
    app.on_key(enter(), 1);
    type_keys(&mut app, "wire it");
    app.on_key(enter(), 2);
    let commands = app.take_commands();
    assert!(
        matches!(
            commands.as_slice(),
            [Command::Area(AreaCommand::StartHelper {
                task: Some(TaskId(6)),
                ..
            })]
        ),
        "{commands:?}"
    );
}

#[test]
fn a_task_whose_helper_waits_for_its_turn_is_not_queued_for_a_start() {
    use dovetail_api::area::{Area, AreaId, Job, JobId, JobState};
    let mut snap = panel_world();
    let mut app = app_with(snap.clone());
    assert!(render(&mut app, 120, 40).contains("#6 wire the CLI"));
    snap.areas.push(Area {
        id: AreaId(1),
        name: "Helper 1".into(),
        paths: Vec::new(),
        notes: String::new(),
        colour: 0,
        last_on_ms: None,
        helper: true,
        jobs: vec![Job {
            id: JobId(1),
            area: AreaId(1),
            task: TaskId(6),
            build: None,
            brief: String::new(),
            state: JobState::Queued,
            stages: Vec::new(),
            stage: None,
            branch: None,
            summary: String::new(),
            passed: Vec::new(),
            created_ms: 0,
            finished_ms: None,
        }],
    });
    let mut app = app_with(snap);
    assert!(!render(&mut app, 120, 40).contains("#6 wire the CLI"));
}

#[test]
fn s_on_a_running_row_explains_itself() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "#1 business surface");
    assert!(press(&mut app, "s").is_empty());
    assert!(app.note().is_some_and(|n| n.contains("queued task")));
}

#[test]
fn enter_on_an_idle_effort_opens_it() {
    let mut app = app_with(panel_world());
    select_panel(&mut app, "eval-keys");
    app.on_key(enter(), 0);
    assert!(render(&mut app, 140, 40).contains("effort · eval-keys"));
}
