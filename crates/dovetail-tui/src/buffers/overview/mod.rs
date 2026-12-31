//! The overview (task #69): one pane in the side column that shows at a glance what needs
//! the user and what is running. Four sections, from [`model`]: Needs you, Running now, Queued
//! and Idle. One cursor runs through them all; `Tab` jumps to the next section.

pub mod model;

use std::collections::HashSet;

use dovetail_api::{
    Command, Snapshot,
    activity::inbox::{
        CLOSE_EFFORT_PERMISSION, CONFIG_CHANGE_PERMISSION, InboxId, InboxItem, InboxKind,
        PLAN_PERMISSION, RELEASE_TAKEOVER_PERMISSION, REMOVE_WORKTREE_PERMISSION,
        REOPEN_EFFORT_PERMISSION, START_JOB_PERMISSION, START_SLICE_PERMISSION,
        TASK_DONE_PERMISSION, UPGRADE_READY_PERMISSION,
    },
    agents::agent::{Agent, AgentId, AgentStatus},
    tracking::effort::{CriterionState, Effort, EffortCommand, EffortId, UNSORTED_EFFORT_NAME},
    tracking::task::{Task, TaskId},
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::inbox::items::{answer_action, kind_color, open_effect, row_title, source_name};
use super::{
    Buffer, Effect, ListCursor, ViewCx, body_height, clip_spans, footer, pane, spans_width, title,
};
use crate::chrome::{activity, usage};
use crate::fmt;
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::render::working;
use crate::theme::Theme;
use model::{Entry, RowKey, RunState, Section, entries, section_of};

/// Lines an inbox item's title may take before it is cut.
const TITLE_LINES: usize = 2;
/// Narrowest pane that still shows a running agent's model.
const MODEL_MIN_WIDTH: usize = 44;
/// Narrowest pane that still shows a running agent's elapsed time.
const ELAPSED_MIN_WIDTH: usize = 32;
/// Longest model name shown, in cells.
const MODEL_MAX: usize = 10;

/// The overview buffer.
#[derive(Default)]
pub struct OverviewBuffer {
    cursor: ListCursor<RowKey>,
    /// Running now efforts the user folded.
    folded: HashSet<EffortId>,
    /// The last draw showed a working agent's timer, so the UI must keep redrawing.
    shows_working: bool,
}

impl OverviewBuffer {
    /// Whether the last draw put a running timer on screen.
    pub fn shows_working(&self) -> bool {
        self.shows_working
    }

    /// Forgets the timer; the next draw says again.
    pub fn clear_working(&mut self) {
        self.shows_working = false;
    }

    fn entries<'a>(&self, snap: &'a Snapshot) -> Vec<Entry<'a>> {
        entries(snap, &self.folded)
    }

    /// Index into `rows` of the selected row, or of the row nearest where it was.
    fn resolve(&self, rows: &[Entry]) -> Option<usize> {
        let keys = selectable(rows);
        let at = self.cursor.resolve(&keys, |(_, k), sel| k == sel)?;
        Some(keys[at].0)
    }

    /// The selected row.
    fn selected<'r, 's>(&self, rows: &'r [Entry<'s>]) -> Option<&'r Entry<'s>> {
        self.resolve(rows).map(|i| &rows[i])
    }

    fn select(&mut self, rows: &[Entry], index: usize) {
        let keys = selectable(rows);
        if let Some(at) = keys.iter().position(|(i, _)| *i == index) {
            self.cursor.select_key(keys[at].1.clone(), at);
        }
    }

    /// The inbox item under the cursor.
    pub fn selected_item<'a>(&self, snap: &'a Snapshot) -> Option<&'a InboxItem> {
        let rows = self.entries(snap);
        match self.selected(&rows)? {
            Entry::Item(item) => Some(*item),
            _ => None,
        }
    }

    /// The agent under the cursor: a running agent's row, or the coordinator's helpers.
    pub fn selected_agent(&self, snap: &Snapshot) -> Option<AgentId> {
        let rows = self.entries(snap);
        match self.selected(&rows)? {
            Entry::Agent { agent, .. } => Some(agent.id.clone()),
            Entry::Helpers { coordinator, .. } => Some(coordinator.id.clone()),
            _ => None,
        }
    }

    /// The task under the cursor: a running agent's, a queued one, or an inbox item's agent's.
    pub fn selected_task(&self, snap: &Snapshot) -> Option<TaskId> {
        let rows = self.entries(snap);
        match self.selected(&rows)? {
            Entry::Agent { agent, .. } => agent.task,
            Entry::QueuedSlice(q, _) => q.task,
            Entry::QueuedTask(t) => Some(t.id),
            Entry::Item(item) => snap.agents.iter().find(|a| a.id == item.agent)?.task,
            _ => None,
        }
    }

    /// The effort of the row under the cursor.
    pub fn selected_effort(&self, snap: &Snapshot) -> Option<EffortId> {
        let rows = self.entries(snap);
        self.selected(&rows)?.effort(snap)
    }

    /// Puts the cursor on an inbox item, if it is still there.
    pub fn select_item(&mut self, snap: &Snapshot, id: InboxId) {
        let rows = self.entries(snap);
        if let Some(i) = rows.iter().position(|r| r.key() == RowKey::Item(id)) {
            self.select(&rows, i);
        }
    }

    /// Puts the cursor on the first row of Needs you, if anything needs the user.
    pub fn select_needs_you(&mut self, snap: &Snapshot) {
        let rows = self.entries(snap);
        if matches!(rows.first(), Some(Entry::Header(Section::NeedsYou, _))) && rows.len() > 1 {
            self.select(&rows, 1);
        }
    }

    /// `Tab` and `Shift-Tab`: the first row of the next (or previous) section, wrapping round.
    fn jump_section(&mut self, rows: &[Entry], forward: bool) {
        let starts: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Entry::Header(..)))
            .map(|(i, _)| i + 1)
            .filter(|&i| i < rows.len())
            .collect();
        if starts.is_empty() {
            return;
        }
        let current = self
            .resolve(rows)
            .and_then(|i| section_of(rows, i))
            .and_then(|s| {
                starts
                    .iter()
                    .position(|&i| matches!(&rows[i - 1], Entry::Header(h, _) if *h == s))
            })
            .unwrap_or(0);
        let n = starts.len();
        let next = if forward {
            (current + 1) % n
        } else {
            (current + n - 1) % n
        };
        self.select(rows, starts[next]);
    }

    /// `Enter`.
    fn open(&mut self, cx: &ViewCx, effects: &mut Vec<Effect>) {
        let rows = self.entries(cx.snap);
        let Some(row) = self.selected(&rows) else {
            effects.push(Effect::Note("nothing needs you and nothing runs".into()));
            return;
        };
        match row {
            Entry::Item(item) => effects.push(open_effect(item)),
            Entry::Criterion(effort, _) | Entry::IdleEffort(effort) => {
                effects.push(Effect::OpenEffort(effort.id))
            }
            Entry::Helpers { coordinator, .. } => {
                effects.push(Effect::OpenAgent(coordinator.id.clone()))
            }
            Entry::Agent { agent, .. } => effects.push(Effect::OpenAgent(agent.id.clone())),
            Entry::Effort { id, open, .. } => {
                let id = *id;
                if *open {
                    self.folded.insert(id);
                } else {
                    self.folded.remove(&id);
                }
            }
            Entry::QueuedSlice(_, Some(task)) | Entry::QueuedTask(task) => {
                effects.push(Effect::OpenTask(task.id))
            }
            Entry::QueuedSlice(q, None) => effects.push(Effect::Note(format!(
                "slice {} has no task; it starts when a slot is free",
                q.name
            ))),
            Entry::IdleUnsorted(_) => effects.push(Effect::OpenEffort(
                dovetail_api::tracking::effort::UNSORTED_EFFORT,
            )),
            Entry::Header(..) => {}
        }
    }

    /// `s` on a queued row.
    fn start(&self, cx: &ViewCx, effects: &mut Vec<Effect>) {
        let rows = self.entries(cx.snap);
        effects.push(match self.selected(&rows) {
            Some(Entry::QueuedTask(_)) => Effect::Run(Action::NewSlice),
            Some(Entry::QueuedSlice(q, _)) => Effect::Note(format!(
                "slice {} is queued already: it starts when a running slice is archived",
                q.name
            )),
            _ => Effect::Note("s starts a slice on a queued task".into()),
        });
    }

    /// The answer keys: an inbox item's, and `y` on a claimed criterion approves it.
    fn answer(&self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) {
        let rows = self.entries(cx.snap);
        match (self.selected(&rows), action) {
            (Some(Entry::Item(item)), _) => {
                answer_action(action, item, effects);
            }
            (Some(Entry::Criterion(_, c)), Action::InboxAllow) => {
                effects.push(Effect::Command(Command::Effort(
                    EffortCommand::ApproveCriterion { id: c.id },
                )));
            }
            (Some(Entry::Criterion(..)), _) => effects.push(Effect::Note(
                "y approves the criterion; ⏎ opens its effort to send it back".into(),
            )),
            _ => effects.push(Effect::Note("the answer keys work on Needs you".into())),
        }
    }
}

/// The rows the cursor can rest on, with their index into `rows`.
fn selectable(rows: &[Entry]) -> Vec<(usize, RowKey)> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| !matches!(r, Entry::Header(..)))
        .map(|(i, r)| (i, r.key()))
        .collect()
}

impl Buffer for OverviewBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Overview
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let inner = pane(
            frame,
            area,
            title("overview", focused, theme),
            focused,
            theme,
        );
        let width = usize::from(inner.width);
        // Folds of efforts that are gone (deleted, or merged away) are forgotten.
        self.folded
            .retain(|id| cx.snap.efforts.iter().any(|e| e.id == *id));
        let rows = self.entries(cx.snap);
        if rows.is_empty() {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "Nothing needs you and nothing runs.",
                    theme.dim(),
                )),
                Rect {
                    height: inner.height.min(1),
                    ..inner
                },
            );
            return;
        }
        let selected = self.resolve(&rows);
        if let Some(i) = selected {
            self.select(&rows, i);
        }
        // Every row's lines, and which row each line belongs to.
        let mut lines: Vec<(usize, Line<'static>)> = Vec::new();
        let mut working = false;
        for (i, row) in rows.iter().enumerate() {
            for line in row_lines(cx, row, i == 0, width, &mut working) {
                lines.push((i, line));
            }
        }
        let height = body_height(inner);
        if let Some(sel) = selected {
            let first = lines.iter().position(|(i, _)| *i == sel).unwrap_or(0);
            let last = lines.iter().rposition(|(i, _)| *i == sel).unwrap_or(first);
            // Keep the section heading in view above a section's first row.
            let first = if sel > 0 && matches!(rows[sel - 1], Entry::Header(..)) {
                lines
                    .iter()
                    .position(|(i, _)| *i == sel - 1)
                    .unwrap_or(first)
            } else {
                first
            };
            self.cursor
                .scroll_span_into_view(first, last, lines.len(), height);
        } else {
            self.cursor.clamp_offset(lines.len(), height);
        }
        let offset = self.cursor.offset();
        for (n, (i, line)) in lines.into_iter().skip(offset).take(height).enumerate() {
            let rect = Rect {
                y: inner.y + n as u16,
                height: 1,
                ..inner
            };
            frame.render_widget(Paragraph::new(line), rect);
            if selected == Some(i) {
                let style = if focused {
                    theme.selected()
                } else {
                    Style::new().add_modifier(Modifier::UNDERLINED)
                };
                frame.buffer_mut().set_style(rect, style);
            }
        }
        self.shows_working |= working;
        footer(
            frame,
            inner,
            &[
                "⏎ open · ⇥ next section · o effort · s start · y allow · d deny · r reply",
                "⏎ open · ⇥ section · o effort · y d r answer",
                "⏎ open · ⇥ section · o effort",
                "⏎ open · ⇥ section",
            ],
            theme,
        );
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = self.entries(cx.snap);
        let keys = selectable(&rows);
        if self
            .cursor
            .handle_nav(action, &keys, |(_, k), sel| k == sel, |(_, k)| k.clone())
        {
            return true;
        }
        match action {
            Action::PanelNextSection => self.jump_section(&rows, true),
            Action::PanelPrevSection => self.jump_section(&rows, false),
            Action::PanelOpen => self.open(cx, effects),
            Action::PanelOpenEffort => match self.selected(&rows).and_then(|r| r.effort(cx.snap)) {
                Some(id) => effects.push(Effect::OpenEffort(id)),
                None => effects.push(Effect::Note("this row has no effort".into())),
            },
            Action::PanelStart => self.start(cx, effects),
            Action::InboxAllow
            | Action::InboxAllowAlways
            | Action::InboxDeny
            | Action::InboxDenyWithReason
            | Action::InboxReply
            | Action::InboxDismiss => self.answer(action, cx, effects),
            _ => return false,
        }
        true
    }

    fn search_rows(&self, cx: &ViewCx) -> Vec<String> {
        self.entries(cx.snap)
            .iter()
            .map(|row| search_text(cx.snap, row))
            .collect()
    }

    fn current_row(&self, cx: &ViewCx) -> usize {
        self.resolve(&self.entries(cx.snap)).unwrap_or(0)
    }

    fn goto_row(&mut self, row: usize, cx: &ViewCx, _effects: &mut Vec<Effect>) {
        let rows = self.entries(cx.snap);
        if row < rows.len() && !matches!(rows[row], Entry::Header(..)) {
            self.select(&rows, row);
        }
    }
}

/// The text `/` searches in a row; a heading never matches.
fn search_text(snap: &Snapshot, row: &Entry) -> String {
    match row {
        Entry::Header(..) => String::new(),
        Entry::Item(item) => format!(
            "{} {} {}",
            item_title(snap, item),
            item_kind(item),
            source_name(snap, item)
        ),
        Entry::Criterion(effort, c) => format!(
            "{} {} {}",
            c.claim_title.as_deref().unwrap_or_default(),
            c.text,
            effort.name
        ),
        Entry::Helpers { .. } => "coordinator helpers".into(),
        Entry::Effort { effort, .. } => effort_name(*effort).to_owned(),
        Entry::Agent { agent, task, .. } => format!("{} {}", agent_title(agent, *task), agent.name),
        Entry::QueuedSlice(q, task) => format!(
            "{} {}",
            q.name,
            task.map(|t| t.title.as_str()).unwrap_or_default()
        ),
        Entry::QueuedTask(t) => format!("#{} {}", t.id.0, t.title),
        Entry::IdleEffort(e) => e.name.clone(),
        Entry::IdleUnsorted(_) => UNSORTED_EFFORT_NAME.into(),
    }
}

/// An inbox item's line 1: the title its agent wrote, or else the first sentence of what it
/// says (permissions: what they are for).
pub(crate) fn item_title(snap: &Snapshot, item: &InboxItem) -> String {
    item.title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(|| row_title(snap, item), str::to_owned)
}

/// What kind of thing an inbox item is, in a word or two, for its line 2.
pub(crate) fn item_kind(item: &InboxItem) -> String {
    match &item.kind {
        InboxKind::Permission { tool, .. } => match tool.as_str() {
            START_SLICE_PERMISSION => "start slice".into(),
            START_JOB_PERMISSION => "start job".into(),
            PLAN_PERMISSION => "plan".into(),
            TASK_DONE_PERMISSION => "task done".into(),
            CLOSE_EFFORT_PERMISSION => "close effort".into(),
            REOPEN_EFFORT_PERMISSION => "reopen effort".into(),
            CONFIG_CHANGE_PERMISSION => "config change".into(),
            REMOVE_WORKTREE_PERMISSION => "remove worktree".into(),
            UPGRADE_READY_PERMISSION => "upgrade".into(),
            RELEASE_TAKEOVER_PERMISSION => "take-over lock".into(),
            tool => format!("permission · {tool}"),
        },
        InboxKind::Question { .. } => "question".into(),
        InboxKind::Proposal { kind, .. } => kind.as_str().into(),
        InboxKind::UnfiledFinding { .. } => "finding".into(),
        InboxKind::NewTangents { .. } => "tangents".into(),
        InboxKind::FinishedTurn { .. } => "finished turn".into(),
        InboxKind::Error { .. } => "error".into(),
    }
}

fn effort_name(effort: Option<&Effort>) -> &str {
    effort.map_or(UNSORTED_EFFORT_NAME, |e| e.name.as_str())
}

/// `#12 Parse the config file`, or the agent's name when it has no task.
fn agent_title(agent: &Agent, task: Option<&Task>) -> String {
    match task {
        Some(t) => format!("#{} {}", t.id.0, t.title),
        None => agent.name.clone(),
    }
}

/// `2/4` criteria met, green when all are; nothing for an effort with none.
fn criteria_span(effort: Option<&Effort>, theme: &Theme) -> Option<Span<'static>> {
    let criteria = &effort?.criteria;
    if criteria.is_empty() {
        return None;
    }
    let met = criteria
        .iter()
        .filter(|c| c.state == CriterionState::Met)
        .count();
    let style = if met == criteria.len() {
        theme.fg(theme.ok)
    } else {
        theme.dim()
    };
    Some(Span::styled(format!("{met}/{}", criteria.len()), style))
}

/// A badge for an idle effort's batch state. Task #68 adds effort states (building, ready to
/// test, promoted); this is where the panel shows them. Nothing yet.
fn idle_badge(_effort: &Effort, _theme: &Theme) -> Option<Span<'static>> {
    None
}

/// `left` with `right` flush against the end; `left` is cut to make room.
fn line(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let right_w = spans_width(&right);
    let room = width.saturating_sub(right_w + usize::from(right_w > 0));
    let mut spans = clip_spans(left, room);
    let left_w = spans_width(&spans);
    if right_w > 0 && left_w + right_w <= width {
        spans.push(Span::raw(" ".repeat(width - left_w - right_w)));
        spans.extend(right);
    }
    Line::from(spans)
}

/// An inbox item's title, word-wrapped to `width` in at most [`TITLE_LINES`] lines; the last
/// ends in `…` when there was more.
fn title_lines(text: &str, width: usize) -> Vec<String> {
    let mut lines = fmt::wrap(text.trim(), width.max(1));
    if lines.len() > TITLE_LINES {
        let rest = lines.split_off(TITLE_LINES - 1).join(" ");
        lines.push(format!(
            "{}…",
            fmt::truncate(&rest, width.max(2)).trim_end_matches('…')
        ));
        let last = lines.last_mut().expect("one line");
        if last.width() > width {
            *last = fmt::truncate(last, width);
        }
    }
    lines
}

/// The lines a row draws. `first` is the panel's first row (a heading with no gap above it).
fn row_lines(
    cx: &ViewCx,
    row: &Entry,
    first: bool,
    width: usize,
    working: &mut bool,
) -> Vec<Line<'static>> {
    let (snap, theme) = (cx.snap, cx.theme);
    match row {
        Entry::Header(section, count) => {
            let mut out = Vec::new();
            if !first {
                out.push(Line::default());
            }
            let style = if *section == Section::NeedsYou {
                theme.fg(theme.needs_you).add_modifier(Modifier::BOLD)
            } else {
                theme.accent()
            };
            out.push(line(
                vec![
                    Span::styled(section.label(), style),
                    Span::styled(format!(" {count}"), theme.dim()),
                ],
                vec![],
                width,
            ));
            out
        }
        Entry::Item(item) => {
            let color = kind_color(item, theme);
            let (glyph, _) = super::inbox::items::item_label(item);
            let mut out: Vec<Line<'static>> =
                title_lines(&item_title(snap, item), width.saturating_sub(2))
                    .into_iter()
                    .enumerate()
                    .map(|(n, text)| {
                        let lead = if n == 0 {
                            Span::styled(format!("{glyph} "), theme.fg(color))
                        } else {
                            Span::raw("  ")
                        };
                        line(vec![lead, Span::styled(text, theme.body())], vec![], width)
                    })
                    .collect();
            out.push(line(
                vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("{} · {}", item_kind(item), source_name(snap, item)),
                        theme.dim(),
                    ),
                ],
                vec![],
                width,
            ));
            out
        }
        Entry::Criterion(effort, c) => {
            let mut out: Vec<Line<'static>> = title_lines(
                c.claim_title.as_deref().unwrap_or(&c.text),
                width.saturating_sub(2),
            )
            .into_iter()
            .enumerate()
            .map(|(n, text)| {
                let lead = if n == 0 {
                    Span::styled("⚑ ", theme.fg(theme.needs_you))
                } else {
                    Span::raw("  ")
                };
                line(vec![lead, Span::styled(text, theme.body())], vec![], width)
            })
            .collect();
            let evidence = c
                .evidence
                .as_deref()
                .map(|e| format!(" · {}", fmt::first_line(e)))
                .unwrap_or_default();
            out.push(line(
                vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("criterion · {}{evidence}", effort.name),
                        theme.dim(),
                    ),
                ],
                vec![],
                width,
            ));
            out
        }
        Entry::Helpers { count, .. } => vec![line(
            vec![
                Span::styled("◇ ", theme.fg(theme.working)),
                Span::styled(
                    format!(
                        "coordinator: {count} helper{} running",
                        if *count == 1 { "" } else { "s" }
                    ),
                    theme.body(),
                ),
            ],
            vec![],
            width,
        )],
        Entry::Effort {
            effort,
            agents,
            open,
            ..
        } => {
            let glyph = if *open { "▾ " } else { "▸ " };
            let name_style = if effort.is_some() {
                theme.body().add_modifier(Modifier::BOLD)
            } else {
                theme.dim().add_modifier(Modifier::BOLD)
            };
            let mut right: Vec<Span<'static>> = Vec::new();
            if !open {
                right.push(Span::styled(
                    format!("{agents} running"),
                    theme.fg(theme.working),
                ));
            }
            if let Some(c) = criteria_span(*effort, theme) {
                if !right.is_empty() {
                    right.push(Span::raw(" · "));
                }
                right.push(c);
            }
            vec![line(
                vec![
                    Span::styled(glyph, theme.dim()),
                    Span::styled(effort_name(*effort).to_owned(), name_style),
                ],
                right,
                width,
            )]
        }
        Entry::Agent { agent, task, state } => {
            agent_lines(cx, agent, *task, *state, width, working)
        }
        Entry::QueuedSlice(q, task) => {
            let text = match task {
                Some(t) => format!("#{} {}", t.id.0, t.title),
                None => q.name.clone(),
            };
            let right = (width >= ELAPSED_MIN_WIDTH)
                .then(|| Span::styled(format!("slot · {}", q.name), theme.dim()));
            vec![line(
                vec![
                    Span::styled("○ ", theme.dim()),
                    Span::styled(text, theme.body()),
                ],
                right.into_iter().collect(),
                width,
            )]
        }
        Entry::QueuedTask(t) => {
            let right = (width >= ELAPSED_MIN_WIDTH).then(|| Span::styled("now", theme.dim()));
            vec![line(
                vec![
                    Span::styled("○ ", theme.dim()),
                    Span::styled(format!("#{} {}", t.id.0, t.title), theme.body()),
                ],
                right.into_iter().collect(),
                width,
            )]
        }
        Entry::IdleEffort(effort) => {
            let mut right: Vec<Span<'static>> = idle_badge(effort, theme).into_iter().collect();
            if let Some(c) = criteria_span(Some(effort), theme) {
                if !right.is_empty() {
                    right.push(Span::raw(" "));
                }
                right.push(c);
            }
            vec![line(
                vec![
                    Span::styled("· ", theme.dim()),
                    Span::styled(effort.name.clone(), theme.body()),
                ],
                right,
                width,
            )]
        }
        Entry::IdleUnsorted(n) => vec![line(
            vec![
                Span::styled("· ", theme.dim()),
                Span::styled(UNSORTED_EFFORT_NAME, theme.dim()),
                Span::styled(
                    format!(" · {n} open task{}", if *n == 1 { "" } else { "s" }),
                    theme.dim(),
                ),
            ],
            vec![],
            width,
        )],
    }
}

/// A running agent's two lines: its task (or name) with its elapsed time and model, then its
/// name and status line. A narrow pane drops the model first, then the time.
fn agent_lines(
    cx: &ViewCx,
    agent: &Agent,
    task: Option<&Task>,
    state: RunState,
    width: usize,
    working: &mut bool,
) -> Vec<Line<'static>> {
    let theme = cx.theme;
    let (glyph, color) = match state {
        RunState::Working => (activity::spinner(cx.now_ms), theme.working),
        RunState::SettingUp => ("◌", theme.dim),
        RunState::NeedsYou => ("⚠", theme.needs_you),
        RunState::Finished => ("✓", theme.ok),
    };
    let mut right = Vec::new();
    let elapsed = (state == RunState::Working)
        .then(|| cx.activity.working_for(&agent.id, cx.now_ms))
        .flatten();
    if let Some(ms) = elapsed.filter(|_| width >= ELAPSED_MIN_WIDTH) {
        *working = true;
        right.push(Span::styled(activity::elapsed(ms), theme.dim()));
    }
    if let Some(model) = agent.model.as_deref().filter(|_| width >= MODEL_MIN_WIDTH) {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        right.push(Span::styled(
            fmt::truncate(usage::model_family(model), MODEL_MAX),
            theme.dim(),
        ));
    }
    let status = match agent.status_line.trim() {
        "" => match state {
            RunState::Working => {
                let entries = cx
                    .snap
                    .conversations
                    .get(&agent.id)
                    .map_or(&[][..], |t| &t.entries);
                working::label_of(agent, entries)
            }
            RunState::SettingUp => "setting up".into(),
            RunState::NeedsYou => "waits on you".into(),
            RunState::Finished => "turn finished".into(),
        },
        line => line.to_owned(),
    };
    let word_style = match agent.status {
        AgentStatus::NeedsYou => theme.fg(theme.needs_you),
        _ => theme.dim(),
    };
    vec![
        line(
            vec![
                Span::raw("  "),
                Span::styled(format!("{glyph} "), theme.fg(color)),
                Span::styled(agent_title(agent, task), theme.body()),
            ],
            right,
            width,
        ),
        line(
            vec![
                Span::raw("    "),
                Span::styled(format!("{} · ", agent.name), theme.dim()),
                Span::styled(status, word_style),
            ],
            vec![],
            width,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_wraps_to_two_lines_and_is_cut_only_after() {
        assert_eq!(
            title_lines("Merge the auth refactor?", 40),
            ["Merge the auth refactor?"]
        );
        assert_eq!(
            title_lines("Build coupled-only batches: a short-lived branch", 30),
            ["Build coupled-only batches: a", "short-lived branch"]
        );
        let long = title_lines(
            "Build coupled-only batches: a short-lived branch per effort that merges",
            30,
        );
        assert_eq!(long.len(), 2);
        assert!(long[1].ends_with('…'), "{long:?}");
        assert!(long[1].width() <= 30, "{long:?}");
    }
}
