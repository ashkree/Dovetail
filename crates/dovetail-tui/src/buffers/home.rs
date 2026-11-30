//! The home screen (`docs/plan/home-screen.md`): a dovetail joint and the word over the recent
//! projects and a few one-key actions, centred in the main region. It shows on launch outside a
//! project and on `<leader>h` / `:home`. It only reads the snapshot; what its rows do goes out as
//! effects, through the same actions the rest of the app uses.

use dovetail_api::activity::status::UNREGISTERED_WARNING;
use dovetail_api::tracking::project::ProjectId;
use jiff::Timestamp;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::{Buffer, Effect, ViewCx, footer, pane, title};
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

/// One row of the home screen.
#[derive(Debug, Clone, PartialEq)]
enum Row {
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

/// The home screen's state: which row the cursor is on.
#[derive(Debug, Default)]
pub struct HomeBuffer {
    cursor: usize,
}

impl HomeBuffer {
    fn rows(cx: &ViewCx) -> Vec<Row> {
        let mut rows: Vec<Row> = project_items(cx.snap, cx.theme)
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
            .take(RECENT)
            .collect();
        let unregistered = cx
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        rows.extend(
            HOME_ACTIONS
                .iter()
                .filter(|(_, action)| unregistered || *action != Action::RegisterProject)
                .map(|&(key, action)| Row::Action { key, action }),
        );
        rows
    }

    fn run_row(row: &Row, effects: &mut Vec<Effect>) {
        effects.push(match row {
            Row::Project { id, .. } => Effect::OpenProject(id.clone()),
            Row::Action { action, .. } => Effect::Run(*action),
        });
    }
}

/// What a home action row says.
fn label(action: Action) -> &'static str {
    match action {
        Action::RegisterProject => "Add this folder as a project",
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

impl Buffer for HomeBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Home
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let inner = pane(frame, area, title("home", focused, theme), focused, theme);
        let rows = Self::rows(cx);
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        let width = usize::from(inner.width);

        // The block of rows, its widest line deciding where the left edge goes.
        let projects = rows
            .iter()
            .filter(|r| matches!(r, Row::Project { .. }))
            .count();
        let name_w = rows
            .iter()
            .filter_map(|r| match r {
                Row::Project { name, .. } => Some(name.width()),
                Row::Action { .. } => None,
            })
            .max()
            .unwrap_or(0);
        let mut body: Vec<Line> = Vec::new();
        let mut digit = 0;
        for (i, row) in rows.iter().enumerate() {
            if i == 0 && projects > 0 {
                body.push(Line::from(Span::styled("Recent projects", theme.dim())));
            }
            if i == projects {
                if projects > 0 {
                    body.push(Line::default());
                }
                body.push(Line::from(Span::styled("Actions", theme.dim())));
            }
            let marker = if focused && i == self.cursor {
                Span::styled("▸ ", theme.fg(theme.focus))
            } else {
                Span::raw("  ")
            };
            let line = match row {
                Row::Project {
                    glyph,
                    name,
                    folder,
                    ..
                } => {
                    digit += 1;
                    Line::from(vec![
                        marker,
                        Span::styled(format!("{digit}  "), theme.accent()),
                        Span::styled(format!("{glyph} "), theme.dim()),
                        Span::styled(format!("{name:<name_w$}  "), theme.body()),
                        Span::styled(folder.clone(), theme.dim()),
                    ])
                }
                Row::Action { key, action } => Line::from(vec![
                    marker,
                    Span::styled(format!("{key}  "), theme.accent()),
                    Span::styled(label(*action), theme.body()),
                ]),
            };
            body.push(line);
        }
        let body_w = body.iter().map(Line::width).max().unwrap_or(0);

        // The full header when it fits above the rows with a blank line between; else one line.
        let height = usize::from(inner.height);
        let joint_w = JOINT[0].width();
        let full = width >= joint_w && height >= JOINT.len() + 3 + body.len() + 2;
        let mut lines: Vec<Line> = Vec::new();
        if full {
            for row in JOINT {
                lines.push(joint_line(&centred(row, width), cx));
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                centred(WORD, width),
                theme.accent(),
            )));
            lines.push(Line::from(Span::styled(
                centred(&date(cx), width),
                theme.dim(),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                centred(SMALL_HEADER, width),
                theme.accent(),
            )));
        }
        lines.push(Line::default());
        let left = " ".repeat(width.saturating_sub(body_w) / 2);
        lines.extend(body.into_iter().map(|mut line| {
            line.spans.insert(0, Span::raw(left.clone()));
            line
        }));

        // Centred top to bottom, leaving the footer row free.
        let top = height.saturating_sub(lines.len() + 1) / 2;
        let area = Rect {
            y: inner.y + top as u16,
            height: inner.height.saturating_sub(top as u16),
            ..inner
        };
        frame.render_widget(Paragraph::new(lines), area);
        footer(
            frame,
            inner,
            &[
                "j/k move · ⏎ open · 1-9 project · Esc back",
                "⏎ open · Esc back",
            ],
            theme,
        );
    }

    fn on_action(&mut self, action: Action, cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let rows = Self::rows(cx);
        let last = rows.len().saturating_sub(1);
        match action {
            Action::MoveDown => self.cursor = (self.cursor + 1).min(last),
            Action::MoveUp => self.cursor = self.cursor.saturating_sub(1),
            Action::GoTop => self.cursor = 0,
            Action::GoBottom => self.cursor = last,
            Action::HomeOpen => {
                if let Some(row) = rows.get(self.cursor) {
                    Self::run_row(row, effects);
                }
            }
            other => {
                let Some(n) = other.home_project() else {
                    return false;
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
