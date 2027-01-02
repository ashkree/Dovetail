//! Drawing: the screens bar, the regions, the status bar, the prompt row and the overlays.

use dovetail_api::{
    activity::status::UNREGISTERED_WARNING, agents::agent::AgentId, agents::model::DriverKind,
};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::App;
use super::overlay::{Overlay, Purpose};

use crate::buffers::{self, InputTarget, ViewCx, spans_width, spread_fit};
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
        let prompting =
            self.input.is_some() || self.confirm.is_some() || self.waiting_notice().is_some();
        // Each conversation says again, as it draws, whether a spinner is on screen.
        self.buffers.conversation.clear_working();
        self.buffers.overview.clear_working();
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
            let mut areas = layout(screen, prompting, !full, self.regions.side_split());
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
            self.buffers.get_mut(kind).render(&cx, frame, area, focused);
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
            self.buffers.get_mut(kind).render(&cx, frame, area, focused);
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
        // One warning fits: nothing works without a login, so that one goes first.
        let others = || {
            snap.warnings
                .iter()
                .filter(|w| w.id.0 != UNREGISTERED_WARNING)
        };
        let warning = others()
            .find(|w| w.is_login())
            .or_else(|| others().next())
            .map(|w| Span::styled(format!("  ⚠ {}", w.text), theme.fg(theme.needs_you)));
        let rights = match &self.note {
            Some(note) => vec![vec![Span::styled(note.clone(), theme.fg(theme.needs_you))]],
            None => self.status_rights(),
        };
        // The interrupt hint is the first thing to go as the row narrows: it shows only when
        // the fullest right side still fits beside it.
        if self.focused_turn_running() {
            let hint = Span::styled("  Ctrl-C interrupt", theme.dim());
            let used = spans_width(&left) + warning.as_ref().map_or(0, Span::width) + hint.width();
            let full = rights.first().map_or(0, |r| spans_width(r) + 1);
            if used + full <= usize::from(area.width) {
                left.push(hint);
            }
        }
        left.extend(warning);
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
        let (profile, account, limits) = if is_agy {
            (None, None, self.active_usage_limits())
        } else if self.regions.buffer(RegionId::Main) == BufferKind::Home
            && snap.home_profile != snap.profile
        {
            (
                snap.home_profile.as_deref(),
                snap.home_account.as_deref(),
                snap.usage.clone(),
            )
        } else {
            (
                snap.profile.as_deref(),
                snap.account.as_deref(),
                snap.usage.clone(),
            )
        };

        // Task #16: the project's profile (ADR 0009), the model of the conversation in view and
        // the profile's usage limits.
        let usage = usage::variants(
            &limits,
            &usage::Lead {
                profile,
                account,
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
                Span::styled(" (y/n)", theme.dim()),
            ]);
            frame.render_widget(Paragraph::new(line), area);
            return;
        }
        let Some(input) = &self.input else {
            if let Some(notice) = self.waiting_notice() {
                frame.render_widget(
                    Paragraph::new(Span::styled(notice, theme.fg(theme.needs_you))),
                    area,
                );
            }
            return;
        };
        let label = match &input.target {
            InputTarget::Command => ":".to_string(),
            InputTarget::CommandArg { label, .. } => (*label).to_string(),
            InputTarget::Prompt(agent) => format!("message to {} › ", self.agent_name(agent)),
            InputTarget::Reason(_) => "deny reason › ".into(),
            InputTarget::Reply(_) => "reply › ".into(),
            InputTarget::Title(_) => "title › ".into(),
            InputTarget::HelperName => "helper's work, in a few words › ".into(),
            InputTarget::SideChatQuestion => "side chat › ".into(),
            InputTarget::TangentQuestion => "tangent › ".into(),
            InputTarget::HelperBrief(name) => format!("brief for {name} › "),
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

/// Keys of an unfinished sequence, for the status bar.
fn pending_label(keys: &[Key]) -> String {
    keys.iter().map(Key::label).collect()
}
