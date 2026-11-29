//! The efforts tree (ADR 0032 §3): the project's efforts, each with its tasks and their agents,
//! across the main region's full width. It replaces the v1 board. Rows, cursor, folds and the
//! agent lines are the side column's tree's ([`TreeView`]); what is new is the effort level and
//! the wider task and agent rows.

use std::collections::HashSet;

use dovetail_api::{
    Snapshot,
    agents::agent::{AgentId, AgentKind, AgentStatus},
    research::ResearchSummary,
    tracking::effort::{
        CriterionState, Effort, EffortId, EffortKind, EffortStatus, UNSORTED_EFFORT,
        UNSORTED_EFFORT_NAME,
    },
    tracking::task::{Task, TaskId, TaskStatus},
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::text::Span;
use ratatui::widgets::Paragraph;

use super::super::{Buffer, Effect, ViewCx, footer, pane, title};
use super::task_research;
use super::tree::{
    Detail, Row, RowKey, TreeView, agents_waiting, p_label, task_glyph, task_sessions, task_title,
};
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::theme::Theme;

/// Tasks sit one level in from their effort, so each level has its own column (the side
/// column's tree draws its bucket headers and tasks at one indent).
const TASK_DEPTH: usize = 2;

/// Cells the task status word takes, so titles line up: the longest word, `in progress`.
const STATUS_WIDTH: usize = 11;

/// The efforts tree buffer.
#[derive(Default)]
pub struct EffortsTreeBuffer {
    view: TreeView,
}

/// One effort with the tasks that show under it.
struct EffortGroup<'a> {
    id: EffortId,
    /// `None` for Unsorted when the snapshot does not list it.
    effort: Option<&'a Effort>,
    tasks: Vec<&'a Task>,
}

impl EffortGroup<'_> {
    fn closed(&self) -> bool {
        self.effort
            .is_some_and(|e| e.status == EffortStatus::Closed)
    }
}

impl EffortsTreeBuffer {
    /// Whether the last draw put a spinner on screen, so the UI must keep animating.
    pub fn shows_working(&self) -> bool {
        self.view.shows_working()
    }

    /// Forgets the spinner; the next draw says again.
    pub fn clear_working(&mut self) {
        self.view.clear_working();
    }

    /// The task the cursor is on or under.
    pub fn selected_task(&self, cx: &ViewCx) -> Option<TaskId> {
        self.view.selected_task(&self.rows(cx), cx.snap)
    }

    /// The agent under the cursor: an agent row, or a to-do item's creator.
    pub fn selected_agent(&self, cx: &ViewCx) -> Option<AgentId> {
        self.view.selected_agent(&self.rows(cx))
    }

    fn rows(&self, cx: &ViewCx) -> Vec<Row> {
        let snap = cx.snap;
        let waiting = agents_waiting(snap);
        let mut rows = Vec::new();
        for (n, group) in effort_groups(snap).iter().enumerate() {
            // A blank row between efforts, so each one reads as a block.
            if n > 0 {
                rows.push(Row::plain(RowKey::Gap(group.id), 0, vec![]));
            }
            let key = RowKey::Effort(group.id);
            let open = self.view.is_expanded(&key, !group.closed());
            rows.push(effort_row(cx, group, open));
            if !open {
                continue;
            }
            for task in &group.tasks {
                self.task_rows(cx, group, task, &waiting, &mut rows);
            }
        }
        rows
    }

    fn task_rows(
        &self,
        cx: &ViewCx,
        group: &EffortGroup,
        task: &Task,
        waiting: &HashSet<TaskId>,
        rows: &mut Vec<Row>,
    ) {
        let (snap, theme) = (cx.snap, cx.theme);
        let key = RowKey::Task(task.id);
        let open = self.view.is_expanded(&key, true);
        let done = task.status == TaskStatus::Done;
        let needs_you = !done && waiting.contains(&task.id);
        let (glyph, color) = task_glyph(task, needs_you, theme);
        let mut left = vec![
            Span::styled(glyph, theme.fg(color)),
            Span::raw(" "),
            Span::styled(
                format!("{:<STATUS_WIDTH$}", status_word(task.status)),
                theme.fg(status_color(task.status, theme)),
            ),
            Span::styled(format!("  #{} ", task.id.0), theme.dim()),
            task_title(task, theme),
        ];
        if let Some(p) = task.p_level {
            left.push(Span::styled(format!(" {}", p_label(p)), theme.dim()));
        }
        let drift = task.criterion.is_none()
            && group.id != UNSORTED_EFFORT
            && group.effort.is_some_and(|e| !e.criteria.is_empty());
        let research = snap.research.iter().find(|r| r.task == task.id);
        // Agents of a done task are done too; its row does not fold over them.
        let sessions = if done {
            Vec::new()
        } else {
            task_sessions(snap, task.id)
        };
        rows.push(Row {
            fold: (!sessions.is_empty()).then_some(open),
            right: task_markers(task, needs_you, drift, research, theme),
            ..Row::plain(key, TASK_DEPTH, left)
        });
        if open {
            for agent in sessions {
                self.view
                    .agent_rows(cx, agent, TASK_DEPTH + 1, Detail::Wide, rows);
            }
        }
    }

    /// `h`: folds the node under the cursor, or moves to its parent when it is folded or a leaf.
    /// Returns whether there was anything to do.
    fn collapse(&mut self, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = self.rows(cx);
        let Some(i) = self.view.resolve(&rows) else {
            return false;
        };
        if rows[i].fold == Some(true) {
            self.view.set_fold(&rows, i, false);
            return true;
        }
        let depth = rows[i].depth;
        match rows[..i].iter().rposition(|r| r.depth < depth) {
            Some(parent) => {
                self.view.select(&rows, parent, cx, effects);
                true
            }
            None => false,
        }
    }

    /// `l`: unfolds the node under the cursor, or steps onto its first child when it is
    /// unfolded. Returns `false` on a leaf, where `l` keeps its usual meaning.
    fn expand(&mut self, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = self.rows(cx);
        let Some(i) = self.view.resolve(&rows) else {
            return false;
        };
        match rows[i].fold {
            Some(false) => {
                self.view.set_fold(&rows, i, true);
                true
            }
            Some(true) if rows.get(i + 1).is_some_and(|r| r.depth > rows[i].depth) => {
                self.view.select(&rows, i + 1, cx, effects);
                true
            }
            _ => false,
        }
    }
}

impl Buffer for EffortsTreeBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Efforts
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let open = cx
            .snap
            .efforts
            .iter()
            .filter(|e| e.id != UNSORTED_EFFORT && e.status == EffortStatus::Open)
            .count();
        let heading = match &cx.snap.project {
            Some(p) => format!("efforts · {} · {open} open", p.name),
            None => format!("efforts · {open} open"),
        };
        let inner = pane(frame, area, title(&heading, focused, theme), focused, theme);
        let rows = self.rows(cx);
        if rows.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled("no efforts or tasks yet", theme.dim())),
                Rect {
                    height: inner.height.min(1),
                    ..inner
                },
            );
        }
        self.view.draw(cx, frame, inner, &rows, focused);
        footer(
            frame,
            inner,
            &[
                "⏎ open · h/l fold · s status · e edit · y copy path · a add · dd archive · Esc back",
                "⏎ open · h/l fold · s status · e edit · y path · a add · dd archive",
                "⏎ open · h/l fold · s a e y dd",
            ],
            theme,
        );
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        match action {
            Action::TreeCollapse => self.collapse(cx, effects),
            Action::TreeExpand => self.expand(cx, effects),
            _ => {
                let rows = self.rows(cx);
                self.view.on_action(&rows, action, cx, effects)
            }
        }
    }

    fn search_rows(&self, cx: &ViewCx) -> Vec<String> {
        TreeView::search_rows(&self.rows(cx))
    }

    fn current_row(&self, cx: &ViewCx) -> usize {
        self.view.resolve(&self.rows(cx)).unwrap_or(0)
    }

    fn goto_row(&mut self, row: usize, cx: &ViewCx, effects: &mut Vec<Effect>) {
        let rows = self.rows(cx);
        self.view.goto_row(&rows, row, cx, effects);
    }
}

/// The efforts in display order: open ones, then closed ones, each in id order, then Unsorted
/// when it holds a task. A task whose effort the snapshot does not list shows under Unsorted, so
/// none is ever hidden. Archived tasks never show.
fn effort_groups(snap: &Snapshot) -> Vec<EffortGroup<'_>> {
    let listed: HashSet<EffortId> = snap.efforts.iter().map(|e| e.id).collect();
    let tasks_of = |id: EffortId| {
        let mut tasks: Vec<&Task> = snap
            .tasks
            .iter()
            .filter(|t| t.status != TaskStatus::Archived)
            .filter(|t| {
                if listed.contains(&t.effort) && t.effort != UNSORTED_EFFORT {
                    t.effort == id
                } else {
                    id == UNSORTED_EFFORT
                }
            })
            .collect();
        tasks.sort_by_key(|t| {
            (
                status_rank(t.status),
                t.p_level.is_none(),
                t.p_level,
                t.order,
                t.id,
            )
        });
        tasks
    };
    let mut efforts: Vec<&Effort> = snap
        .efforts
        .iter()
        .filter(|e| e.id != UNSORTED_EFFORT)
        .collect();
    efforts.sort_by_key(|e| (e.status == EffortStatus::Closed, e.id));
    let mut groups: Vec<EffortGroup> = efforts
        .into_iter()
        .map(|e| EffortGroup {
            id: e.id,
            effort: Some(e),
            tasks: tasks_of(e.id),
        })
        .collect();
    let unsorted = tasks_of(UNSORTED_EFFORT);
    if !unsorted.is_empty() {
        groups.push(EffortGroup {
            id: UNSORTED_EFFORT,
            effort: snap.efforts.iter().find(|e| e.id == UNSORTED_EFFORT),
            tasks: unsorted,
        });
    }
    groups
}

/// Work under way first, then what waits, then what is finished.
fn status_rank(status: TaskStatus) -> u8 {
    match status {
        TaskStatus::Review => 0,
        TaskStatus::InProgress => 1,
        TaskStatus::Todo => 2,
        TaskStatus::Done => 3,
        TaskStatus::Archived => 4,
    }
}

/// An effort's row: name, kind and status, then its goal (dim, the first thing a narrow pane
/// drops), and on the right its criteria met and its running slices.
fn effort_row(cx: &ViewCx, group: &EffortGroup, open: bool) -> Row {
    let theme = cx.theme;
    let closed = group.closed();
    let mut left = Vec::new();
    match group.effort.filter(|_| group.id != UNSORTED_EFFORT) {
        Some(effort) => {
            let name_style = if closed {
                theme.dim().add_modifier(Modifier::BOLD)
            } else {
                theme.accent()
            };
            left.push(Span::styled(effort.name.clone(), name_style));
            left.push(Span::styled(
                format!("  {}", kind_word(effort.kind)),
                theme.fg(theme.italic),
            ));
            let status = if closed { " · closed" } else { " · open" };
            left.push(Span::styled(status, theme.dim()));
        }
        None => left.push(Span::styled(
            UNSORTED_EFFORT_NAME,
            theme.dim().add_modifier(Modifier::BOLD),
        )),
    }
    let goal = group
        .effort
        .map(|e| e.question_or_goal.trim().to_owned())
        .filter(|g| !g.is_empty() && group.id != UNSORTED_EFFORT);
    let running = running_slices(cx.snap, &group.tasks);
    let running_span = (running > 0)
        .then(|| Span::styled(format!(" · {running} running"), theme.fg(theme.working)));
    let right = if group.id == UNSORTED_EFFORT {
        let n = group.tasks.len();
        let count = Span::styled(
            format!("{n} task{}", if n == 1 { "" } else { "s" }),
            theme.dim(),
        );
        vec![
            [Some(count)]
                .into_iter()
                .chain([running_span])
                .flatten()
                .collect(),
        ]
    } else {
        let criteria = group.effort.map_or(&[][..], |e| &e.criteria[..]);
        let met = criteria
            .iter()
            .filter(|c| c.state == CriterionState::Met)
            .count();
        let total = criteria.len();
        let style = if total > 0 && met == total {
            theme.fg(theme.ok)
        } else {
            theme.dim()
        };
        let texts = if total == 0 {
            [
                "no criteria".to_owned(),
                "no criteria".to_owned(),
                String::new(),
            ]
        } else {
            [
                format!("criteria {met}/{total} met"),
                format!("{met}/{total} met"),
                format!("{met}/{total}"),
            ]
        };
        // The running count goes before the shortest criteria count does.
        let shortest = texts[2].clone();
        let mut versions: Vec<Vec<Span<'static>>> = texts
            .into_iter()
            .map(|text| {
                let mut spans = Vec::new();
                if !text.is_empty() {
                    spans.push(Span::styled(text, style));
                }
                spans.extend(running_span.clone());
                spans
            })
            .collect();
        if running_span.is_some() && !shortest.is_empty() {
            versions.push(vec![Span::styled(shortest, style)]);
        }
        versions
    };
    let fold = (!group.tasks.is_empty()).then_some(open);
    Row {
        fold,
        right,
        status: goal,
        ..Row::plain(RowKey::Effort(group.id), 0, left)
    }
}

/// Slices still running on the effort's tasks.
fn running_slices(snap: &Snapshot, tasks: &[&Task]) -> usize {
    let ids: HashSet<TaskId> = tasks.iter().map(|t| t.id).collect();
    snap.agents
        .iter()
        .filter(|a| a.kind == AgentKind::Slice && a.status != AgentStatus::Done)
        .filter(|a| a.task.is_some_and(|t| ids.contains(&t)))
        .count()
}

/// A task row's right side, fullest first: needs you, the drift flag, its research and its PR.
fn task_markers(
    task: &Task,
    needs_you: bool,
    drift: bool,
    research: Option<&ResearchSummary>,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let amber = theme.fg(theme.needs_you);
    // Each marker as (full, short, glyph-only).
    let mut markers: Vec<[Option<Span<'static>>; 3]> = Vec::new();
    if needs_you {
        let full = Span::styled("needs you", amber);
        markers.push([
            Some(full.clone()),
            Some(full),
            Some(Span::styled("⚠", amber)),
        ]);
    }
    if drift {
        let full = Span::styled("⚑ no criterion", amber);
        markers.push([
            Some(full.clone()),
            Some(full),
            Some(Span::styled("⚑", amber)),
        ]);
    }
    if let Some(r) = research {
        markers.push([
            Some(Span::styled(
                format!("research · {}", task_research::counts(r)),
                theme.fg(theme.cite),
            )),
            Some(Span::styled(
                format!(
                    "{} finding{}",
                    r.findings,
                    if r.findings == 1 { "" } else { "s" }
                ),
                theme.fg(theme.cite),
            )),
            None,
        ]);
    }
    if let Some(pr) = task.pr {
        let span = Span::styled(format!("PR #{pr}"), theme.dim());
        markers.push([Some(span.clone()), Some(span), None]);
    }
    if markers.is_empty() {
        return Vec::new();
    }
    (0..3)
        .map(|level| {
            let mut spans = Vec::new();
            for marker in &markers {
                if let Some(span) = &marker[level] {
                    if !spans.is_empty() {
                        spans.push(Span::raw("  "));
                    }
                    spans.push(span.clone());
                }
            }
            spans
        })
        .collect()
}

/// A task status in words, as the efforts tree shows it.
fn status_word(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Todo => "to do",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Review => "review",
        TaskStatus::Done => "done",
        TaskStatus::Archived => "archived",
    }
}

fn status_color(status: TaskStatus, theme: &Theme) -> Color {
    match status {
        TaskStatus::InProgress => theme.working,
        TaskStatus::Review => theme.focus,
        TaskStatus::Done => theme.ok,
        TaskStatus::Todo | TaskStatus::Archived => theme.dim,
    }
}

fn kind_word(kind: EffortKind) -> &'static str {
    match kind {
        EffortKind::Feature => "feature",
        EffortKind::Fix => "fix",
        EffortKind::Cleanup => "cleanup",
        EffortKind::Research => "research",
        EffortKind::Experiment => "experiment",
    }
}
