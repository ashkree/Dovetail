//! The home screen, the chat-first greeter (`docs/plan/chat-greeter.md`, Stage 3): two columns.
//! The left one is the Home chat: until the first message it is a joint, the word and a composer
//! centred in the column; after it, the transcript with the usual chat bar below. The right one
//! lists what waits for the user in every project (`Needs you`), the recent projects (`1`-`9`)
//! and a few one-key actions. It shows on launch outside a project, on a bare `dvtl`, and on
//! `<leader>h` / `:home`. It only reads the snapshot; what its rows do goes out as effects,
//! through the same actions the rest of the app uses.

use dovetail_api::activity::status::UNREGISTERED_WARNING;
use dovetail_api::agents::agent::AgentId;
use dovetail_api::tracking::project::ProjectId;
use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::{Buffer, ConversationBuffer, Effect, ViewCx, footer, pane, title};
use crate::fmt;
use crate::keymap::Action;
use crate::keymap::HOME_ACTIONS;
use crate::layout::region::BufferKind;
use crate::overlay::switcher::{SwitchKey, is_tangents, project_items};

/// The joint: the top board's tails (`▓`) flare down into the bottom board's pins (`░`).
const JOINT: [&str; 5] = [
    "▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓",
    "░░░░▓▓▓▓░░░░░░░░▓▓▓▓░░░░░░░░▓▓▓▓░░░░",
    "░░░▓▓▓▓▓▓░░░░░░▓▓▓▓▓▓░░░░░░▓▓▓▓▓▓░░░",
    "░░▓▓▓▓▓▓▓▓░░░░▓▓▓▓▓▓▓▓░░░░▓▓▓▓▓▓▓▓░░",
    "░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░",
];

/// The word under the joint.
const WORD: &str = "d o v e t a i l";

/// The header when the full one does not fit.
const SMALL_HEADER: &str = "▓░ dovetail";

/// How many recent projects the screen lists (one per digit key).
const RECENT: usize = 9;

/// How many cross-project Needs you items the screen lists.
const NEEDS_YOU: usize = 5;

/// The screen is two columns from this width; narrower, the right column stacks under the left.
const TWO_COLUMNS: u16 = 90;

/// The widest the empty-state composer grows.
const COMPOSER_WIDTH: u16 = 76;

/// The Home agent's id.
pub fn home_agent() -> AgentId {
    AgentId(dovetail_api::agent::HOME_AGENT.into())
}

/// Whether Home's chat has no transcript yet: the screen then shows the centred composer.
pub fn chat_is_empty(snap: &dovetail_api::Snapshot) -> bool {
    snap.conversations
        .get(&home_agent())
        .is_none_or(|t| t.entries.is_empty())
}

/// Which column has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeSide {
    /// The chat.
    #[default]
    Left,
    /// Needs you, recent projects and actions.
    Right,
}

/// One row of the home screen.
#[derive(Debug, Clone, PartialEq)]
enum Row {
    /// Something waiting on the user in a project (it opens the project).
    NeedsYou {
        id: ProjectId,
        project: String,
        summary: String,
    },
    /// A recent project: its digit, glyph, name and folder.
    Project {
        id: ProjectId,
        glyph: &'static str,
        name: String,
        folder: String,
    },
    /// A one-key action.
    Action { key: &'static str, action: Action },
}

/// The home screen's state: which column has the keys, the right column's cursor and the chat.
pub struct HomeBuffer {
    side: HomeSide,
    cursor: usize,
    chat: ConversationBuffer,
}

impl Default for HomeBuffer {
    fn default() -> Self {
        Self {
            side: HomeSide::Left,
            cursor: 0,
            chat: ConversationBuffer::for_home(),
        }
    }
}

impl HomeBuffer {
    /// The column with the keys.
    pub fn side(&self) -> HomeSide {
        self.side
    }

    /// Gives the keys to a column.
    pub fn set_side(&mut self, side: HomeSide) {
        self.side = side;
    }

    /// The Home chat, with its chat bar.
    pub fn conversation(&self) -> &ConversationBuffer {
        &self.chat
    }

    /// The Home chat, with its chat bar.
    pub fn conversation_mut(&mut self) -> &mut ConversationBuffer {
        &mut self.chat
    }

    fn rows(cx: &ViewCx) -> Vec<Row> {
        let mut rows: Vec<Row> = cx
            .snap
            .cross_project_needs_you
            .iter()
            .take(NEEDS_YOU)
            .map(|item| Row::NeedsYou {
                id: item.project_id.clone(),
                project: item.project_name.clone(),
                summary: item.summary.clone(),
            })
            .collect();
        rows.extend(
            project_items(cx.snap, cx.theme)
                .into_iter()
                .filter_map(|item| {
                    let SwitchKey::Project(id) = item.key else {
                        return None;
                    };
                    let project = cx.snap.projects.iter().find(|p| p.id == id)?;
                    (!is_tangents(project)).then(|| Row::Project {
                        id,
                        glyph: item.glyph,
                        name: item.label,
                        folder: home_relative(&item.detail),
                    })
                })
                .take(RECENT),
        );
        rows.extend(
            HOME_ACTIONS
                .iter()
                .map(|&(key, action)| Row::Action { key, action }),
        );
        rows
    }

    fn run_row(row: &Row, effects: &mut Vec<Effect>) {
        effects.push(match row {
            Row::NeedsYou { id, .. } | Row::Project { id, .. } => Effect::OpenProject(id.clone()),
            Row::Action { action, .. } => Effect::Run(*action),
        });
    }
}

/// What a home action row says; `unregistered`: the open folder is not a project yet.
fn label(action: Action, unregistered: bool) -> &'static str {
    match action {
        Action::RegisterProject if unregistered => "Add this folder as a project",
        Action::RegisterProject => "Add a project",
        Action::NewProject => "New research project",
        Action::SwitchProject => "All projects",
        Action::FocusCoordinator => "Chat with the coordinator",
        Action::ShowKeys => "Keys",
        Action::Quit => "Quit",
        other => other.describe(),
    }
}

/// `~/…` for a path under `$HOME`; anything else as it is.
fn home_relative(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}

/// `Sunday 30 November`, in the UI's time zone.
fn date(cx: &ViewCx) -> String {
    Timestamp::from_millisecond(cx.now_ms)
        .map(|ts| ts.to_zoned(cx.tz.clone()).strftime("%A %-d %B").to_string())
        .unwrap_or_default()
}

/// `text` padded on the left to sit in the middle of `width` columns.
fn centred(text: &str, width: usize) -> String {
    let pad = width.saturating_sub(text.width()) / 2;
    format!("{}{text}", " ".repeat(pad))
}

impl HomeBuffer {
    /// The right column's lines: Needs you, then the recent projects, then the actions, with the
    /// cursor's row marked while the column has the keys.
    fn right_lines(
        &self,
        cx: &ViewCx,
        rows: &[Row],
        width: usize,
        active: bool,
    ) -> Vec<Line<'static>> {
        let theme = cx.theme;
        let name_w = rows
            .iter()
            .filter_map(|r| match r {
                Row::Project { name, .. } => Some(name.width()),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let mut lines: Vec<Line> = Vec::new();
        let marker = |i: usize| {
            if active && i == self.cursor {
                Span::styled("▸ ", theme.fg(theme.focus))
            } else {
                Span::raw("  ")
            }
        };
        let mut digit = 0;
        let needs = rows
            .iter()
            .filter(|r| matches!(r, Row::NeedsYou { .. }))
            .count();
        lines.push(Line::from(Span::styled("Needs you", theme.dim())));
        if needs == 0 {
            lines.push(Line::from(Span::styled("  nothing waiting", theme.dim())));
        }
        let mut seen_project = false;
        let mut seen_action = false;
        let unregistered = cx
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        for (i, row) in rows.iter().enumerate() {
            match row {
                Row::NeedsYou {
                    project, summary, ..
                } => {
                    let room = width.saturating_sub(2 + project.width() + 3);
                    lines.push(Line::from(vec![
                        marker(i),
                        Span::styled(project.clone(), theme.accent()),
                        Span::styled(" · ", theme.dim()),
                        Span::styled(fmt::truncate(summary, room), theme.body()),
                    ]));
                }
                Row::Project {
                    glyph,
                    name,
                    folder,
                    ..
                } => {
                    if !seen_project {
                        seen_project = true;
                        lines.push(Line::default());
                        lines.push(Line::from(Span::styled("Recent projects", theme.dim())));
                    }
                    digit += 1;
                    let room = width.saturating_sub(2 + 3 + 2 + name_w + 2);
                    lines.push(Line::from(vec![
                        marker(i),
                        Span::styled(format!("{digit}  "), theme.accent()),
                        Span::styled(format!("{glyph} "), theme.dim()),
                        Span::styled(format!("{name:<name_w$}  "), theme.body()),
                        Span::styled(fmt::truncate(folder, room), theme.dim()),
                    ]));
                }
                Row::Action { key, action } => {
                    if !seen_action {
                        seen_action = true;
                        lines.push(Line::default());
                        lines.push(Line::from(Span::styled("Actions", theme.dim())));
                    }
                    lines.push(Line::from(vec![
                        marker(i),
                        Span::styled(format!("{key}  "), theme.accent()),
                        Span::styled(label(*action, unregistered), theme.body()),
                    ]));
                }
            }
        }
        lines
    }

    /// The right column: a pane around [`right_lines`](Self::right_lines).
    fn render_right(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let active = focused && self.side == HomeSide::Right;
        let inner = pane(frame, area, title("projects", active, theme), active, theme);
        let rows = Self::rows(cx);
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        let lines = self.right_lines(cx, &rows, usize::from(inner.width), active);
        frame.render_widget(Paragraph::new(lines), inner);
        footer(
            frame,
            inner,
            &[
                "j/k move · ⏎ open · 1-9 project · ⇥ chat · Esc back",
                "⏎ open · ⇥ chat · Esc back",
            ],
            theme,
        );
    }

    /// The left column before the first message: the joint and the word, then the composer, all
    /// centred in the column.
    fn render_empty(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let width = area.width.min(COMPOSER_WIDTH);
        let bar_h = self.chat.bar_height(width, area.height);
        let full =
            width >= JOINT[0].width() as u16 && area.height >= bar_h + JOINT.len() as u16 + 5;
        let head_h = if full { JOINT.len() as u16 + 3 } else { 1 };
        // The header, a blank row, the composer: centred as a block, the header dropped first
        // when there is no room for it.
        let (head_h, gap) = if area.height > bar_h + head_h {
            (head_h, 1)
        } else {
            (0, 0)
        };
        let block = head_h + gap + bar_h;
        let top = area.y + area.height.saturating_sub(block) / 2;
        let w = usize::from(area.width);
        if head_h > 0 {
            let mut lines: Vec<Line> = Vec::new();
            if full {
                lines.extend(JOINT.iter().map(|row| joint_line(&centred(row, w), cx)));
                lines.push(Line::default());
                lines.push(Line::from(Span::styled(centred(WORD, w), theme.accent())));
                lines.push(Line::from(Span::styled(centred(&date(cx), w), theme.dim())));
            } else {
                lines.push(Line::from(Span::styled(
                    centred(SMALL_HEADER, w),
                    theme.accent(),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines),
                Rect {
                    y: top,
                    height: head_h,
                    ..area
                },
            );
        }
        let bar = Rect {
            x: area.x + (area.width - width) / 2,
            y: top + head_h + gap,
            width,
            height: bar_h,
        };
        let typing = focused && self.side == HomeSide::Left && self.chat.is_chatting();
        self.chat.render_bar(frame, bar, typing, "dovetail", theme);
    }

    /// The left column: the centred composer while the chat is empty, else the transcript with
    /// its chat bar.
    fn render_left(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        if chat_is_empty(cx.snap) {
            self.render_empty(cx, frame, area, focused);
        } else {
            self.chat.show(home_agent());
            let on = focused && self.side == HomeSide::Left;
            self.chat.render(cx, frame, area, on);
        }
    }
}

impl Buffer for HomeBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Home
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let rows = Self::rows(cx);
        if area.width >= TWO_COLUMNS {
            let right_w = (area.width / 3).clamp(36, 52);
            let left = Rect {
                width: area.width - right_w,
                ..area
            };
            let right = Rect {
                x: left.right(),
                width: right_w,
                ..area
            };
            self.render_left(cx, frame, left, focused);
            self.render_right(cx, frame, right, focused);
        } else {
            // Narrow: the chat on top, the lists under it, as tall as their rows need.
            let want = self
                .right_lines(cx, &rows, usize::from(area.width), false)
                .len() as u16
                + 3;
            let right_h = want.min(area.height / 2);
            let left = Rect {
                height: area.height - right_h,
                ..area
            };
            let right = Rect {
                y: left.bottom(),
                height: right_h,
                ..area
            };
            self.render_left(cx, frame, left, focused);
            self.render_right(cx, frame, right, focused);
        }
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = Self::rows(cx);
        let last = rows.len().saturating_sub(1);
        match action {
            Action::MoveDown | Action::MoveUp | Action::GoTop | Action::GoBottom
                if self.side == HomeSide::Left =>
            {
                return self.chat.on_action(action, cx, effects);
            }
            Action::PageDown | Action::PageUp if self.side == HomeSide::Left => {
                return self.chat.on_action(action, cx, effects);
            }
            Action::MoveDown => self.cursor = (self.cursor + 1).min(last),
            Action::MoveUp => self.cursor = self.cursor.saturating_sub(1),
            Action::GoTop => self.cursor = 0,
            Action::GoBottom => self.cursor = last,
            // Enter opens the row under the cursor, which is only visible in the right column.
            Action::HomeOpen if self.side == HomeSide::Left => {}
            Action::HomeOpen => {
                if let Some(row) = rows.get(self.cursor) {
                    Self::run_row(row, effects);
                }
            }
            other => {
                let Some(n) = other.home_project() else {
                    // The transcript's own keys (turn jumps, folds, copy) while it has the keys.
                    return self.side == HomeSide::Left && self.chat.on_action(other, cx, effects);
                };
                match rows
                    .iter()
                    .filter(|r| matches!(r, Row::Project { .. }))
                    .nth(n)
                {
                    Some(row) => Self::run_row(row, effects),
                    None => effects.push(Effect::Note(format!("no recent project {}", n + 1))),
                }
            }
        }
        true
    }

    fn search_rows(&self, cx: &ViewCx) -> Vec<String> {
        self.chat.search_rows(cx)
    }

    fn current_row(&self, cx: &ViewCx) -> usize {
        self.chat.current_row(cx)
    }

    fn goto_row(&mut self, row: usize, cx: &ViewCx, effects: &mut Vec<Effect>) {
        self.chat.goto_row(row, cx, effects);
    }
}

/// One line of the joint: tails in the accent colour, pins dim.
fn joint_line(text: &str, cx: &ViewCx) -> Line<'static> {
    let tail: Style = cx.theme.accent();
    let pin: Style = cx.theme.dim();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut style = None;
    for c in text.chars() {
        let s = match c {
            '▓' => tail,
            _ => pin,
        };
        if style.is_some_and(|prev| prev != s) {
            spans.push(Span::styled(std::mem::take(&mut run), style.unwrap_or(pin)));
        }
        style = Some(s);
        run.push(c);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, style.unwrap_or(pin)));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_joint_is_one_width_and_its_tails_flare_into_the_pins() {
        let widths: Vec<usize> = JOINT.iter().map(|r| r.width()).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
        let tails = |row: &str| row.chars().filter(|c| *c == '▓').count();
        // Wider at every row down: a dovetail, not a box joint.
        assert!(tails(JOINT[1]) < tails(JOINT[2]) && tails(JOINT[2]) < tails(JOINT[3]));
    }

    #[test]
    fn paths_under_home_are_shown_with_a_tilde() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            return;
        }
        assert_eq!(home_relative(&format!("{home}/src/a")), "~/src/a");
        assert_eq!(home_relative(&format!("{home}x/a")), format!("{home}x/a"));
        assert_eq!(home_relative("/srv/a"), "/srv/a");
    }
}
