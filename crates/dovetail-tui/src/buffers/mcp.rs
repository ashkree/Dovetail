//! Dedicated MCP server buffer (`BufferKind::Mcp`, task #74): opened via `/mcp`, `:mcp` or
//! `<leader>M`. Lists the focused session's MCP servers on the left and shows the selected
//! server's details, tools, and inline OAuth callback paste input on the right.
//!
//! Claude Code gives no push event for MCP changes, so the buffer asks for the server list when it
//! opens and again after every action (and on `R`).

use crossterm::event::KeyEvent;
use dovetail_api::{
    Command,
    agents::agent::AgentId,
    agents::mcp::{McpAction, McpCommand, McpOutcome, McpRequest, McpServer, McpStatus},
    agents::model::DriverKind,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout as RatLayout, Position, Rect};
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::{Buffer, Effect, ListCursor, ViewCx, body_height, footer, pane, spread_fit, title};
use crate::fmt;
use crate::input::{InputOutcome, TextInput};
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::theme::Theme;

/// Where a non-claude.ai login ends up in the browser. Nothing listens there: the address the
/// browser shows is what the user pastes back.
pub const REDIRECT_URI: &str = "http://localhost:19284/callback";

/// Minimum inner width for the side-by-side two-pane split; narrower terminals stack vertically.
const SPLIT_MIN_WIDTH: u16 = 64;

/// What the app does after a reply or paste event from the MCP buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpStep {
    /// Send an MCP control request to the session.
    Ask(McpRequest),
    /// Open an OAuth login URL in the user's browser.
    Open(String),
}

/// A status note shown beneath the server details.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    text: String,
    error: bool,
}

/// An in-progress OAuth login waiting for the user to paste the callback URL.
struct Pasting {
    server: String,
    auth_url: String,
    input: TextInput,
}

/// Dedicated MCP server management buffer in `RegionId::Main`.
#[derive(Default)]
pub struct McpBuffer {
    session: Option<AgentId>,
    agent_name: String,
    driver: Option<DriverKind>,
    /// `None` until the first status reply arrives.
    servers: Option<Vec<McpServer>>,
    /// Error from the latest `mcp_status` request, if any.
    load_error: Option<String>,
    cursor: ListCursor<String>,
    note: Option<Note>,
    pasting: Option<Pasting>,
}

impl McpBuffer {
    /// Opens the buffer for `session`, resetting transient state.
    pub fn open(&mut self, session: AgentId, agent_name: String, driver: DriverKind) {
        self.session = Some(session);
        self.agent_name = agent_name;
        self.driver = Some(driver);
        self.servers = None;
        self.load_error = None;
        self.cursor.reset();
        self.note = None;
        self.pasting = None;
    }

    /// The session currently displayed, if any.
    pub fn session(&self) -> Option<&AgentId> {
        self.session.as_ref()
    }

    /// Whether the inline OAuth callback paste input is active.
    pub fn is_pasting(&self) -> bool {
        self.pasting.is_some()
    }

    /// Cancels any active OAuth callback paste input.
    pub fn cancel_paste(&mut self) {
        if self.pasting.take().is_some() {
            self.say("log in cancelled", false);
        }
    }

    /// Whether the session's driver supports Claude Code's MCP control protocol.
    fn is_supported(&self) -> bool {
        self.driver.is_none_or(|d| d == DriverKind::Claude)
    }

    /// The selected server's index in `servers`, if any.
    fn selected_index(&self) -> Option<usize> {
        let servers = self.servers.as_deref()?;
        self.cursor.resolve(servers, |s, k| s.name == *k)
    }

    /// The currently selected server, if any.
    pub fn selected(&self) -> Option<&McpServer> {
        let servers = self.servers.as_deref()?;
        let idx = self.selected_index()?;
        servers.get(idx)
    }

    /// Handles a key while the inline OAuth callback paste prompt is active.
    /// Returns the follow-up steps (e.g. submitting `OAuthCallback`).
    pub fn paste_key(&mut self, key: KeyEvent) -> Vec<McpStep> {
        let Some(pasting) = &mut self.pasting else {
            return Vec::new();
        };
        match pasting.input.handle(key) {
            InputOutcome::Cancel => {
                self.pasting = None;
                self.say("log in cancelled", false);
                Vec::new()
            }
            InputOutcome::Submit => {
                let url = pasting.input.text().trim().to_owned();
                if url.is_empty() {
                    return Vec::new();
                }
                let server = pasting.server.clone();
                self.pasting = None;
                vec![McpStep::Ask(McpRequest::OAuthCallback { server, url })]
            }
            InputOutcome::Edited | InputOutcome::Ignored => Vec::new(),
        }
    }

    /// Applies a reply from the core for `request`.
    pub fn reply(&mut self, request: &McpRequest, outcome: McpOutcome) -> Vec<McpStep> {
        match (request, outcome) {
            (McpRequest::Status, McpOutcome::Status(servers)) => {
                self.load_error = None;
                self.servers = Some(servers);
                Vec::new()
            }
            (McpRequest::Status, McpOutcome::Failed(why)) => {
                self.servers.get_or_insert_with(Vec::new);
                self.load_error = Some(why.clone());
                self.say(format!("could not list the servers: {why}"), true);
                Vec::new()
            }
            (
                McpRequest::Authenticate { server, .. },
                McpOutcome::AuthUrl {
                    url,
                    callback_expected,
                },
            ) => {
                let claude_ai = self
                    .servers
                    .iter()
                    .flatten()
                    .find(|s| &s.name == server)
                    .is_some_and(McpServer::is_claude_ai);
                if claude_ai || callback_expected {
                    self.say(
                        format!("log in to {server} in the browser, then R to refresh"),
                        false,
                    );
                } else {
                    self.say(
                        format!(
                            "log in to {server} in the browser, then paste the address it ends at"
                        ),
                        false,
                    );
                    self.pasting = Some(Pasting {
                        server: server.clone(),
                        auth_url: url.clone(),
                        input: TextInput::line(""),
                    });
                }
                vec![McpStep::Open(url), McpStep::Ask(McpRequest::Status)]
            }
            (request, McpOutcome::Failed(why)) => {
                let what = request.server().map_or(String::new(), |s| format!(" {s}"));
                self.say(format!("{}{what}: {why}", verb(request)), true);
                vec![McpStep::Ask(McpRequest::Status)]
            }
            (request, _) => {
                let what = request.server().map_or(String::new(), |s| format!(" {s}"));
                self.say(format!("{}{what}: done", verb(request)), false);
                vec![McpStep::Ask(McpRequest::Status)]
            }
        }
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.note = Some(Note {
            text: text.into(),
            error,
        });
    }

    fn ask_command(&self, request: McpRequest) -> Option<Command> {
        let agent = self.session.clone()?;
        Some(Command::Mcp(McpCommand::Request { agent, request }))
    }

    /// Runs a server action (reconnect, toggle, login) on the selected server if applicable.
    fn run_pick(&mut self, pick: Pick, effects: &mut Vec<Effect>) {
        if !self.is_supported() {
            return;
        }
        let Some(server) = self.selected() else {
            return;
        };
        let actions = server.actions();
        let action = match pick {
            Pick::Toggle => actions
                .iter()
                .copied()
                .find(|a| matches!(a, McpAction::Disable | McpAction::Enable)),
            Pick::Action(a) => actions.contains(&a).then_some(a),
        };
        let name = server.name.clone();
        let Some(action) = action else {
            let what = match pick {
                Pick::Action(a) => a.label(),
                Pick::Toggle => "disable or enable",
            };
            self.say(format!("cannot {what} {name} now"), true);
            return;
        };
        if action == McpAction::LogOut {
            if let Some(cmd) = self.ask_command(McpRequest::ClearAuth {
                server: name.clone(),
            }) {
                effects.push(Effect::Confirm {
                    prompt: format!("Log out of {name}?"),
                    then: vec![cmd],
                });
            }
            return;
        }
        self.say(format!("{} {name}…", action.label()), false);
        if let Some(cmd) = self.ask_command(McpRequest::for_action(action, &name, REDIRECT_URI)) {
            effects.push(Effect::Command(cmd));
        }
    }

    fn render_list(&mut self, frame: &mut Frame, area: Rect, focused: bool, theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        if let Some(driver) = self.driver
            && driver != DriverKind::Claude
        {
            let msg = format!(
                "{} runs on {} — MCP server control is only available for Claude Code sessions.",
                self.agent_name,
                driver.label()
            );
            let lines = fmt::wrapped_lines(&msg, width, theme.dim());
            frame.render_widget(Paragraph::new(lines), area);
            return;
        }
        let Some(servers) = self.servers.as_deref() else {
            let msg = format!("asking {} for its servers…", self.agent_name);
            let lines = fmt::wrapped_lines(&msg, width, theme.dim());
            frame.render_widget(Paragraph::new(lines), area);
            return;
        };
        if servers.is_empty() {
            let lines = if let Some(err) = &self.load_error {
                fmt::wrapped_lines(
                    &format!("could not list servers: {err}"),
                    width,
                    theme.fg(theme.error),
                )
            } else {
                fmt::wrapped_lines(
                    &format!("{} has no MCP servers", self.agent_name),
                    width,
                    theme.dim(),
                )
            };
            frame.render_widget(Paragraph::new(lines), area);
            return;
        }
        let selected = self
            .cursor
            .sync(servers, |s, k| s.name == *k, |s| s.name.clone());
        let height = usize::from(area.height);
        if let Some(i) = selected {
            self.cursor.scroll_into_view(i, servers.len(), height);
        } else {
            self.cursor.clamp_offset(servers.len(), height);
        }
        for (n, (i, server)) in servers
            .iter()
            .enumerate()
            .skip(self.cursor.offset())
            .take(height)
            .enumerate()
        {
            let (glyph, color) = status_look(&server.status, theme);
            let left = vec![
                Span::styled(glyph, theme.fg(color)),
                Span::raw(" "),
                Span::styled(server.name.clone(), theme.body()),
            ];
            let meta = server_meta(server);
            let badge = vec![Span::styled(
                server.status.label().to_owned(),
                theme.fg(color),
            )];
            let rights = if meta.is_empty() {
                vec![badge]
            } else {
                vec![
                    vec![
                        Span::styled(format!("{meta}  "), theme.dim()),
                        Span::styled(server.status.label().to_owned(), theme.fg(color)),
                    ],
                    badge,
                ]
            };
            let rect = Rect {
                y: area.y + n as u16,
                height: 1,
                ..area
            };
            frame.render_widget(Paragraph::new(spread_fit(left, &rights, width)), rect);
            if focused && selected == Some(i) {
                frame.buffer_mut().set_style(rect, theme.selected());
            }
        }
    }

    fn render_details(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = usize::from(area.width);
        let (lines, cursor) = self.detail_lines(width, theme);
        frame.render_widget(Paragraph::new(lines), area);
        if let Some((line, col)) = cursor {
            let y = area.y.saturating_add(line as u16);
            if y < area.y + area.height {
                let x = area
                    .x
                    .saturating_add(col)
                    .min(area.x + area.width.saturating_sub(1));
                frame.set_cursor_position(Position::new(x, y));
            }
        }
    }

    /// Builds the right-hand detail lines and optional `(line, col)` cursor for OAuth paste.
    pub fn detail_lines(
        &self,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Option<(usize, u16)>) {
        let mut out = Vec::new();
        if let Some(p) = &self.pasting {
            out.push(Line::from(Span::styled(
                format!("Log in to {}", p.server),
                theme.accent(),
            )));
            if !p.auth_url.is_empty() {
                out.push(Line::default());
                out.push(Line::from(Span::styled("Auth URL", theme.dim())));
                out.extend(fmt::wrapped_lines(
                    &p.auth_url,
                    width,
                    theme.fg(theme.focus),
                ));
            }
            out.push(Line::default());
            out.extend(fmt::wrapped_lines(
                "Finish in the browser, then paste the address it ends at (it will not load) and press Enter. Esc cancels.",
                width,
                theme.body(),
            ));
            out.push(Line::default());
            let cursor_line = out.len();
            let cursor_col = 2 + p.input.before_cursor().width() as u16;
            out.push(Line::from(vec![
                Span::styled("› ", theme.accent()),
                Span::styled(p.input.text().to_owned(), theme.body()),
            ]));
            return (out, Some((cursor_line, cursor_col)));
        }
        if let Some(server) = self.selected() {
            out.extend(server_detail_lines(server, width, theme));
        }
        if let Some(note) = &self.note {
            if !out.is_empty() {
                out.push(Line::default());
            }
            let style = if note.error {
                theme.fg(theme.error)
            } else {
                theme.dim()
            };
            out.extend(fmt::wrapped_lines(&note.text, width, style));
        }
        (out, None)
    }
}

impl Buffer for McpBuffer {
    fn kind(&self) -> BufferKind {
        BufferKind::Mcp
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let heading = if self.agent_name.is_empty() {
            "MCP servers".to_owned()
        } else {
            format!("MCP servers · {}", self.agent_name)
        };
        let inner = pane(frame, area, title(&heading, focused, theme), focused, theme);
        let body = Rect {
            height: body_height(inner) as u16,
            ..inner
        };

        if inner.width >= SPLIT_MIN_WIDTH {
            let left_w = (body.width * 42 / 100).clamp(28, 46);
            let cols = RatLayout::horizontal([
                Constraint::Length(left_w),
                Constraint::Length(3),
                Constraint::Min(10),
            ])
            .split(body);
            self.render_list(frame, cols[0], focused, theme);
            // Vertical divider between server list and details.
            let divider_x = cols[1].x + 1;
            let div_style = theme.fg(theme.line);
            for y in cols[1].y..cols[1].y + cols[1].height {
                if let Some(cell) = frame.buffer_mut().cell_mut((divider_x, y)) {
                    cell.set_symbol("│").set_style(div_style);
                }
            }
            self.render_details(frame, cols[2], theme);
        } else {
            let list_h = (body.height * 40 / 100).max(4).min(body.height);
            let rows = RatLayout::vertical([
                Constraint::Length(list_h),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .split(body);
            self.render_list(frame, rows[0], focused, theme);
            let sep = "─".repeat(usize::from(rows[1].width));
            frame.render_widget(
                Paragraph::new(Span::styled(sep, theme.fg(theme.line))),
                rows[1],
            );
            self.render_details(frame, rows[2], theme);
        }

        let hints: &[&str] = if self.is_pasting() {
            &["⏎ submit callback URL · ⎋ cancel"]
        } else {
            &[
                "j/k move · r reconnect · t/␣ toggle · l login · x logout · R refresh · q/⎋ back",
                "r reconnect · t toggle · l login · x logout · R refresh · q back",
                "r/t/l/x/R · q back",
            ]
        };
        footer(frame, inner, hints, theme);
    }

    fn on_action(&mut self, action: Action, _cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        if let Some(servers) = self.servers.as_deref()
            && self
                .cursor
                .handle_nav(action, servers, |s, k| s.name == *k, |s| s.name.clone())
        {
            return true;
        }
        match action {
            Action::McpReconnect => self.run_pick(Pick::Action(McpAction::Reconnect), effects),
            Action::McpToggle => self.run_pick(Pick::Toggle, effects),
            Action::McpLogIn => self.run_pick(Pick::Action(McpAction::LogIn), effects),
            Action::McpLogOut => self.run_pick(Pick::Action(McpAction::LogOut), effects),
            Action::McpRefresh => {
                if self.is_supported()
                    && let Some(cmd) = self.ask_command(McpRequest::Status)
                {
                    self.say("refreshing MCP servers…", false);
                    effects.push(Effect::Command(cmd));
                }
            }
            _ => return false,
        }
        true
    }

    fn search_rows(&self, _cx: &ViewCx) -> Vec<String> {
        self.servers
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|s| {
                format!(
                    "{} {} {} {}",
                    s.name,
                    s.status.label(),
                    s.transport,
                    s.scope
                )
            })
            .collect()
    }

    fn current_row(&self, _cx: &ViewCx) -> usize {
        self.selected_index().unwrap_or(0)
    }

    fn goto_row(&mut self, row: usize, _cx: &ViewCx, _effects: &mut Vec<Effect>) {
        if let Some(servers) = self.servers.as_deref() {
            self.cursor.goto(servers, row, |s| s.name.clone());
        }
    }
}

/// What a buffer action asks to do on the selected server.
#[derive(Debug, Clone, Copy)]
enum Pick {
    /// Disable or enable, whichever applies.
    Toggle,
    /// This specific action.
    Action(McpAction),
}

fn verb(request: &McpRequest) -> &'static str {
    match request {
        McpRequest::Status => "list",
        McpRequest::Reconnect { .. } => "reconnect",
        McpRequest::Toggle { enabled: true, .. } => "enable",
        McpRequest::Toggle { enabled: false, .. } => "disable",
        McpRequest::Authenticate { .. } | McpRequest::OAuthCallback { .. } => "log in",
        McpRequest::ClearAuth { .. } => "log out",
    }
}

fn status_look(status: &McpStatus, theme: &Theme) -> (&'static str, Color) {
    match status {
        McpStatus::Connected => ("✓", theme.ok),
        McpStatus::Failed => ("✗", theme.error),
        McpStatus::NeedsAuth => ("⚠", theme.needs_you),
        McpStatus::Disabled => ("○", theme.dim),
        McpStatus::Pending => ("◐", theme.working),
        McpStatus::Other(_) => ("?", theme.dim),
    }
}

fn server_meta(server: &McpServer) -> String {
    [server.transport.as_str(), server.scope.as_str()]
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn action_key(action: McpAction) -> &'static str {
    match action {
        McpAction::Reconnect => "r",
        McpAction::Disable | McpAction::Enable => "t",
        McpAction::LogIn => "l",
        McpAction::LogOut => "x",
    }
}

fn server_detail_lines(server: &McpServer, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let (glyph, color) = status_look(&server.status, theme);
    let mut out = vec![Line::from(vec![
        Span::styled(glyph, theme.fg(color)),
        Span::raw(" "),
        Span::styled(server.name.clone(), theme.accent()),
        Span::styled(format!("  {}", server.status.label()), theme.fg(color)),
    ])];
    let meta = server_meta(server);
    if !meta.is_empty() {
        out.push(Line::from(Span::styled(meta, theme.dim())));
    }
    if !server.target.is_empty() {
        out.extend(fmt::wrapped_lines(&server.target, width, theme.body()));
    }
    if let Some(info) = &server.server_info {
        out.push(Line::from(Span::styled(
            format!("server: {info}"),
            theme.dim(),
        )));
    }
    if let Some(error) = &server.error {
        out.extend(fmt::wrapped_lines(error, width, theme.fg(theme.error)));
    }
    if server.status == McpStatus::NeedsAuth || server.failed_for_auth() {
        out.extend(fmt::wrapped_lines(
            "Authentication required — press l to log in",
            width,
            theme.fg(theme.needs_you),
        ));
    }
    out.push(Line::default());
    let mut keys: Vec<String> = server
        .actions()
        .into_iter()
        .map(|a| format!("{} {}", action_key(a), a.label()))
        .collect();
    keys.push("R refresh".into());
    out.extend(fmt::wrapped_lines(&keys.join(" · "), width, theme.dim()));

    if !server.tools.is_empty() {
        out.push(Line::default());
        out.push(Line::from(Span::styled(
            format!("Tools ({})", server.tools.len()),
            theme.dim(),
        )));
        for tool in &server.tools {
            let mut spans = vec![Span::styled(format!("  {}", tool.name), theme.body())];
            if tool.read_only {
                spans.push(Span::styled("  read-only", theme.fg(theme.ok)));
            }
            if tool.destructive {
                spans.push(Span::styled("  destructive", theme.fg(theme.error)));
            }
            out.push(Line::from(spans));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};
    use dovetail_api::agents::mcp::McpTool;

    fn server(name: &str, transport: &str, status: McpStatus) -> McpServer {
        McpServer {
            name: name.into(),
            status,
            error: None,
            server_info: None,
            transport: transport.into(),
            target: String::new(),
            scope: String::new(),
            tools: Vec::new(),
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn buf(servers: Vec<McpServer>) -> McpBuffer {
        let mut b = McpBuffer::default();
        b.open(
            AgentId("coordinator".into()),
            "coordinator".into(),
            DriverKind::Claude,
        );
        b.reply(&McpRequest::Status, McpOutcome::Status(servers));
        b
    }

    fn dummy_cx<'a>(
        snap: &'a dovetail_api::Snapshot,
        theme: &'a Theme,
        tz: &'a jiff::tz::TimeZone,
        activity: &'a crate::chrome::activity::Activity,
    ) -> ViewCx<'a> {
        ViewCx {
            snap,
            theme,
            now_ms: 0,
            tz,
            activity,
            focused_effort: None,
        }
    }

    #[test]
    fn actions_send_only_what_applies_to_selected_server() {
        let snap = dovetail_api::Snapshot::default();
        let theme = Theme::default();
        let tz = jiff::tz::TimeZone::UTC;
        let activity = crate::chrome::activity::Activity::default();
        let cx = dummy_cx(&snap, &theme, &tz, &activity);

        let mut b = buf(vec![server("good", "stdio", McpStatus::Connected)]);
        let mut effects = Vec::new();
        assert!(b.on_action(Action::McpReconnect, &cx, &mut effects));
        assert_eq!(
            effects,
            vec![Effect::Command(Command::Mcp(McpCommand::Request {
                agent: AgentId("coordinator".into()),
                request: McpRequest::Reconnect {
                    server: "good".into()
                }
            }))]
        );

        effects.clear();
        assert!(b.on_action(Action::McpToggle, &cx, &mut effects));
        assert_eq!(
            effects,
            vec![Effect::Command(Command::Mcp(McpCommand::Request {
                agent: AgentId("coordinator".into()),
                request: McpRequest::Toggle {
                    server: "good".into(),
                    enabled: false
                }
            }))]
        );

        // A stdio server has no login to start or clear.
        effects.clear();
        assert!(b.on_action(Action::McpLogIn, &cx, &mut effects));
        assert!(effects.is_empty());
        assert!(b.on_action(Action::McpLogOut, &cx, &mut effects));
        assert!(effects.is_empty());
        assert!(
            b.detail_lines(60, &theme)
                .0
                .iter()
                .any(|l| l.to_string().contains("cannot log out good now"))
        );
    }

    #[test]
    fn logout_asks_for_inline_confirmation() {
        let snap = dovetail_api::Snapshot::default();
        let theme = Theme::default();
        let tz = jiff::tz::TimeZone::UTC;
        let activity = crate::chrome::activity::Activity::default();
        let cx = dummy_cx(&snap, &theme, &tz, &activity);

        let mut b = buf(vec![server("docs", "claudeai-proxy", McpStatus::Connected)]);
        let mut effects = Vec::new();
        assert!(b.on_action(Action::McpLogOut, &cx, &mut effects));
        assert_eq!(
            effects,
            vec![Effect::Confirm {
                prompt: "Log out of docs?".into(),
                then: vec![Command::Mcp(McpCommand::Request {
                    agent: AgentId("coordinator".into()),
                    request: McpRequest::ClearAuth {
                        server: "docs".into()
                    }
                })]
            }]
        );
    }

    #[test]
    fn oauth_paste_shows_auth_url_and_submits_callback() {
        let mut b = buf(vec![server("api", "http", McpStatus::NeedsAuth)]);
        let steps = b.reply(
            &McpRequest::Authenticate {
                server: "api".into(),
                redirect_uri: REDIRECT_URI.into(),
            },
            McpOutcome::AuthUrl {
                url: "https://auth.example/x".into(),
                callback_expected: false,
            },
        );
        assert_eq!(
            steps,
            vec![
                McpStep::Open("https://auth.example/x".into()),
                McpStep::Ask(McpRequest::Status)
            ]
        );
        assert!(b.is_pasting());
        let (lines, cursor) = b.detail_lines(80, &Theme::default());
        assert!(
            lines
                .iter()
                .any(|l| l.to_string().contains("https://auth.example/x"))
        );
        assert!(cursor.is_some());

        for c in "http://localhost:19284/callback?code=1".chars() {
            assert_eq!(b.paste_key(key(KeyCode::Char(c))), Vec::new());
        }
        assert_eq!(
            b.paste_key(key(KeyCode::Enter)),
            vec![McpStep::Ask(McpRequest::OAuthCallback {
                server: "api".into(),
                url: "http://localhost:19284/callback?code=1".into()
            })]
        );
        assert!(!b.is_pasting());
    }

    #[test]
    fn escape_cancels_paste() {
        let mut b = buf(vec![server("api", "http", McpStatus::NeedsAuth)]);
        b.pasting = Some(Pasting {
            server: "api".into(),
            auth_url: "https://auth.example/x".into(),
            input: TextInput::line(""),
        });
        assert_eq!(b.paste_key(key(KeyCode::Esc)), Vec::new());
        assert!(!b.is_pasting());
    }

    #[test]
    fn details_list_tools_with_read_only_and_destructive_badges() {
        let mut s = server("docs", "claudeai-proxy", McpStatus::Connected);
        s.tools = vec![
            McpTool {
                name: "read".into(),
                read_only: true,
                destructive: false,
            },
            McpTool {
                name: "delete".into(),
                read_only: false,
                destructive: true,
            },
        ];
        let b = buf(vec![s]);
        let text: Vec<String> = b
            .detail_lines(60, &Theme::default())
            .0
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(text.contains(&"  read  read-only".to_string()), "{text:?}");
        assert!(text.contains(&"  delete  destructive".to_string()));
        assert!(text.iter().any(|l| l.starts_with("Tools (2)")));
    }
}
