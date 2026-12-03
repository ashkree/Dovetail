//! Drawing: the screens bar, the regions, the status bar, the prompt row and the overlays.

use dovetail_api::{
    activity::status::UNREGISTERED_WARNING,
    agents::agent::AgentId,
    agents::model::DriverKind,
    tracking::effort::{CriterionState, Effort, UNSORTED_EFFORT},
};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::App;
use super::overlay::{Overlay, Purpose};

use crate::buffers::{self, InputTarget, ViewCx, spread_fit};
use crate::chrome::usage;
use crate::keymap::Key;
use crate::keymap::help;
use crate::keymap::mode::Mode;
use crate::layout::region::{BufferKind, RegionId, full_screen, layout, reading_layout};
use crate::layout::tabs;
use crate::overlay::switcher;

impl App {
    /// Draws the whole screen.
    pub fn draw(&mut self, frame: &mut Frame) {
        let prompting = self.input.is_some() || self.confirm.is_some();
        // Each conversation says again, as it draws, whether a spinner is on screen.
        self.buffers.conversation.clear_working();
        self.buffers.tree.clear_working();
        self.buffers.efforts.clear_working();
        self.buffers.panel.conversation_mut().clear_working();
        self.buffers.ask.conversation_mut().clear_working();
        if self.reading_mode() {
            self.draw_reading(frame, prompting);
            return;
        }
        let screen = frame.area();
        let home = self.regions.buffer(RegionId::Main) == BufferKind::Home;
        let areas = if home {
            full_screen(screen, prompting)
        } else {
            // Focus mode gives the conversation the whole width and hides the tab row.
            let full = self.focus_mode;
            let mut areas = layout(screen, prompting, !full);
            if full {
                areas = areas.focused();
            }
            areas
        };
        self.draw_tabs(frame, areas.tabs);
        let cx = ViewCx {
            snap: &self.snap,
            theme: &self.theme,
            now_ms: self.now_ms,
            tz: &self.tz,
            activity: &self.activity,
            focused_effort: self.focused_effort,
        };
        for (region, area) in [
            (RegionId::SideTop, areas.side_top),
            (RegionId::SideBottom, areas.side_bottom),
            (RegionId::Main, areas.main),
        ] {
            if area.width == 0 {
                continue;
            }
            let focused = self.regions.focus() == region;
            let kind = self.regions.buffer(region);
            let render_area = if region == RegionId::Main && kind == BufferKind::Conversation {
                self.draw_effort_strip(frame, area)
            } else {
                area
            };
            self.buffers
                .get_mut(kind)
                .render(&cx, frame, render_area, focused);
        }
        self.draw_status(frame, areas.status);
        if let Some(area) = areas.prompt {
            self.draw_prompt(frame, area);
        }
        self.draw_which_key(frame, areas.status);
        self.draw_overlay(frame);
    }

    /// Reading mode: library, reading column and Ask, between the header and the status bar.
    fn draw_reading(&mut self, frame: &mut Frame, prompting: bool) {
        let areas = reading_layout(frame.area(), prompting);
        self.draw_tabs(frame, areas.tabs);
        let cx = ViewCx {
            snap: &self.snap,
            theme: &self.theme,
            now_ms: self.now_ms,
            tz: &self.tz,
            activity: &self.activity,
            focused_effort: self.focused_effort,
        };
        for region in RegionId::READING {
            let area = areas.of(region);
            if area.width == 0 {
                continue;
            }
            let focused = self.regions.focus() == region;
            let kind = self.regions.buffer(region);
            let render_area = if region == RegionId::Main && kind == BufferKind::Conversation {
                self.draw_effort_strip(frame, area)
            } else {
                area
            };
            self.buffers
                .get_mut(kind)
                .render(&cx, frame, render_area, focused);
        }
        self.draw_status(frame, areas.status);
        if let Some(area) = areas.prompt {
            self.draw_prompt(frame, area);
        }
        self.draw_which_key(frame, areas.status);
        self.draw_overlay(frame);
    }

    /// The which-key popup, while a half-typed sequence waits (task #19): bottom-right, above the
    /// status bar, listing what can come next.
    fn draw_which_key(&self, frame: &mut Frame, status: Rect) {
        let rows = self.which_key();
        if !rows.is_empty() {
            let pending = pending_label(self.resolver.pending());
            help::render_which_key(frame, status, &pending, &rows, &self.theme);
        }
    }

    /// The picker or quick-capture box, floating over everything else.
    fn draw_overlay(&self, frame: &mut Frame) {
        let screen = frame.area();
        match &self.overlay {
            Some(Overlay::Picker(picker, purpose)) => {
                let width = picker_preview_width(screen);
                let (title, lines) = match (picker.selected(), purpose) {
                    (Some(item), Purpose::Browse) => {
                        switcher::browse_preview(&self.snap, &item.key, width, &self.theme)
                    }
                    (Some(item), _) => {
                        switcher::preview(&self.snap, &item.key, width, &self.theme, &self.tz)
                    }
                    (None, _) => ("Preview", Vec::new()),
                };
                picker.render(frame, screen, &self.theme, title, &lines);
            }
            Some(Overlay::Keys(picker)) => {
                let lines = picker
                    .selected()
                    .map(|item| {
                        help::keys_preview(&self.keymap, &self.scopes(), item.key, &self.theme)
                    })
                    .unwrap_or_default();
                picker.render(frame, screen, &self.theme, "Keys", &lines);
            }
            Some(Overlay::CommandPalette(palette)) => {
                let width = picker_preview_width(screen);
                let lines = palette.preview(&self.keymap, &self.scopes(), width, &self.theme);
                palette
                    .picker()
                    .render(frame, screen, &self.theme, "Command", &lines);
            }
            Some(Overlay::Profile { picker, path, .. }) => {
                let width = picker_preview_width(screen);
                let lines = picker
                    .selected()
                    .map(|item| {
                        switcher::profile_preview(item.key.as_deref(), path, width, &self.theme)
                    })
                    .unwrap_or_default();
                picker.render(frame, screen, &self.theme, "Profile", &lines);
            }
            Some(Overlay::Capture(capture)) => capture.render(frame, screen, &self.theme),
            Some(Overlay::Mcp(menu)) => {
                let width = picker_preview_width(screen);
                let (lines, cursor) = menu.preview_with_cursor(width, &self.theme);
                menu.picker().render_with_cursor(
                    frame,
                    screen,
                    &self.theme,
                    "Server",
                    &lines,
                    cursor,
                );
            }
            Some(Overlay::Usage(menu)) => {
                let width = picker_preview_width(screen);
                let lines = menu.preview(width, self.now_ms, &self.tz, &self.theme);
                menu.picker()
                    .render(frame, screen, &self.theme, "Limits", &lines);
            }
            Some(Overlay::Model(menu)) => {
                let width = picker_preview_width(screen);
                let lines = menu.preview(width, &self.theme);
                menu.picker()
                    .render(frame, screen, &self.theme, "Model", &lines);
            }
            Some(Overlay::Confirm(confirm)) => confirm.render(frame, screen, &self.theme),
            None => {}
        }
    }

    /// The screens bar (task #20), boxed like the other regions; the tab table and its marking
    /// live in [`tabs`].
    fn draw_tabs(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let inner = buffers::pane(
            frame,
            area,
            buffers::title("screens", false, &self.theme),
            false,
            &self.theme,
        );
        let view = tabs::ViewState {
            main: self.regions.buffer(RegionId::Main),
            reading: self.reading_mode(),
            research_list: matches!(
                &self.overlay,
                Some(Overlay::Picker(picker, Purpose::Open)) if picker.title() == "Research"
            ),
        };
        let spans = tabs::spans(&view, &self.theme, usize::from(inner.width));
        frame.render_widget(Paragraph::new(Line::from(spans)), inner);
    }

    fn draw_status(&self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let theme = &self.theme;
        let badge_color = match self.mode {
            Mode::Normal => theme.mode_normal,
            Mode::Insert => theme.mode_insert,
            Mode::Command => theme.mode_command,
        };
        let snap = &self.snap;
        let mut left = vec![
            Span::styled(
                format!(" {} ", self.mode_label()),
                theme
                    .badge(badge_color)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "  {}",
                    snap.project
                        .as_ref()
                        .map_or("no project", |p| p.name.as_str())
                ),
                theme.body(),
            ),
        ];
        // A long command (:handoff, :upgrade) shows its spinner next to the mode badge,
        // where the bar clips last.
        if let Some((busy, ran)) = self.activity.busy(self.now_ms) {
            let mut spans = vec![Span::raw("  ")];
            spans.extend(crate::render::working::busy_spans(
                theme,
                busy,
                ran,
                self.now_ms,
            ));
            left.splice(1..1, spans);
        }
        if self.reading_mode() {
            left.push(Span::raw("  "));
            left.push(Span::styled(
                " READING ",
                theme
                    .badge(theme.cite)
                    .add_modifier(ratatui::style::Modifier::BOLD),
            ));
            if let Some(cite) = self.buffers.reader.citation_label() {
                left.push(Span::styled(format!(" {cite}"), theme.fg(theme.cite)));
            }
        }
        if !self.resolver.pending().is_empty() {
            left.push(Span::styled(
                format!("  {} …", pending_label(self.resolver.pending())),
                theme.fg(theme.italic),
            ));
        }
        if let Some(warning) = snap
            .warnings
            .iter()
            .find(|w| w.id.0 != UNREGISTERED_WARNING)
        {
            left.push(Span::styled(
                format!("  ⚠ {}", warning.text),
                theme.fg(theme.needs_you),
            ));
        }
        let rights = match &self.note {
            Some(note) => vec![vec![Span::styled(note.clone(), theme.fg(theme.needs_you))]],
            None => self.status_rights(),
        };
        frame.render_widget(
            Paragraph::new(spread_fit(left, &rights, usize::from(area.width))),
            area,
        );
    }

    /// The right of the status bar: the not-a-project warning (when it applies) and the usage
    /// line with the context fill, each in versions from fullest to shortest.
    fn status_rights(&self) -> Vec<Vec<Span<'static>>> {
        let theme = &self.theme;
        let snap = &self.snap;
        let in_view = self
            .buffers
            .conversation
            .agent()
            .and_then(|id| snap.agents.iter().find(|a| &a.id == id));
        let context_pct = self
            .coordinator()
            .and_then(|id| snap.agents.iter().find(|a| a.id == id))
            .and_then(|a| a.context_pct);
        let is_agy = in_view.is_some_and(|a| a.driver == DriverKind::Agy);
        let (profile, limits) = if is_agy {
            (None, self.active_usage_limits())
        } else {
            (snap.profile.as_deref(), snap.usage.clone())
        };

        // Task #16: the project's profile (ADR 0009), the model of the conversation in view and
        // the profile's usage limits.
        let usage = usage::variants(
            &limits,
            &usage::Lead {
                profile,
                model: in_view.and_then(|a| a.model.as_deref()),
                effort: in_view.and_then(|a| a.effort),
                context_pct,
            },
            self.now_ms,
            &self.tz,
            theme,
        );
        if !snap.warnings.iter().any(|w| w.id.0 == UNREGISTERED_WARNING) {
            return usage;
        }
        let warnings = [
            "⚠ not a Dovetail project yet: :project add keeps it ",
            "⚠ not a project yet ",
        ]
        .map(|text| vec![Span::styled(text, theme.fg(theme.needs_you))]);
        // Every warning version with every usage version: the usage shortens through all of its
        // versions before the warning shortens.
        if usage.is_empty() {
            return warnings.into();
        }
        warnings
            .iter()
            .flat_map(|w| {
                usage.iter().map(move |u| {
                    let mut both = w.clone();
                    both.extend(u.iter().cloned());
                    both
                })
            })
            .collect()
    }

    /// Mode label for the status bar; while chatting it names the agent (as in the mocks).
    fn mode_label(&self) -> String {
        match (self.mode, self.chat_view().agent()) {
            (Mode::Insert, Some(agent)) if self.chat_view().is_chatting() => {
                format!("INSERT · {}", self.agent_name(agent))
            }
            (mode, _) => mode.label().to_string(),
        }
    }

    fn draw_prompt(&self, frame: &mut Frame, area: Rect) {
        let theme = &self.theme;
        if let Some(confirm) = &self.confirm {
            let line = Line::from(vec![
                Span::styled(confirm.prompt.clone(), theme.fg(theme.needs_you)),
                // A three-way question names its keys in the prompt itself.
                Span::styled(
                    if confirm.otherwise.is_some() {
                        ""
                    } else {
                        " (y/n)"
                    },
                    theme.dim(),
                ),
            ]);
            frame.render_widget(Paragraph::new(line), area);
            return;
        }
        let Some(input) = &self.input else { return };
        let label = match &input.target {
            InputTarget::Command => ":".to_string(),
            InputTarget::CommandArg { label, .. } => (*label).to_string(),
            InputTarget::Prompt(agent) => format!("message to {} › ", self.agent_name(agent)),
            InputTarget::Reason(_) => "deny reason › ".into(),
            InputTarget::Reply(_) => "reply › ".into(),
            InputTarget::Title(_) => "title › ".into(),
            InputTarget::SliceName => "slice name › ".into(),
            InputTarget::SideChatQuestion => "side chat › ".into(),
            InputTarget::TangentQuestion => "tangent › ".into(),
            InputTarget::SliceBrief(name) => format!("brief for {name} › "),
            InputTarget::Search => "/".into(),
            InputTarget::Decision(_) => "decision › ".into(),
            InputTarget::EffortGoal(_) => "goal › ".into(),
            InputTarget::CriterionText(_) => "criterion › ".into(),
            InputTarget::CriterionReturnReason(_) => "return reason (optional) › ".into(),
        };
        let used = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;
        let line = Line::from(vec![
            Span::styled(label, theme.accent()),
            Span::styled(input.line.text().to_string(), theme.body()),
        ]);
        frame.render_widget(Paragraph::new(line), area);
        let typed = unicode_width::UnicodeWidthStr::width(input.line.before_cursor()) as u16;
        frame.set_cursor_position(Position::new(
            (area.x + used + typed).min(area.x + area.width.saturating_sub(1)),
            area.y,
        ));
    }

    /// Draws the compact 1–2 line effort-switch strip at the top of `RegionId::Main` above the
    /// conversation when enabled for a non-`Unsorted` focused effort, returning the remaining area.
    fn draw_effort_strip(&self, frame: &mut Frame, area: Rect) -> Rect {
        if !self.show_effort_strip || area.height < 8 || area.width < 8 {
            return area;
        }
        let Some(effort) = self
            .focused_effort
            .filter(|id| *id != UNSORTED_EFFORT)
            .and_then(|id| self.snap.efforts.iter().find(|e| e.id == id))
        else {
            return area;
        };
        let pad_x = area.x.saturating_add(1);
        let pad_w = area.width.saturating_sub(2);
        let lines = effort_strip_lines(effort, usize::from(pad_w), &self.theme);
        let strip_h = (lines.len() as u16).min(area.height.saturating_sub(6));
        for (i, line) in lines.into_iter().take(usize::from(strip_h)).enumerate() {
            let row = Rect {
                x: pad_x,
                y: area.y + i as u16,
                width: pad_w,
                height: 1,
            };
            frame.render_widget(Paragraph::new(line), row);
        }
        Rect {
            y: area.y + strip_h,
            height: area.height - strip_h,
            ..area
        }
    }

    fn agent_name(&self, id: &AgentId) -> String {
        self.snap
            .agents
            .iter()
            .find(|a| &a.id == id)
            .map_or_else(|| id.0.clone(), |a| a.name.clone())
    }
}

/// The preview pane is the right 55 % of a picker box at most 130 wide, less its border.
fn picker_preview_width(screen: Rect) -> usize {
    (usize::from(screen.width.saturating_sub(4).min(130)) * 55 / 100).saturating_sub(4)
}

/// Builds the 1–2 lines of the compact effort-switch strip:
/// - Line 1: `<effort-name> (<kind>) · <goal>   [criteria m/n]`
/// - Line 2 (only when `where_was_i` has content): `waits on you: …` (highlighted) or `next: …` (dim).
fn effort_strip_lines(
    effort: &Effort,
    width: usize,
    theme: &crate::theme::Theme,
) -> Vec<Line<'static>> {
    let kind = crate::buffers::tasks::efforts::kind_word(effort.kind);
    let mut left = vec![
        Span::styled(
            effort.name.clone(),
            theme.accent().add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" ({kind})"), theme.fg(theme.italic)),
    ];
    let goal = effort.question_or_goal.trim();
    if !goal.is_empty() {
        left.push(Span::styled(" · ", theme.dim()));
        left.push(Span::styled(goal.to_string(), theme.body()));
    }
    let right = if effort.criteria.is_empty() {
        Vec::new()
    } else {
        let met = effort
            .criteria
            .iter()
            .filter(|c| c.state == CriterionState::Met)
            .count();
        let total = effort.criteria.len();
        let style = if met == total {
            theme.fg(theme.ok)
        } else {
            theme.dim()
        };
        vec![vec![Span::styled(
            format!("[criteria {met}/{total}]"),
            style,
        )]]
    };
    let mut lines = vec![spread_fit(left, &right, width)];

    let waits = effort.where_was_i.waits_on_you.trim();
    let next = effort.where_was_i.next_step.trim();
    let last = effort.where_was_i.last_done.trim();
    if !waits.is_empty() {
        let label = "waits on you: ";
        let rest = crate::fmt::truncate(waits, width.saturating_sub(label.len()));
        lines.push(Line::from(vec![
            Span::styled(
                label,
                theme.fg(theme.needs_you).add_modifier(Modifier::BOLD),
            ),
            Span::styled(rest, theme.fg(theme.needs_you)),
        ]));
    } else if !next.is_empty() {
        let text = crate::fmt::truncate(&format!("next: {next}"), width);
        lines.push(Line::from(Span::styled(text, theme.dim())));
    } else if !last.is_empty() {
        let text = crate::fmt::truncate(&format!("last: {last}"), width);
        lines.push(Line::from(Span::styled(text, theme.dim())));
    }
    lines
}

/// Keys of an unfinished sequence, for the status bar.
fn pending_label(keys: &[Key]) -> String {
    keys.iter().map(Key::label).collect()
}
