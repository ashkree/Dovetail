//! One effort in full (ADR 0035): header, goal, "where was I" card, acceptance criteria (with
//! approve / send-back / add actions), effort lead slot, and tasks.

use dovetail_api::{
    Command, Snapshot,
    agents::agent::AgentId,
    tracking::effort::{
        Criterion, CriterionId, CriterionState, EffortCommand, EffortId, EffortStatus,
        UNSORTED_EFFORT, UNSORTED_EFFORT_NAME, WhereWasI,
    },
    tracking::task::{Task, TaskId, TaskStatus},
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::super::{
    Buffer, Effect, InputTarget, ListCursor, ViewCx, body_height, footer, p_label, pane, scroll_to,
    status_glyph, status_label, status_word, title,
};
use super::efforts::{effort_lead, effort_tasks, kind_word, running_slices};
use super::tree::{agents_waiting, task_glyph, task_sessions, task_title};
use crate::fmt;
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::render::reading_column;
use crate::theme::Theme;

/// An interactive row in [`EffortDetailBuffer`]: a criterion, the active effort lead, or a task.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum DetailItem {
    Criterion(CriterionId),
    Lead(AgentId),
    Task(TaskId),
}

/// One interactive row with the line range it occupies in the rendered document.
#[derive(Debug, Clone)]
struct ItemRow {
    item: DetailItem,
    first_line: usize,
    last_line: usize,
}

/// The rendered lines and the interactive rows positioned within them.
struct Built {
    lines: Vec<Line<'static>>,
    items: Vec<ItemRow>,
}

/// Builds the effort detail document for `effort_id` at column `width`.
fn build(snap: &Snapshot, effort_id: EffortId, width: usize, theme: &Theme) -> Built {
    let effort = snap.efforts.iter().find(|e| e.id == effort_id);
    let tasks = effort_tasks(snap, effort_id);
    let waiting = agents_waiting(snap);
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut items: Vec<ItemRow> = Vec::new();
    let label = |text: &str| Line::from(Span::styled(text.to_string(), theme.accent()));
    let blank = Line::default;

    // 1. Header: effort name, kind, status, running slice count.
    let (name, is_closed) = match effort.filter(|_| effort_id != UNSORTED_EFFORT) {
        Some(e) => (e.name.clone(), e.status == EffortStatus::Closed),
        None => (UNSORTED_EFFORT_NAME.to_string(), false),
    };
    let name_style = if is_closed {
        theme.dim().add_modifier(Modifier::BOLD)
    } else {
        theme.body().add_modifier(Modifier::BOLD)
    };
    out.push(Line::from(Span::styled(name, name_style)));

    let running = running_slices(snap, &tasks);
    let mut meta: Vec<Span<'static>> = Vec::new();
    if let Some(e) = effort.filter(|_| effort_id != UNSORTED_EFFORT) {
        meta.push(Span::styled(kind_word(e.kind), theme.fg(theme.italic)));
        meta.push(Span::styled(" · ", theme.dim()));
        let status = if is_closed { "closed" } else { "open" };
        meta.push(Span::styled(status, theme.dim()));
    } else {
        meta.push(Span::styled("open", theme.dim()));
    }
    meta.push(Span::styled(" · ", theme.dim()));
    let slice_style = if running > 0 {
        theme.fg(theme.working)
    } else {
        theme.dim()
    };
    meta.push(Span::styled(
        format!(
            "{running} running slice{}",
            if running == 1 { "" } else { "s" }
        ),
        slice_style,
    ));
    out.push(Line::from(meta));

    // 2. Goal.
    out.push(blank());
    out.push(label("Goal"));
    out.push(blank());
    let goal = effort
        .map(|e| e.question_or_goal.trim())
        .filter(|g| !g.is_empty());
    match goal {
        Some(text) => {
            for line in fmt::wrap(text, width) {
                out.push(Line::from(Span::styled(line, theme.body())));
            }
        }
        None => {
            let placeholder = if effort_id == UNSORTED_EFFORT {
                "(tasks not sorted into an effort yet)"
            } else {
                "(no goal yet · e to edit)"
            };
            out.push(Line::from(Span::styled(placeholder, theme.dim())));
        }
    }

    // 3. "Where was I" card.
    out.push(blank());
    out.push(label("Where was I"));
    out.push(blank());
    let empty_wwi = WhereWasI::default();
    let wwi = effort.map_or(&empty_wwi, |e| &e.where_was_i);
    render_where_was_i(wwi, width, theme, &mut out);

    // 4. Acceptance criteria.
    out.push(blank());
    let criteria: &[Criterion] = effort.map_or(&[], |e| e.criteria.as_slice());
    if criteria.is_empty() {
        out.push(label("Acceptance criteria"));
    } else {
        let met = criteria
            .iter()
            .filter(|c| c.state == CriterionState::Met)
            .count();
        let count_style = if met == criteria.len() {
            theme.fg(theme.ok)
        } else {
            theme.dim()
        };
        out.push(Line::from(vec![
            Span::styled("Acceptance criteria", theme.accent()),
            Span::styled(format!("  {met}/{} met", criteria.len()), count_style),
        ]));
    }
    out.push(blank());
    if criteria.is_empty() {
        let hint = if effort_id == UNSORTED_EFFORT {
            "(Unsorted has no criteria)"
        } else {
            "(none yet · c to add one)"
        };
        out.push(Line::from(Span::styled(hint, theme.dim())));
    } else {
        for c in criteria {
            let first_line = out.len();
            render_criterion(c, width, theme, &mut out);
            let last_line = out.len().saturating_sub(1);
            items.push(ItemRow {
                item: DetailItem::Criterion(c.id),
                first_line,
                last_line,
            });
        }
    }

    // 5. Effort lead slot.
    out.push(blank());
    out.push(label("Effort lead"));
    out.push(blank());
    render_lead_section(snap, effort_id, is_closed, theme, &mut out, &mut items);

    // 6. Tasks.
    out.push(blank());
    out.push(label("Tasks"));
    out.push(blank());
    if tasks.is_empty() {
        out.push(Line::from(Span::styled("(no tasks yet)", theme.dim())));
    } else {
        let has_criteria = effort_id != UNSORTED_EFFORT && !criteria.is_empty();
        for task in &tasks {
            let first_line = out.len();
            let done = task.status == TaskStatus::Done;
            let needs_you = !done && waiting.contains(&task.id);
            let drift = has_criteria && task.criterion.is_none();
            render_task_row(snap, task, needs_you, drift, theme, &mut out);
            let last_line = out.len().saturating_sub(1);
            items.push(ItemRow {
                item: DetailItem::Task(task.id),
                first_line,
                last_line,
            });
        }
    }

    Built { lines: out, items }
}

/// Renders the "Where was I" card as a compact ruled block.
fn render_where_was_i(wwi: &WhereWasI, width: usize, theme: &Theme, out: &mut Vec<Line<'static>>) {
    let rule = "─".repeat(width.max(4));
    out.push(Line::from(Span::styled(rule.clone(), theme.dim())));
    let last_done = wwi.last_done.trim();
    let waits = wwi.waits_on_you.trim();
    let next = wwi.next_step.trim();
    if last_done.is_empty() && waits.is_empty() && next.is_empty() {
        out.push(Line::from(vec![
            Span::styled("│ ", theme.dim()),
            Span::styled("(nothing recorded yet)", theme.dim()),
        ]));
    } else {
        let field_rows: [(&str, &str, bool); 3] = [
            ("last done   ", last_done, false),
            ("waits on you", waits, true),
            ("next step   ", next, false),
        ];
        // "│ " (2) + label (12) + "  " (2) = 16 columns.
        let value_width = width.saturating_sub(16).max(10);
        for (heading, value, highlight) in field_rows {
            let heading_style = if highlight && !value.is_empty() {
                theme.fg(theme.needs_you).add_modifier(Modifier::BOLD)
            } else {
                theme.dim()
            };
            let value_style = if value.is_empty() {
                theme.dim()
            } else if highlight {
                theme.fg(theme.needs_you)
            } else {
                theme.body()
            };
            let text = if value.is_empty() { "—" } else { value };
            for (idx, wrapped) in fmt::wrap(text, value_width).into_iter().enumerate() {
                if idx == 0 {
                    out.push(Line::from(vec![
                        Span::styled("│ ", theme.dim()),
                        Span::styled(heading, heading_style),
                        Span::raw("  "),
                        Span::styled(wrapped, value_style),
                    ]));
                } else {
                    out.push(Line::from(vec![
                        Span::styled("│ ", theme.dim()),
                        Span::raw("              "),
                        Span::styled(wrapped, value_style),
                    ]));
                }
            }
        }
    }
    out.push(Line::from(Span::styled(rule, theme.dim())));
}

/// Renders one acceptance criterion with its state glyph, text, and optional evidence.
fn render_criterion(c: &Criterion, width: usize, theme: &Theme, out: &mut Vec<Line<'static>>) {
    let (glyph, color) = match c.state {
        CriterionState::Open => ("○", theme.dim),
        CriterionState::Claimed => ("⚠", theme.needs_you),
        CriterionState::Met => ("✓", theme.ok),
    };
    let text_style = match c.state {
        CriterionState::Met => theme.dim(),
        CriterionState::Claimed => theme.body().add_modifier(Modifier::BOLD),
        CriterionState::Open => theme.body(),
    };
    let body_width = width.saturating_sub(2).max(10);
    for (idx, wrapped) in fmt::wrap(&c.text, body_width).into_iter().enumerate() {
        if idx == 0 {
            out.push(Line::from(vec![
                Span::styled(glyph, theme.fg(color)),
                Span::raw(" "),
                Span::styled(wrapped, text_style),
            ]));
        } else {
            out.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(wrapped, text_style),
            ]));
        }
    }
    if let Some(evidence) = c
        .evidence
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let ev_style = if c.state == CriterionState::Claimed {
            theme.fg(theme.needs_you)
        } else {
            theme.dim()
        };
        let prefix = "  evidence: ";
        let ev_width = width.saturating_sub(prefix.len()).max(10);
        for (idx, wrapped) in fmt::wrap(evidence, ev_width).into_iter().enumerate() {
            if idx == 0 {
                out.push(Line::from(vec![
                    Span::styled(prefix, ev_style),
                    Span::styled(wrapped, ev_style),
                ]));
            } else {
                out.push(Line::from(vec![
                    Span::raw("            "),
                    Span::styled(wrapped, ev_style),
                ]));
            }
        }
    }
}

/// Renders the effort lead section: the active effort lead (selectable with `Enter` to open its
/// conversation), or a hint to start one with `L`.
fn render_lead_section(
    snap: &Snapshot,
    effort_id: EffortId,
    is_closed: bool,
    theme: &Theme,
    out: &mut Vec<Line<'static>>,
    items: &mut Vec<ItemRow>,
) {
    if let Some(lead) = effort_lead(snap, effort_id) {
        let first_line = out.len();
        let (glyph, color) = status_glyph(lead.status, theme);
        let mut spans = vec![
            Span::styled(glyph, theme.fg(color)),
            Span::raw(" "),
            Span::styled(lead.name.clone(), theme.body().add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", status_word(lead.status)), theme.dim()),
        ];
        if let Some(pct) = lead.context_pct {
            spans.push(Span::styled(format!(" · {pct}%"), theme.dim()));
        }
        let status_line = lead.status_line.trim();
        if !status_line.is_empty() {
            spans.push(Span::styled(format!("  {status_line}"), theme.dim()));
        }
        spans.push(Span::styled("  (⏎ open)", theme.dim()));
        out.push(Line::from(spans));
        let last_line = out.len().saturating_sub(1);
        items.push(ItemRow {
            item: DetailItem::Lead(lead.id.clone()),
            first_line,
            last_line,
        });
        return;
    }
    let text = if effort_id == UNSORTED_EFFORT {
        "(Unsorted has no effort lead)"
    } else if is_closed {
        "(no effort lead active)"
    } else {
        "(no effort lead active · L to start)"
    };
    out.push(Line::from(Span::styled(text, theme.dim())));
}

/// Renders a task row with status, P-level, drift flag, and its running/open agents.
fn render_task_row(
    snap: &Snapshot,
    task: &Task,
    needs_you: bool,
    drift: bool,
    theme: &Theme,
    out: &mut Vec<Line<'static>>,
) {
    let (glyph, color) = task_glyph(task, needs_you, theme);
    let mut spans = vec![
        Span::styled(glyph, theme.fg(color)),
        Span::raw(" "),
        Span::styled(format!("#{} ", task.id.0), theme.dim()),
        task_title(task, theme),
        Span::styled(format!("  {}", status_label(task.status)), theme.dim()),
    ];
    if let Some(p) = task.p_level {
        spans.push(Span::styled(format!(" · {}", p_label(p)), theme.dim()));
    }
    if drift {
        spans.push(Span::styled("  ⚑ no criterion", theme.fg(theme.needs_you)));
    }
    out.push(Line::from(spans));
    if task.status != TaskStatus::Done {
        for agent in task_sessions(snap, task.id) {
            let (ag_glyph, ag_color) = status_glyph(agent.status, theme);
            let mut ag_spans = vec![
                Span::raw("    "),
                Span::styled(ag_glyph, theme.fg(ag_color)),
                Span::raw(" "),
                Span::styled(agent.name.clone(), theme.body()),
                Span::styled(format!("  {}", status_word(agent.status)), theme.dim()),
            ];
            if let Some(wt) = &agent.worktree {
                ag_spans.push(Span::styled(format!("  ⎇ {}", wt.branch), theme.dim()));
            }
            out.push(Line::from(ag_spans));
        }
    }
}

/// The effort detail buffer.
#[derive(Default)]
pub struct EffortDetailBuffer {
    effort: Option<EffortId>,
    cursor: ListCursor<DetailItem>,
    top: usize,
    last_lines: usize,
    last_height: usize,
    /// Interactive items (criteria and tasks) from the last draw.
    items: Vec<ItemRow>,
    /// Scroll to show the selected item at the next draw.
    follow: bool,
}

impl EffortDetailBuffer {
    /// The effort shown.
    pub fn effort(&self) -> Option<EffortId> {
        self.effort
    }

    /// Shows an effort, resetting scroll and selection when switching to a different effort.
    pub fn show(&mut self, effort: EffortId) {
        if self.effort != Some(effort) {
            self.cursor.reset();
            self.top = 0;
            self.items.clear();
            self.follow = false;
        }
        self.effort = Some(effort);
    }

    /// The task currently selected in the tasks section, if any.
    pub fn selected_task(&self, cx: &ViewCx) -> Option<TaskId> {
        let effort_id = self.effort?;
        let built = build(
            cx.snap,
            effort_id,
            usize::from(reading_column::DEFAULT_WIDTH),
            cx.theme,
        );
        let idx = self
            .cursor
            .resolve(&built.items, |row, key| row.item == *key)?;
        match &built.items[idx].item {
            DetailItem::Task(id) => Some(*id),
            DetailItem::Criterion(_) | DetailItem::Lead(_) => None,
        }
    }

    fn selected_item(&self, items: &[ItemRow]) -> Option<DetailItem> {
        self.cursor
            .resolve(items, |row, key| row.item == *key)
            .map(|i| items[i].item.clone())
    }

    fn approve_criterion(&self, snap: &Snapshot, id: CriterionId, effects: &mut Vec<Effect>) {
        let Some(effort_id) = self.effort else {
            return;
        };
        let state = snap
            .efforts
            .iter()
            .find(|e| e.id == effort_id)
            .and_then(|e| e.criteria.iter().find(|c| c.id == id))
            .map(|c| c.state);
        match state {
            Some(CriterionState::Open | CriterionState::Claimed) => {
                effects.push(Effect::Command(Command::Effort(
                    EffortCommand::ApproveCriterion { id },
                )));
            }
            Some(CriterionState::Met) => {
                effects.push(Effect::Note("criterion is already met".into()));
            }
            None => {}
        }
    }
}

impl Buffer for EffortDetailBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::EffortDetail
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let effort_id = self.effort;
        let effort = effort_id.and_then(|id| cx.snap.efforts.iter().find(|e| e.id == id));
        let heading = match (effort_id, effort) {
            (Some(UNSORTED_EFFORT), _) => format!("effort · {UNSORTED_EFFORT_NAME}"),
            (_, Some(e)) => format!("effort · {}", e.name),
            _ => "effort".to_string(),
        };
        let inner = pane(frame, area, title(&heading, focused, theme), focused, theme);
        let Some(effort_id) = effort_id.filter(|id| *id == UNSORTED_EFFORT || effort.is_some())
        else {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "that effort is gone · esc to go back",
                    theme.dim(),
                )),
                inner,
            );
            return;
        };

        let column = reading_column::column(inner, reading_column::DEFAULT_WIDTH);
        let width = usize::from(column.width);
        let built = build(cx.snap, effort_id, width, theme);
        self.items = built.items;
        let selected_idx = self.cursor.sync(
            &self.items,
            |row, key| row.item == *key,
            |row| row.item.clone(),
        );

        let height = body_height(inner);
        self.last_lines = built.lines.len();
        self.last_height = height;

        if std::mem::take(&mut self.follow)
            && let Some(row) = selected_idx.and_then(|i| self.items.get(i))
        {
            self.top = scroll_to(self.top, row.first_line, row.last_line, height);
        }
        self.top = self.top.min(built.lines.len().saturating_sub(height));

        let selected_row = selected_idx.and_then(|i| self.items.get(i));
        for (n, line) in built
            .lines
            .into_iter()
            .enumerate()
            .skip(self.top)
            .take(height)
        {
            let rect = Rect {
                x: column.x,
                y: inner.y + (n - self.top) as u16,
                width: column.width,
                height: 1,
            };
            let is_selected = focused && selected_row.is_some_and(|r| n == r.first_line);
            let line = if is_selected {
                line.style(theme.selected())
            } else {
                line
            };
            frame.render_widget(Paragraph::new(line), rect);
        }

        footer(
            frame,
            inner,
            &[
                "j k move · ⏎ approve/open · y approve · r return · c add criterion · e edit goal · X close · O reopen · esc back",
                "j k move · ⏎ approve/open · y approve · r return · c add criterion · e edit goal · esc back",
                "j k move · ⏎/y approve · r return · c add · e goal · X O · esc back",
                "j k move · ⏎/y approve · r return · c add · e goal · esc back",
                "⏎ y r c e · esc back",
            ],
            theme,
        );
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let Some(effort_id) = self.effort else {
            return false;
        };
        let built = build(
            cx.snap,
            effort_id,
            usize::from(reading_column::DEFAULT_WIDTH),
            cx.theme,
        );
        self.items = built.items;
        let max_top = self.last_lines.saturating_sub(self.last_height.max(1));

        match action {
            Action::MoveDown => {
                if self.items.is_empty() {
                    self.top = (self.top + 1).min(max_top);
                } else {
                    let prev = self.cursor.resolve(&self.items, |r, k| r.item == *k);
                    let next =
                        self.cursor
                            .step(&self.items, 1, |r, k| r.item == *k, |r| r.item.clone());
                    if prev == next {
                        self.top = (self.top + 1).min(max_top);
                    } else {
                        self.follow = true;
                    }
                }
            }
            Action::MoveUp => {
                if self.items.is_empty() {
                    self.top = self.top.saturating_sub(1);
                } else {
                    let prev = self.cursor.resolve(&self.items, |r, k| r.item == *k);
                    let next =
                        self.cursor
                            .step(&self.items, -1, |r, k| r.item == *k, |r| r.item.clone());
                    if prev == next {
                        self.top = self.top.saturating_sub(1);
                    } else {
                        self.follow = true;
                    }
                }
            }
            Action::GoTop => {
                self.top = 0;
                if !self.items.is_empty() {
                    self.cursor.goto(&self.items, 0, |r| r.item.clone());
                }
            }
            Action::GoBottom => {
                self.top = max_top;
                if !self.items.is_empty() {
                    self.cursor
                        .goto(&self.items, self.items.len() - 1, |r| r.item.clone());
                    self.follow = true;
                }
            }
            Action::PageDown => {
                self.top = (self.top + self.last_height.max(1)).min(max_top);
            }
            Action::PageUp => {
                self.top = self.top.saturating_sub(self.last_height.max(1));
            }
            Action::TreeOpen => match self.selected_item(&self.items) {
                Some(DetailItem::Criterion(id)) => self.approve_criterion(cx.snap, id, effects),
                Some(DetailItem::Lead(id)) => effects.push(Effect::OpenAgent(id)),
                Some(DetailItem::Task(id)) => effects.push(Effect::OpenTask(id)),
                None => {}
            },
            Action::EffortApproveCriterion => match self.selected_item(&self.items) {
                Some(DetailItem::Criterion(id)) => self.approve_criterion(cx.snap, id, effects),
                _ => effects.push(Effect::Note("select a criterion first".into())),
            },
            Action::EffortReturnCriterion => match self.selected_item(&self.items) {
                Some(DetailItem::Criterion(id)) => {
                    let state = cx
                        .snap
                        .efforts
                        .iter()
                        .find(|e| e.id == effort_id)
                        .and_then(|e| e.criteria.iter().find(|c| c.id == id))
                        .map(|c| c.state);
                    match state {
                        Some(CriterionState::Claimed | CriterionState::Met) => {
                            effects.push(Effect::StartInput {
                                target: InputTarget::CriterionReturnReason(id),
                                initial: String::new(),
                            });
                        }
                        Some(CriterionState::Open) => {
                            effects.push(Effect::Note("criterion is already open".into()));
                        }
                        None => {}
                    }
                }
                _ => effects.push(Effect::Note("select a criterion first".into())),
            },
            Action::EffortAddCriterion => {
                if effort_id == UNSORTED_EFFORT {
                    effects.push(Effect::Note("Unsorted cannot have criteria".into()));
                } else {
                    effects.push(Effect::StartInput {
                        target: InputTarget::CriterionText(effort_id),
                        initial: String::new(),
                    });
                }
            }
            Action::EffortEditGoal => {
                if effort_id == UNSORTED_EFFORT {
                    effects.push(Effect::Note("Unsorted has no editable goal".into()));
                } else {
                    let initial = cx
                        .snap
                        .efforts
                        .iter()
                        .find(|e| e.id == effort_id)
                        .map_or_else(String::new, |e| e.question_or_goal.clone());
                    effects.push(Effect::StartInput {
                        target: InputTarget::EffortGoal(effort_id),
                        initial,
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn search_rows(&self, cx: &ViewCx) -> Vec<String> {
        let Some(effort_id) = self.effort else {
            return Vec::new();
        };
        build(
            cx.snap,
            effort_id,
            usize::from(reading_column::DEFAULT_WIDTH),
            cx.theme,
        )
        .lines
        .iter()
        .map(fmt::line_plain_text)
        .collect()
    }

    fn current_row(&self, _cx: &ViewCx) -> usize {
        self.top
    }

    fn goto_row(&mut self, row: usize, _cx: &ViewCx, _effects: &mut Vec<Effect>) {
        self.top = row;
    }
}
