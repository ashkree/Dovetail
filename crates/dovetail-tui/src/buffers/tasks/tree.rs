//! The sidebar task tree: project-level agents pinned at the top, followed by efforts with
//! their tasks, agents, branches and to-do items.

use std::collections::{HashMap, HashSet};

use dovetail_api::{
    Command, Snapshot,
    agents::agent::{
        Agent, AgentCommand, AgentId, AgentKind, AgentStatus, PermissionMode, SessionLock,
        TodoStatus,
    },
    tracking::effort::{CriterionState, EffortId, UNSORTED_EFFORT, UNSORTED_EFFORT_NAME},
    tracking::task::{PLevel, Task, TaskChange, TaskCommand, TaskId, TaskStatus},
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::super::{
    Buffer, Effect, InputTarget, ViewCx, footer, next_p_level, next_status, pane, pick_right,
    scroll_to, spans_width, spread_fit, status_glyph, status_word, step, title,
};
use super::efforts::{
    EffortGroup, default_focused_effort, effort_groups, effort_lead, resolve_effort, running_slices,
};
use crate::chrome::activity;
use crate::chrome::usage;
use crate::fmt;
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::render::working;
use crate::theme::Theme;

/// Identifies a tree row across rebuilds, so a live update never moves the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// An effort.
    Effort(EffortId),
    /// The "waits on you" sub-line under an open effort; the cursor never rests on it.
    EffortWaits(EffortId),
    /// The blank row above an effort (the efforts tree); the cursor never rests on it.
    Gap(EffortId),
    /// A task.
    Task(TaskId),
    /// An agent.
    Agent(AgentId),
    /// The branch line under a slice.
    Branch(AgentId),
    /// A to-do item.
    Todo(AgentId, String),
}

/// One row of a tree, built fresh from the snapshot at each draw.
pub(super) struct Row {
    pub(super) key: RowKey,
    pub(super) depth: usize,
    /// `Some(expanded)` for nodes that fold.
    pub(super) fold: Option<bool>,
    pub(super) left: Vec<Span<'static>>,
    /// Versions of the right-hand side, fullest first; a narrow pane uses a shorter one.
    pub(super) right: Vec<Vec<Span<'static>>>,
    /// Dim text after `left`, cut to the room left by the fullest right side, and the first thing
    /// dropped in a narrow pane: an agent's one-line status (`core_report_status`), an effort's
    /// goal.
    pub(super) status: Option<String>,
    /// How many of the leading `right` versions carry a spinner; a draw that picks one of them
    /// needs the animation tick, any other does not.
    pub(super) spinner_versions: usize,
}

impl Row {
    /// A row with only a left side.
    pub(super) fn plain(key: RowKey, depth: usize, left: Vec<Span<'static>>) -> Self {
        Self {
            key,
            depth,
            fold: None,
            left,
            right: vec![],
            status: None,
            spinner_versions: 0,
        }
    }

    pub(super) fn selectable(&self) -> bool {
        !matches!(
            self.key,
            RowKey::Branch(_) | RowKey::Gap(_) | RowKey::EffortWaits(_)
        )
    }
}

/// How much an agent row says: the side column's tree is narrow, the efforts tree has the main
/// region's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    /// The branch on a line of its own under a slice.
    Compact,
    /// Kind, repo and branch on the agent's own line, and its cost.
    Wide,
}

/// A tree's cursor, folds and scroll: the engine the side column's tree and the efforts tree
/// share. Rows are keyed, so a live update never moves the cursor.
#[derive(Default)]
pub(super) struct TreeView {
    selected: Option<RowKey>,
    /// Where the selection was last, for when its row disappears.
    last_index: usize,
    /// Fold overrides; absent means the default for the row.
    folds: HashMap<RowKey, bool>,
    offset: usize,
    /// The last draw put a spinner on screen (a working agent's row).
    shows_working: bool,
}

impl TreeView {
    /// Index of the selected row, or of the nearest selectable row when it disappeared.
    pub(super) fn resolve(&self, rows: &[Row]) -> Option<usize> {
        if let Some(key) = &self.selected
            && let Some(i) = rows.iter().position(|r| &r.key == key)
        {
            return Some(i);
        }
        let from = self.last_index.min(rows.len().saturating_sub(1));
        (from..rows.len())
            .chain((0..from).rev())
            .find(|&i| rows[i].selectable())
    }

    /// The selected row's key, falling back to the row nearest the old position.
    pub(super) fn selected_key(&self, rows: &[Row]) -> Option<RowKey> {
        self.resolve(rows).map(|i| rows[i].key.clone())
    }

    /// Whether a node is unfolded: the user's choice, else `default`.
    pub(super) fn is_expanded(&self, key: &RowKey, default: bool) -> bool {
        self.folds.get(key).copied().unwrap_or(default)
    }

    /// Folds or unfolds row `i`.
    pub(super) fn set_fold(&mut self, rows: &[Row], i: usize, open: bool) {
        self.folds.insert(rows[i].key.clone(), open);
    }

    /// Removes any manual fold override for `key`, returning it to its default fold state.
    pub(super) fn clear_fold(&mut self, key: &RowKey) {
        self.folds.remove(key);
    }

    fn move_selection(
        &mut self,
        rows: &[Row],
        delta: isize,
        cx: &ViewCx,
        effects: &mut Vec<Effect>,
    ) {
        let Some(current) = self.resolve(rows) else {
            return;
        };
        let mut index = current;
        loop {
            let next = step(index, rows.len(), delta.signum());
            if next == index {
                break;
            }
            index = next;
            if rows[index].selectable() {
                break;
            }
        }
        if !rows[index].selectable() {
            index = current;
        }
        self.select(rows, index, cx, effects);
    }

    fn select_edge(&mut self, rows: &[Row], last: bool, cx: &ViewCx, effects: &mut Vec<Effect>) {
        let index = if last {
            rows.iter().rposition(Row::selectable)
        } else {
            rows.iter().position(Row::selectable)
        };
        if let Some(index) = index {
            self.select(rows, index, cx, effects);
        }
    }

    /// Moves the cursor. A coordinator-created task is marked seen once the cursor rests on it.
    pub(super) fn select(
        &mut self,
        rows: &[Row],
        index: usize,
        cx: &ViewCx,
        effects: &mut Vec<Effect>,
    ) {
        self.selected = Some(rows[index].key.clone());
        self.last_index = index;
        if let RowKey::Task(id) = rows[index].key
            && let Some(task) = cx.snap.tasks.iter().find(|t| t.id == id)
        {
            effects.push(Effect::FocusEffort(resolve_effort(cx.snap, task.effort)));
            if task.coordinator_created {
                effects.push(Effect::Command(Command::Task(TaskCommand::Update {
                    id,
                    patch: vec![TaskChange::Seen],
                })));
            }
        }
    }

    /// Whether the last draw put a spinner on screen, so the UI must keep animating.
    pub(super) fn shows_working(&self) -> bool {
        self.shows_working
    }

    /// Forgets the spinner; the next draw says again.
    pub(super) fn clear_working(&mut self) {
        self.shows_working = false;
    }

    /// Draws `rows` into `inner`, scrolled to keep the cursor in view, leaving the footer row.
    pub(super) fn draw(
        &mut self,
        cx: &ViewCx,
        frame: &mut Frame,
        inner: Rect,
        rows: &[Row],
        focused: bool,
    ) {
        let selected = self.resolve(rows);
        if let Some(i) = selected {
            self.selected = Some(rows[i].key.clone());
            self.last_index = i;
        }
        let body_height = super::super::body_height(inner);
        if let Some(i) = selected {
            self.offset = scroll_to(self.offset, i, i, body_height);
        }
        self.offset = self.offset.min(rows.len().saturating_sub(body_height));
        let width = usize::from(inner.width);
        for (n, (i, row)) in rows
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(body_height)
            .enumerate()
        {
            let mut left = Vec::new();
            left.push(Span::raw("  ".repeat(row.depth.saturating_sub(1))));
            if row.depth > 0 || row.fold.is_some() {
                let glyph = match row.fold {
                    Some(true) => "▾ ",
                    Some(false) => "▸ ",
                    None => "  ",
                };
                left.push(Span::styled(glyph, cx.theme.dim()));
            }
            left.extend(row.left.iter().cloned());
            if let Some(status) = &row.status {
                left.extend(status_spans(status, &left, &row.right, width, cx.theme));
            }
            if pick_right(spans_width(&left), &row.right, width) < row.spinner_versions {
                self.shows_working = true;
            }
            let line = spread_fit(left, &row.right, width);
            let rect = Rect {
                y: inner.y + n as u16,
                height: 1,
                ..inner
            };
            frame.render_widget(Paragraph::new(line), rect);
            if focused && selected == Some(i) {
                frame.buffer_mut().set_style(rect, cx.theme.selected());
            } else if selected == Some(i) {
                frame
                    .buffer_mut()
                    .set_style(rect, Style::new().add_modifier(Modifier::UNDERLINED));
            }
        }
    }

    /// The effort the cursor is on or under.
    pub(super) fn selected_effort(&self, rows: &[Row], snap: &Snapshot) -> Option<EffortId> {
        let effort_of = |task_id: TaskId| {
            let task = snap.tasks.iter().find(|t| t.id == task_id)?;
            Some(resolve_effort(snap, task.effort))
        };
        match self.selected_key(rows)? {
            RowKey::Effort(id) | RowKey::Gap(id) | RowKey::EffortWaits(id) => Some(id),
            RowKey::Task(id) => effort_of(id),
            RowKey::Agent(id) | RowKey::Branch(id) | RowKey::Todo(id, _) => {
                let agent = snap.agents.iter().find(|a| a.id == id)?;
                if let Some(effort) = agent.effort_id {
                    return Some(effort);
                }
                let task = agent.task?;
                effort_of(task)
            }
        }
    }

    /// The task the cursor is on or under.
    pub(super) fn selected_task(&self, rows: &[Row], snap: &Snapshot) -> Option<TaskId> {
        match self.selected_key(rows)? {
            RowKey::Task(id) => Some(id),
            RowKey::Agent(id) | RowKey::Branch(id) | RowKey::Todo(id, _) => {
                snap.agents.iter().find(|a| a.id == id)?.task
            }
            RowKey::Effort(_) | RowKey::Gap(_) | RowKey::EffortWaits(_) => None,
        }
    }

    /// The worktree of the selected row when it is a slice's.
    fn selected_slice_worktree(&self, rows: &[Row], snap: &Snapshot) -> Option<std::path::PathBuf> {
        let Some(RowKey::Agent(id)) = self.selected_key(rows) else {
            return None;
        };
        let agent = snap.agents.iter().find(|a| a.id == id)?;
        (agent.kind == AgentKind::Slice)
            .then(|| agent.worktree.as_ref().map(|w| w.path.clone()))
            .flatten()
    }

    /// The agent under the cursor: an agent row, or a to-do item's creator.
    pub(super) fn selected_agent(&self, rows: &[Row]) -> Option<AgentId> {
        match self.selected_key(rows)? {
            RowKey::Agent(id) | RowKey::Branch(id) | RowKey::Todo(id, _) => Some(id),
            _ => None,
        }
    }

    /// The keys both trees share: movement, folding, `Enter`, and the task keys. Returns whether
    /// `action` was one of them.
    pub(super) fn on_action(
        &mut self,
        rows: &[Row],
        action: Action,
        cx: &ViewCx,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let task = || {
            self.selected_task(rows, cx.snap)
                .and_then(|id| cx.snap.tasks.iter().find(|t| t.id == id))
        };
        let on_task = |effects: &mut Vec<Effect>, f: &dyn Fn(&Task) -> Effect| match task() {
            Some(task) => effects.push(f(task)),
            None => effects.push(Effect::Note("select a task first".into())),
        };
        match action {
            Action::MoveDown => self.move_selection(rows, 1, cx, effects),
            Action::MoveUp => self.move_selection(rows, -1, cx, effects),
            Action::GoTop => self.select_edge(rows, false, cx, effects),
            Action::GoBottom => self.select_edge(rows, true, cx, effects),
            Action::TreeToggleFold => {
                if let Some(i) = self.resolve(rows)
                    && let Some(open) = rows[i].fold
                {
                    self.set_fold(rows, i, !open);
                }
            }
            Action::TreeOpen => {
                let Some(i) = self.resolve(rows) else {
                    return true;
                };
                match &rows[i].key {
                    RowKey::Agent(id) => effects.push(Effect::OpenAgent(id.clone())),
                    RowKey::Task(id) => effects.push(Effect::OpenTask(*id)),
                    RowKey::Effort(id) => effects.push(Effect::OpenEffort(*id)),
                    RowKey::Gap(_)
                    | RowKey::EffortWaits(_)
                    | RowKey::Branch(_)
                    | RowKey::Todo(..) => {}
                }
            }
            // On a slice's row the same key opens its worktree in the editor.
            Action::TaskEditTitle if self.selected_slice_worktree(rows, cx.snap).is_some() => {
                effects.extend(
                    self.selected_slice_worktree(rows, cx.snap)
                        .map(Effect::OpenEditor),
                );
            }
            Action::TaskEditTitle => on_task(effects, &|t| Effect::StartInput {
                target: InputTarget::Title(t.id),
                initial: t.title.clone(),
            }),
            Action::TaskCycleStatus => on_task(effects, &|t| {
                update(t.id, TaskChange::Status(next_status(t.status)))
            }),
            Action::TaskCyclePLevel => on_task(effects, &|t| {
                update(t.id, TaskChange::PLevel(next_p_level(t.p_level)))
            }),
            Action::TaskArchive => {
                // On a slice's or side chat's row, `dd` archives it; elsewhere, the task with its
                // slices.
                let slice = match self.selected_key(rows) {
                    Some(RowKey::Agent(id)) => cx
                        .snap
                        .agents
                        .iter()
                        .find(|a| {
                            a.id == id
                                && matches!(
                                    a.kind,
                                    AgentKind::Slice | AgentKind::SideChat | AgentKind::EffortLead
                                )
                        })
                        .map(|a| a.id.clone()),
                    _ => None,
                };
                match slice {
                    Some(agent) => {
                        effects.push(Effect::Command(Command::Agent(AgentCommand::CloseSlice {
                            agent,
                        })))
                    }
                    None => on_task(effects, &|t| {
                        let archive = Command::Task(TaskCommand::Archive { id: t.id });
                        // An open or queued research round is closed or dropped by archiving
                        // (findings are kept): ask first, like unsaved work.
                        match super::super::blocking_round(cx.snap, t.id) {
                            Some(round) => Effect::Confirm {
                                prompt: format!(
                                    "Task #{} has {round}. Close it and archive? y/n",
                                    t.id.0
                                ),
                                then: vec![archive],
                            },
                            None => Effect::Command(archive),
                        }
                    }),
                }
            }
            _ => return false,
        }
        true
    }

    /// The text of each row for in-buffer search; a row the cursor cannot rest on (a branch
    /// line, a gap) never matches.
    pub(super) fn search_rows(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                if r.selectable() {
                    r.left.iter().map(|s| s.content.as_ref()).collect()
                } else {
                    String::new()
                }
            })
            .collect()
    }

    /// Moves the cursor to row `row`, if the cursor can rest there.
    pub(super) fn goto_row(
        &mut self,
        rows: &[Row],
        row: usize,
        cx: &ViewCx,
        effects: &mut Vec<Effect>,
    ) {
        if row < rows.len() && rows[row].selectable() {
            self.select(rows, row, cx, effects);
        }
    }

    /// An agent's row, then (when unfolded) its branch line, its to-do items and its subagents.
    pub(super) fn agent_rows(
        &self,
        cx: &ViewCx,
        agent: &Agent,
        depth: usize,
        detail: Detail,
        rows: &mut Vec<Row>,
    ) {
        let (snap, theme) = (cx.snap, cx.theme);
        let key = RowKey::Agent(agent.id.clone());
        let open = self.is_expanded(&key, true);
        let todos: Vec<_> = snap
            .todos
            .iter()
            .filter(|t| t.created_by.as_ref() == Some(&agent.id))
            .collect();
        let children: Vec<&Agent> = snap
            .agents
            .iter()
            .filter(|a| a.parent.as_ref() == Some(&agent.id))
            .collect();
        let branch_row =
            detail == Detail::Compact && agent.worktree.is_some() && agent.kind == AgentKind::Slice;
        let foldable = branch_row || !todos.is_empty() || !children.is_empty();
        let working = cx
            .activity
            .working_for(&agent.id, cx.now_ms)
            .map(|since_ms| {
                let entries = snap
                    .conversations
                    .get(&agent.id)
                    .map_or(&[][..], |t| &t.entries);
                Working {
                    label: working::label_of(agent, entries),
                    since_ms,
                    now_ms: cx.now_ms,
                }
            });
        let (mut left, right, spinner_versions) =
            agent_line(theme, agent, working.as_ref(), detail == Detail::Wide);
        let mut status = Some(agent.status_line.trim().to_owned()).filter(|s| !s.is_empty());
        if detail == Detail::Wide {
            left.push(Span::styled(
                format!("  {}", kind_word(agent.kind)),
                theme.dim(),
            ));
            // Where it works goes before its status line, and both give way to the right side.
            if let Some(place) = agent_place(snap, agent) {
                status = Some(match status {
                    Some(line) => format!("{place}  {line}"),
                    None => place,
                });
            }
        }
        rows.push(Row {
            key,
            depth,
            fold: foldable.then_some(open),
            left,
            right,
            status,
            spinner_versions,
        });
        if !open {
            return;
        }
        if let (true, Some(wt)) = (branch_row, &agent.worktree) {
            rows.push(Row::plain(
                RowKey::Branch(agent.id.clone()),
                depth + 2,
                vec![Span::styled(format!("⎇ {}", wt.branch), theme.dim())],
            ));
        }
        for todo in todos {
            let (glyph, color) = match todo.status {
                TodoStatus::Completed => ("✓", theme.ok),
                TodoStatus::InProgress => ("◐", theme.working),
                TodoStatus::Pending => ("○", theme.dim),
            };
            let mut left = vec![
                Span::styled(glyph, theme.fg(color)),
                Span::raw(" "),
                Span::styled(todo.subject.clone(), theme.body()),
            ];
            if !todo.blocked_by.is_empty() && todo.status != TodoStatus::Completed {
                left.push(Span::styled(" ⊘ blocked", theme.dim()));
            }
            rows.push(Row::plain(
                RowKey::Todo(agent.id.clone(), todo.id.clone()),
                depth + 2,
                left,
            ));
        }
        for child in children {
            self.agent_rows(cx, child, depth + 1, detail, rows);
        }
    }
}

/// The task tree buffer.
#[derive(Default)]
pub struct TreeBuffer {
    view: TreeView,
}

impl TreeBuffer {
    /// Whether the last draw put a spinner on screen, so the UI must keep animating.
    pub fn shows_working(&self) -> bool {
        self.view.shows_working()
    }

    /// Forgets the spinner; the next draw says again.
    pub fn clear_working(&mut self) {
        self.view.clear_working();
    }

    /// The agent under the cursor: an agent row, or a to-do item's creator.
    pub fn selected_agent(&self, cx: &ViewCx) -> Option<AgentId> {
        self.view.selected_agent(&self.rows(cx))
    }

    /// The effort the cursor is on or under.
    pub fn selected_effort(&self, cx: &ViewCx) -> Option<EffortId> {
        self.view.selected_effort(&self.rows(cx), cx.snap)
    }

    /// The task the cursor is on or under.
    pub fn selected_task(&self, cx: &ViewCx) -> Option<TaskId> {
        self.view.selected_task(&self.rows(cx), cx.snap)
    }

    fn rows(&self, cx: &ViewCx) -> Vec<Row> {
        let snap = cx.snap;
        let mut rows = Vec::new();
        let waiting = agents_waiting(snap);

        for agent in snap
            .agents
            .iter()
            // A tangent belongs to Tangents, not this project: it shows in the side panel.
            // Effort leads show directly under their effort row.
            .filter(|a| {
                a.task.is_none()
                    && a.effort_id.is_none()
                    && a.parent.is_none()
                    && !matches!(a.kind, AgentKind::Tangent | AgentKind::Home)
            })
        {
            self.view
                .agent_rows(cx, agent, 0, Detail::Compact, &mut rows);
        }

        let active_effort = cx.focused_effort.or_else(|| default_focused_effort(snap));

        for group in effort_groups(snap) {
            // D54: hide Unsorted in SideBottom when it has no open tasks.
            if group.id == UNSORTED_EFFORT && !group.has_open_tasks() {
                continue;
            }
            let key = RowKey::Effort(group.id);
            let is_focused = active_effort == Some(group.id);
            let open = self.view.is_expanded(&key, is_focused);
            let lead = effort_lead(snap, group.id);
            rows.push(compact_effort_row(cx, &group, lead, open, is_focused));
            if !open {
                continue;
            }
            if let Some(lead) = lead {
                self.view
                    .agent_rows(cx, lead, 1, Detail::Compact, &mut rows);
            }
            for task in &group.tasks {
                self.task_rows(cx, task, &waiting, &mut rows);
            }
        }
        rows
    }

    fn task_rows(&self, cx: &ViewCx, task: &Task, waiting: &HashSet<TaskId>, rows: &mut Vec<Row>) {
        let theme = cx.theme;
        let key = RowKey::Task(task.id);
        let open = self.view.is_expanded(&key, true);
        let done = task.status == TaskStatus::Done;
        let (glyph, color) = task_glyph(task, !done && waiting.contains(&task.id), theme);
        let mut left = vec![
            Span::styled(glyph, theme.fg(color)),
            Span::raw(" "),
            Span::styled(format!("#{} ", task.id.0), theme.dim()),
            task_title(task, theme),
        ];
        if let Some(p) = task.p_level {
            left.push(Span::styled(format!(" {}", p_label(p)), theme.dim()));
        }
        if task.coordinator_created {
            left.push(Span::styled(" ✦", theme.accent()));
        }
        if let Some(parent) = task.follow_up_of {
            left.push(Span::styled(format!(" ↳#{}", parent.0), theme.dim()));
        }
        if !task.related.is_empty() {
            left.push(Span::styled(
                format!(" ↔ {}", task.related.len()),
                theme.dim(),
            ));
        }
        let right = task
            .pr
            .map(|pr| vec![vec![Span::styled(format!("PR #{pr}"), theme.dim())]])
            .unwrap_or_default();
        let sessions = if done {
            Vec::new()
        } else {
            task_sessions(cx.snap, task.id)
        };
        rows.push(Row {
            fold: (!sessions.is_empty()).then_some(open),
            right,
            ..Row::plain(key, 1, left)
        });
        if open {
            for agent in sessions {
                self.view.agent_rows(cx, agent, 2, Detail::Compact, rows);
            }
        }
    }
}

/// A compact effort header row for the sidebar tree: accent marker when focused, effort name,
/// short criteria count (`2/4`) or task count for Unsorted, and running slice indicator when > 0.
fn compact_effort_row(
    cx: &ViewCx,
    group: &EffortGroup,
    lead: Option<&Agent>,
    open: bool,
    focused: bool,
) -> Row {
    let theme = cx.theme;
    let closed = group.closed();
    let mut left = Vec::new();
    if focused {
        left.push(Span::styled("● ", theme.accent()));
    }
    let name = match group.effort.filter(|_| group.id != UNSORTED_EFFORT) {
        Some(effort) => effort.name.clone(),
        None => UNSORTED_EFFORT_NAME.to_owned(),
    };
    let name_style = if focused {
        theme.accent()
    } else if closed || group.id == UNSORTED_EFFORT {
        theme.dim().add_modifier(Modifier::BOLD)
    } else {
        theme.body().add_modifier(Modifier::BOLD)
    };
    left.push(Span::styled(name, name_style));
    // When folded, surface an active effort lead's attention/working state on the effort row.
    if !open && let Some(lead) = lead {
        match lead.status {
            AgentStatus::NeedsYou => {
                left.push(Span::styled(" ●", theme.fg(theme.needs_you)));
            }
            AgentStatus::Working => {
                left.push(Span::styled(" ◐", theme.fg(theme.working)));
            }
            _ => {}
        }
    }

    let running = running_slices(cx.snap, &group.tasks);
    let running_full = (running > 0)
        .then(|| Span::styled(format!(" · {running} running"), theme.fg(theme.working)));
    let running_short =
        (running > 0).then(|| Span::styled(format!(" ◐{running}"), theme.fg(theme.working)));

    let right = if group.id == UNSORTED_EFFORT {
        let n = group.tasks.len();
        let full_count = Span::styled(
            format!("{n} task{}", if n == 1 { "" } else { "s" }),
            theme.dim(),
        );
        let short_count = Span::styled(format!("{n}"), theme.dim());
        let mut versions = Vec::new();
        let mut v0 = vec![full_count.clone()];
        v0.extend(running_full.clone());
        versions.push(v0);
        if let Some(rs) = &running_short {
            versions.push(vec![short_count.clone(), rs.clone()]);
        }
        versions.push(vec![short_count]);
        versions
    } else {
        let criteria = group.effort.map_or(&[][..], |e| &e.criteria[..]);
        let met = criteria
            .iter()
            .filter(|c| c.state == CriterionState::Met)
            .count();
        let total = criteria.len();
        let criteria_span = (total > 0).then(|| {
            let style = if met == total {
                theme.fg(theme.ok)
            } else {
                theme.dim()
            };
            Span::styled(format!("{met}/{total}"), style)
        });
        let mut versions = Vec::new();
        if let Some(c) = &criteria_span {
            if let Some(rf) = &running_full {
                versions.push(vec![c.clone(), rf.clone()]);
            }
            if let Some(rs) = &running_short {
                versions.push(vec![c.clone(), rs.clone()]);
            }
            versions.push(vec![c.clone()]);
        } else if running > 0 {
            versions.push(vec![Span::styled(
                format!("{running} running"),
                theme.fg(theme.working),
            )]);
            versions.push(vec![Span::styled(
                format!("◐{running}"),
                theme.fg(theme.working),
            )]);
        }
        versions
    };

    let fold = (!group.tasks.is_empty() || lead.is_some()).then_some(open);
    Row {
        fold,
        right,
        ..Row::plain(RowKey::Effort(group.id), 0, left)
    }
}

/// A task's own sessions, the ones its row folds over. Reading mode's Ask lives in its column
/// only (ADR 0018), and subagents show under their parent.
pub(super) fn task_sessions(snap: &Snapshot, task: TaskId) -> Vec<&Agent> {
    snap.agents
        .iter()
        .filter(|a| a.task == Some(task) && a.parent.is_none() && a.kind != AgentKind::Ask)
        .collect()
}

/// A task's title: bold, or dim once done.
pub(super) fn task_title(task: &Task, theme: &Theme) -> Span<'static> {
    let style = if task.status == TaskStatus::Done {
        theme.dim()
    } else {
        theme.body().add_modifier(Modifier::BOLD)
    };
    Span::styled(task.title.clone(), style)
}

/// An agent's kind in a word, for the efforts tree's wide agent row.
fn kind_word(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Slice => "slice",
        AgentKind::Subagent { .. } => "subagent",
        AgentKind::SideChat => "side chat",
        AgentKind::Coordinator => "coordinator",
        AgentKind::EffortLead => "effort lead",
        AgentKind::Ask => "ask",
        AgentKind::Tangent => "tangent",
        AgentKind::Home => "home",
    }
}

/// Where a slice works, for the efforts tree's wide agent row: `shop-api ⎇ dovetail/name`. The
/// repo is the one whose checkout holds the worktree, or else the project's only repo; it is
/// left out when neither tells.
fn agent_place(snap: &Snapshot, agent: &Agent) -> Option<String> {
    let wt = agent.worktree.as_ref()?;
    let repos = snap.project.as_ref().map_or(&[][..], |p| &p.repos[..]);
    let repo = repos
        .iter()
        .find(|r| wt.path.starts_with(&r.path))
        .or(match repos {
            [only] => Some(only),
            _ => None,
        });
    Some(match repo {
        Some(r) => format!("{} ⎇ {}", r.name, wt.branch),
        None => format!("⎇ {}", wt.branch),
    })
}

/// Agents with an item in Needs you, mapped to their tasks. A coordinator item marks no task
/// (plan B4).
pub(crate) fn agents_waiting(snap: &Snapshot) -> HashSet<TaskId> {
    snap.inbox
        .iter()
        .filter_map(|item| snap.agents.iter().find(|a| a.id == item.agent)?.task)
        .collect()
}

/// `P0` to `P3`.
pub fn p_label(p: PLevel) -> &'static str {
    match p {
        PLevel::P0 => "P0",
        PLevel::P1 => "P1",
        PLevel::P2 => "P2",
        PLevel::P3 => "P3",
    }
}

/// Glyph for a task. Done wins; needs you is derived from the task's agents (plan B4).
pub(super) fn task_glyph(
    task: &Task,
    waiting: bool,
    theme: &Theme,
) -> (&'static str, ratatui::style::Color) {
    match task.status {
        TaskStatus::Done => ("✓", theme.ok),
        _ if waiting => ("⚠", theme.needs_you),
        TaskStatus::InProgress => ("◐", theme.working),
        _ => ("○", theme.dim),
    }
}

/// The open tasks and the live sessions, for the pane title.
pub(crate) fn counts(snap: &Snapshot) -> (usize, usize) {
    let tasks = snap
        .tasks
        .iter()
        .filter(|t| !matches!(t.status, TaskStatus::Done | TaskStatus::Archived))
        .count();
    let agents = snap
        .agents
        .iter()
        .filter(|a| a.kind.is_session() && a.status != AgentStatus::Done)
        .count();
    (tasks, agents)
}

/// Fewest characters of a status line worth showing; below this it is dropped.
const STATUS_MIN: usize = 8;

/// The status line's spans for a row, cut to fit beside `left` and the fullest right side, or
/// nothing when the pane is too narrow for even [`STATUS_MIN`] characters.
fn status_spans(
    status: &str,
    left: &[Span<'static>],
    rights: &[Vec<Span<'static>>],
    width: usize,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let right_w = rights.first().map_or(0, |r| spans_width(r) + 1);
    let room = width.saturating_sub(spans_width(left) + right_w + 2);
    if room < STATUS_MIN {
        return Vec::new();
    }
    let text = if UnicodeWidthStr::width(status) <= room {
        status.to_owned()
    } else {
        let mut cut = String::new();
        for c in status.chars() {
            if UnicodeWidthStr::width(cut.as_str()) + c.width().unwrap_or(0) + 1 > room {
                break;
            }
            cut.push(c);
        }
        format!("{}…", cut.trim_end())
    };
    vec![Span::raw("  "), Span::styled(text, theme.dim())]
}

/// A working subagent with progress shows that instead of a spinner.
fn word_is_progress(agent: &Agent) -> bool {
    matches!(
        (&agent.kind, &agent.progress),
        (AgentKind::Subagent { .. }, Some(p)) if p.summary.is_none()
    )
}

/// A working agent's spinner, as the chat's working line shows it.
struct Working {
    label: String,
    since_ms: i64,
    now_ms: i64,
}

/// Longest working label in a tree row, in cells.
const LABEL_MAX: usize = 24;
/// Longest model name in a tree row, in cells.
const MODEL_MAX: usize = 12;

/// Model and effort, dim: `  sonnet m`. Nothing for the coordinator (the usage line shows its
/// model) or while neither is known.
fn model_span(theme: &Theme, agent: &Agent, with_effort: bool) -> Option<Span<'static>> {
    if agent.kind == AgentKind::Coordinator {
        return None;
    }
    let model = agent
        .model
        .as_deref()
        .map(|m| fmt::truncate(usage::model_family(m), MODEL_MAX));
    let effort = agent
        .effort
        .filter(|_| with_effort)
        .map(usage::effort_shorthand);
    let text = [model.as_deref(), effort]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then(|| Span::styled(format!("  {text}"), theme.dim()))
}

/// An agent row's left side, its right-hand versions fullest first, and how many of those
/// carry the spinner. `with_cost` puts the session's cost at the end of the fullest versions.
fn agent_line(
    theme: &Theme,
    agent: &Agent,
    working: Option<&Working>,
    with_cost: bool,
) -> (Vec<Span<'static>>, Vec<Vec<Span<'static>>>, usize) {
    let (glyph, color) = status_glyph(agent.status, theme);
    let kind = if agent.kind.is_session() {
        "◆"
    } else {
        "◇"
    };
    let mut left = vec![
        Span::styled(glyph, theme.fg(color)),
        Span::raw(" "),
        Span::styled(kind, theme.fg(color)),
        Span::raw(" "),
        Span::styled(agent.name.clone(), theme.body()),
    ];
    match agent.permission_mode {
        // A side chat runs read-only whatever its mode shows (decided 2026-11-11).
        _ if agent.kind == AgentKind::SideChat => {
            left.push(Span::raw(" "));
            left.push(Span::styled(" read-only ", theme.badge(theme.italic)));
        }
        PermissionMode::Auto => {}
        PermissionMode::AcceptEdits => {
            left.push(Span::raw(" "));
            left.push(Span::styled(" edits ", theme.badge(theme.italic)));
        }
        PermissionMode::Manual => {
            left.push(Span::raw(" "));
            left.push(Span::styled(" manual ", theme.badge(theme.needs_you)));
        }
    }
    // Taken over (M14): native claude drives it, not Dovetail.
    if agent.lock == SessionLock::TakenOver {
        left.push(Span::raw(" "));
        left.push(Span::styled(" native ", theme.badge(theme.needs_you)));
    }
    let word_style = if agent.status == AgentStatus::NeedsYou {
        theme.fg(theme.needs_you)
    } else if agent.status == AgentStatus::Working {
        // Working reads differently from idle at a glance; the glyph itself stays still.
        theme.fg(theme.working)
    } else {
        theme.dim()
    };
    // A running subagent shows its progress instead of a status word; a narrow pane drops the
    // token count first.
    let (word, short_word) = match (&agent.kind, &agent.progress) {
        (AgentKind::Subagent { .. }, Some(p))
            if p.summary.is_none() && agent.status == AgentStatus::Working =>
        {
            let last = p.last_tool.as_deref().unwrap_or("starting");
            let short = format!("{} tools · {last}", p.tool_uses);
            let full = if p.total_tokens > 0 {
                format!("{short} · {} tok", fmt::tokens(p.total_tokens))
            } else {
                short.clone()
            };
            (
                Span::styled(full, theme.dim()),
                Span::styled(short, theme.dim()),
            )
        }
        _ => {
            let word = Span::styled(status_word(agent.status), word_style);
            (word.clone(), word)
        }
    };
    // Context fill shows for slices (Decision 22): plain, amber above 60 %, red above 80 %.
    let context = agent
        .context_pct
        .filter(|_| agent.kind == AgentKind::Slice)
        .map(|p| Span::styled(format!(" {p}%"), theme.context(p)));
    // A working slice or subagent shows the chat's spinner line in place of the status word; its
    // timer is the first thing a narrow pane drops. The coordinator keeps its word.
    let spinner = working.filter(|_| {
        agent.status == AgentStatus::Working
            && agent.kind != AgentKind::Coordinator
            && !word_is_progress(agent)
    });
    let status = |timed: bool| -> Vec<Span<'static>> {
        match spinner {
            Some(w) => {
                let time = timed.then(|| activity::elapsed(w.since_ms));
                let label = fmt::truncate(&w.label, LABEL_MAX);
                working::spinner_spans(theme, &label, time, w.now_ms)
            }
            None => vec![word.clone()],
        }
    };
    let (timed_status, plain_status) = (status(true), status(false));
    // Fullest first. A narrow pane drops the timer, then the effort, then the model, then the
    // spinner's label for the plain word (a slice keeps its context fill as long as it can), then
    // the context fill.
    let build = |status: &[Span<'static>], ctx: bool, model: Option<Span<'static>>| {
        let mut spans = status.to_vec();
        spans.extend(context.clone().filter(|_| ctx));
        spans.extend(model);
        spans
    };
    let model = |effort| model_span(theme, agent, effort);
    let word = std::slice::from_ref(&word);
    let mut right = Vec::new();
    // The cost is the first thing a narrow row drops.
    if with_cost && agent.cost_usd > 0.0 {
        let cost = Span::styled(format!("  {}", fmt::usd(agent.cost_usd)), theme.dim());
        for status in [&timed_status, &plain_status] {
            let mut spans = build(status, true, model(true));
            spans.push(cost.clone());
            right.push(spans);
        }
    }
    right.extend([
        build(&timed_status, true, model(true)),
        build(&plain_status, true, model(true)),
        build(&plain_status, true, model(false)),
        build(&plain_status, true, None),
    ]);
    // Without a spinner these four repeat the word, which is harmless.
    let spinner_versions = if spinner.is_some() { right.len() } else { 0 };
    right.extend([
        build(word, true, None),
        build(word, false, None),
        vec![short_word],
    ]);
    (left, right, spinner_versions)
}

impl Buffer for TreeBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Tree
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let (tasks, agents) = counts(cx.snap);
        let inner = pane(
            frame,
            area,
            title(
                &format!("tasks {tasks} · agents {agents}"),
                focused,
                cx.theme,
            ),
            focused,
            cx.theme,
        );
        let rows = self.rows(cx);
        self.view.draw(cx, frame, inner, &rows, focused);
        footer(
            frame,
            inner,
            &[
                "⏎ open · o fold · s status · p P-level · m move · A effort · X close · O reopen · dd archive",
                "⏎ open · o fold · s p m A · X O · dd archive",
                "⏎ open · o fold · s p m A · dd archive",
                "⏎ open · o fold · dd archive",
            ],
            cx.theme,
        );
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = self.rows(cx);
        if action == Action::TreeOpen
            && let Some(i) = self.view.resolve(&rows)
            && let RowKey::Effort(id) = rows[i].key
        {
            self.view.clear_fold(&rows[i].key);
            effects.push(Effect::OpenEffort(id));
            return true;
        }
        self.view.on_action(&rows, action, cx, effects)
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

pub(super) fn update(id: TaskId, change: TaskChange) -> Effect {
    Effect::Command(Command::Task(TaskCommand::Update {
        id,
        patch: vec![change],
    }))
}

#[cfg(test)]
mod tests {
    use dovetail_api::agents::agent::{AgentId, SessionLock, SubagentProgress};

    use super::*;

    fn text(spans: &[Span<'_>]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn subagent(status: AgentStatus, summary: Option<&str>) -> Agent {
        Agent {
            id: AgentId("coordinator:toolu_1".into()),
            name: "Background sleep task".into(),
            kind: AgentKind::Subagent { background: true },
            parent: Some(AgentId("coordinator".into())),
            task: None,
            effort_id: None,
            worktree: None,
            status,
            status_line: String::new(),
            memory_mb: None,
            cost_usd: 0.0,
            permission_mode: PermissionMode::Auto,
            context_pct: None,
            progress: Some(SubagentProgress {
                description: "Background sleep task".into(),
                last_tool: Some("Bash".into()),
                tool_uses: 2,
                summary: summary.map(str::to_owned),
                total_tokens: 17_164,
                ..SubagentProgress::default()
            }),
            last_activity_ms: 0,
            lock: SessionLock::Headless,
            model: None,
            effort: None,
            subagent_tokens: 0,
            tool: None,
            driver: dovetail_api::agents::model::DriverKind::Claude,
        }
    }

    #[test]
    fn a_running_subagent_shows_its_progress_and_drops_tokens_when_narrow() {
        let theme = Theme::default();
        let (left, right, _) =
            agent_line(&theme, &subagent(AgentStatus::Working, None), None, false);
        assert_eq!(text(&left), "◐ ◇ Background sleep task");
        assert_eq!(text(&right[0]), "2 tools · Bash · 17k tok");
        assert_eq!(text(right.last().expect("narrowest")), "2 tools · Bash");
    }

    #[test]
    fn a_finished_subagent_shows_its_status_word() {
        let theme = Theme::default();
        let (_, right, _) = agent_line(
            &theme,
            &subagent(AgentStatus::Done, Some("bg-done")),
            None,
            false,
        );
        assert_eq!(text(&right[0]), "done");
    }

    fn slice(status: AgentStatus) -> Agent {
        Agent {
            id: AgentId("slice-a".into()),
            name: "slice-a".into(),
            kind: AgentKind::Slice,
            parent: None,
            progress: None,
            status,
            context_pct: Some(41),
            model: Some("claude-sonnet-5-5".into()),
            effort: Some(dovetail_api::agents::model::ReasoningEffort::Medium),
            ..subagent(status, None)
        }
    }

    /// The right side `agent_line` picks at `width`, as `spread_fit` would.
    fn right_at(agent: &Agent, working: Option<&Working>, width: usize) -> String {
        let theme = Theme::default();
        let (left, right, _) = agent_line(&theme, agent, working, false);
        let line = spread_fit(left.clone(), &right, width);
        let all = text(&line.spans);
        let left_w = text(&left).width();
        all.chars()
            .skip(left_w.min(all.chars().count()))
            .collect::<String>()
    }

    fn working_now() -> Working {
        Working {
            label: "Dovetailing…".into(),
            since_ms: 12_000,
            now_ms: 0,
        }
    }

    #[test]
    fn a_working_slice_row_reads_status_then_context_then_model() {
        let agent = slice(AgentStatus::Working);
        let wide = right_at(&agent, Some(&working_now()), 120);
        assert!(
            wide.ends_with("⠋ Dovetailing… 12s 41%  sonnet m"),
            "{wide:?}"
        );
    }

    #[test]
    fn an_idle_slice_row_keeps_its_status_word() {
        let agent = slice(AgentStatus::Idle);
        let wide = right_at(&agent, None, 120);
        assert!(wide.ends_with("idle 41%  sonnet m"), "{wide:?}");
    }

    #[test]
    fn a_narrow_row_drops_timer_then_effort_then_model() {
        let agent = slice(AgentStatus::Working);
        let w = Some(&working_now());
        let left = text(&agent_line(&Theme::default(), &agent, None, false).0).width();
        let right = |extra: usize| right_at(&agent, w, left + extra).trim().to_owned();
        assert_eq!(right(34), "⠋ Dovetailing… 12s 41%  sonnet m");
        assert_eq!(right(30), "⠋ Dovetailing… 41%  sonnet m");
        assert_eq!(right(28), "⠋ Dovetailing… 41%  sonnet");
        assert_eq!(right(19), "⠋ Dovetailing… 41%");
        assert_eq!(right(15), "working 41%");
        assert_eq!(right(8), "working");
    }

    #[test]
    fn unknown_model_and_effort_are_left_out() {
        let mut agent = slice(AgentStatus::Idle);
        agent.effort = None;
        assert!(right_at(&agent, None, 120).ends_with("idle 41%  sonnet"));
        agent.model = None;
        assert!(right_at(&agent, None, 120).ends_with("idle 41%"));
    }

    #[test]
    fn the_coordinator_row_shows_no_model() {
        let mut agent = slice(AgentStatus::Idle);
        agent.kind = AgentKind::Coordinator;
        agent.context_pct = None;
        assert_eq!(right_at(&agent, None, 120).trim(), "idle");
        agent.status = AgentStatus::Working;
        assert_eq!(
            right_at(&agent, Some(&working_now()), 120).trim(),
            "working"
        );
    }
}
