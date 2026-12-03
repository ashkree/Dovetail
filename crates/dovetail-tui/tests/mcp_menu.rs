//! Task #74: dedicated MCP servers buffer (`BufferKind::Mcp`). `/mcp` in the chat bar, `:mcp`,
//! and `<leader>M` open it in `RegionId::Main`; it asks for the servers, shows them with their
//! tools, and runs direct keyboard actions on the selected one.

mod support;

use dovetail_api::{
    Command,
    agents::conversation::ConversationCommand,
    agents::mcp::{McpCommand, McpRequest},
    agents::model::DriverKind,
    app::AppCommand,
};
use dovetail_mock::{MockConfig, MockCore};
use dovetail_tui::{App, Mode};
use support::*;

/// An app connected to a mock core, the first messages delivered.
fn connected() -> (App, MockCore) {
    let core = MockCore::new(MockConfig::default());
    let mut app = App::new(jiff::tz::TimeZone::UTC);
    for msg in core.connect() {
        app.on_server(msg);
    }
    let mut pair = (app, core);
    pump(&mut pair);
    pair
}

/// Carries commands to the core and its answers back, until nothing is left.
fn pump(pair: &mut (App, MockCore)) -> Vec<Command> {
    let (app, core) = pair;
    let mut sent = Vec::new();
    loop {
        let commands = app.take_commands();
        if commands.is_empty() {
            break;
        }
        for command in commands {
            sent.push(command.clone());
            core.handle(command);
        }
        while core.peek_delay() == 0 {
            app.on_server(core.pop());
        }
    }
    sent
}

fn mcp_requests(sent: &[Command]) -> Vec<McpRequest> {
    sent.iter()
        .filter_map(|c| match c {
            Command::Mcp(McpCommand::Request { request, .. }) => Some(request.clone()),
            _ => None,
        })
        .collect()
}

/// `/mcp` typed into the chat bar: the `/` opens the skill picker, Esc closes it, the rest goes
/// into the bar.
fn slash_mcp(app: &mut App) {
    type_keys(app, "/");
    app.on_key(esc(), 0);
    type_keys(app, "mcp");
}

/// `:name` then Enter, from Normal mode.
fn colon(app: &mut App, line: &str) {
    type_keys(app, line);
    app.on_key(enter(), 50);
}

/// `<leader>M` from Normal mode.
fn leader_m(app: &mut App) {
    app.on_key(key(' '), 0);
    app.on_key(key('M'), 1);
}

#[test]
fn slash_mcp_opens_the_buffer_and_asks_for_the_servers() {
    let mut pair = connected();
    press(&mut pair.0, "i");
    slash_mcp(&mut pair.0);
    pair.0.on_key(enter(), 100);
    let sent = pump(&mut pair);
    assert_eq!(mcp_requests(&sent), vec![McpRequest::Status]);
    assert_eq!(pair.0.mode(), Mode::Normal);
    let screen = render(&mut pair.0, 130, 32);
    assert!(screen.contains("MCP servers"), "{screen}");
    // The first server's details and tools are shown.
    assert!(screen.contains("dovetail"), "{screen}");
    assert!(screen.contains("report_status"), "{screen}");
    // Nothing went to Claude Code as a prompt.
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, Command::Conversation(ConversationCommand::Prompt { .. })))
    );
}

#[test]
fn leader_m_and_colon_mcp_open_and_esc_or_q_returns_to_conversation() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    let sent = pump(&mut pair);
    assert_eq!(mcp_requests(&sent), vec![McpRequest::Status]);
    assert!(render(&mut pair.0, 130, 32).contains("MCP servers"));

    // `q` returns to Conversation.
    pair.0.on_key(key('q'), 200);
    assert_eq!(pair.0.mode(), Mode::Normal);
    assert!(!render(&mut pair.0, 130, 32).contains("MCP servers"));

    // `:mcp` opens again; `Esc` returns to Conversation.
    colon(&mut pair.0, ":mcp");
    pump(&mut pair);
    assert!(render(&mut pair.0, 130, 32).contains("MCP servers"));
    pair.0.on_key(esc(), 300);
    assert_eq!(pair.0.mode(), Mode::Normal);
    assert!(!render(&mut pair.0, 130, 32).contains("MCP servers"));
}

#[test]
fn j_k_g_and_shift_g_navigate_servers_and_update_details() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Initially on first server ("dovetail").
    let first = render(&mut pair.0, 130, 32);
    assert!(first.contains("report_status"), "{first}");

    // `G` jumps to last server ("scratch", disabled).
    pair.0.on_key(key('G'), 100);
    let last = render(&mut pair.0, 130, 32);
    assert!(last.contains("python3 scratch.py"), "{last}");

    // `gg` jumps back to first server ("dovetail").
    pair.0.on_key(key('g'), 200);
    pair.0.on_key(key('g'), 210);
    let top = render(&mut pair.0, 130, 32);
    assert!(top.contains("report_status"), "{top}");

    // `j` moves down to "broken"; `k` moves back up to "dovetail".
    pair.0.on_key(key('j'), 300);
    let second = render(&mut pair.0, 130, 32);
    assert!(second.contains("/nonexistent --serve"), "{second}");
    pair.0.on_key(key('k'), 400);
    let back = render(&mut pair.0, 130, 32);
    assert!(back.contains("report_status"), "{back}");
}

#[test]
fn toggle_with_t_and_space_and_refresh_with_shift_r() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Jump to last server ("scratch", disabled) and enable it with `t`.
    pair.0.on_key(key('G'), 100);
    pair.0.on_key(key('t'), 200);
    let sent = pump(&mut pair);
    assert_eq!(
        mcp_requests(&sent),
        vec![
            McpRequest::Toggle {
                server: "scratch".into(),
                enabled: true
            },
            McpRequest::Status
        ]
    );

    // Disable it again with Space (fires on sequence timeout since Space is also <leader>).
    pair.0.on_key(key(' '), 300);
    while let Some(d) = pair.0.next_deadline_ms() {
        pair.0.on_timeout(d);
    }
    let sent = pump(&mut pair);
    assert_eq!(
        mcp_requests(&sent),
        vec![
            McpRequest::Toggle {
                server: "scratch".into(),
                enabled: false
            },
            McpRequest::Status
        ]
    );

    // `R` refreshes the server list.
    pair.0.on_key(key('R'), 5000);
    let sent = pump(&mut pair);
    assert_eq!(mcp_requests(&sent), vec![McpRequest::Status]);
}

#[test]
fn reconnect_error_shows_in_details_pane() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Move to "broken" (index 1) and press `r` to reconnect.
    pair.0.on_key(key('j'), 100);
    pair.0.on_key(key('r'), 200);
    pump(&mut pair);
    let screen = render(&mut pair.0, 130, 32);
    assert!(screen.contains("reconnect broken: ENOENT"), "{screen}");
}

#[test]
fn logout_prompts_inline_confirmation_before_clearing_auth() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Move to "claude.ai Docs" (index 3, connected claudeai-proxy server).
    for i in 0..3 {
        pair.0.on_key(key('j'), 100 + i);
    }
    pair.0.on_key(key('x'), 200);
    let prompt_screen = render(&mut pair.0, 130, 32);
    assert!(
        prompt_screen.contains("Log out of claude.ai Docs? (y/n)"),
        "{prompt_screen}"
    );

    // Pressing `n` cancels without sending ClearAuth.
    pair.0.on_key(key('n'), 300);
    assert!(mcp_requests(&pump(&mut pair)).is_empty());

    // Pressing `x` then `y` sends ClearAuth and refreshes.
    pair.0.on_key(key('x'), 400);
    pair.0.on_key(key('y'), 500);
    let sent = pump(&mut pair);
    assert_eq!(
        mcp_requests(&sent),
        vec![
            McpRequest::ClearAuth {
                server: "claude.ai Docs".into()
            },
            McpRequest::Status
        ]
    );
}

#[test]
fn claude_ai_login_opens_browser_without_paste_prompt() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Move to "claude.ai Google Calendar" (index 2).
    pair.0.on_key(key('j'), 100);
    pair.0.on_key(key('j'), 110);
    pair.0.on_key(key('l'), 200);
    let sent = pump(&mut pair);
    assert!(
        sent.contains(&Command::App(AppCommand::OpenExternal {
            url: "https://login.example/start".into()
        })),
        "{sent:?}"
    );
    assert_eq!(pair.0.mode(), Mode::Normal);
    assert!(!render(&mut pair.0, 130, 32).contains("paste the address"));
}

#[test]
fn oauth_login_paste_and_esc_cancel() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);

    // Move to "wiki" (index 4, http server needing auth).
    for i in 0..4 {
        pair.0.on_key(key('j'), 100 + i);
    }
    pair.0.on_key(key('l'), 200);
    let sent = pump(&mut pair);
    assert!(
        sent.contains(&Command::App(AppCommand::OpenExternal {
            url: "https://login.example/start".into()
        })),
        "{sent:?}"
    );
    assert_eq!(pair.0.mode(), Mode::Insert);
    let screen = render(&mut pair.0, 130, 32);
    assert!(screen.contains("https://login.example/start"), "{screen}");
    assert!(screen.contains("Finish in the browser"), "{screen}");

    // `Esc` cancels paste without leaving the MCP buffer.
    pair.0.on_key(esc(), 300);
    assert_eq!(pair.0.mode(), Mode::Normal);
    let after_cancel = render(&mut pair.0, 130, 32);
    assert!(after_cancel.contains("MCP servers"), "{after_cancel}");
    assert!(after_cancel.contains("log in cancelled"), "{after_cancel}");

    // Start login again and paste the callback URL.
    pair.0.on_key(key('l'), 400);
    pump(&mut pair);
    assert_eq!(pair.0.mode(), Mode::Insert);
    pair.0
        .on_paste("http://localhost:19284/callback?code=abc", 500);
    pair.0.on_key(enter(), 600);
    assert_eq!(pair.0.mode(), Mode::Normal);
    let sent = pump(&mut pair);
    assert_eq!(
        mcp_requests(&sent),
        vec![
            McpRequest::OAuthCallback {
                server: "wiki".into(),
                url: "http://localhost:19284/callback?code=abc".into()
            },
            McpRequest::Status
        ]
    );
    let done_screen = render(&mut pair.0, 130, 32);
    assert!(done_screen.contains("log in wiki: done"), "{done_screen}");
}

#[test]
fn slash_mcp_with_text_after_it_is_refused_and_nothing_is_sent() {
    let mut pair = connected();
    press(&mut pair.0, "i");
    type_keys(&mut pair.0, "/");
    pair.0.on_key(esc(), 0);
    type_keys(&mut pair.0, "mcp now");
    pair.0.on_key(enter(), 100);
    let sent = pump(&mut pair);
    assert!(sent.is_empty(), "{sent:?}");
    assert!(!render(&mut pair.0, 130, 32).contains("MCP servers"));
    assert_eq!(
        pair.0.note(),
        Some("/mcp takes nothing after it; nothing was sent")
    );
}

#[test]
fn unsupported_agy_driver_shows_clear_message_without_sending_status_request() {
    let mut snap = world();
    snap.agents[0].driver = DriverKind::Agy;
    let mut app = app_with(snap);
    leader_m(&mut app);
    assert!(mcp_requests(&app.take_commands()).is_empty());
    let screen = render(&mut app, 130, 32);
    assert!(screen.contains("MCP servers"), "{screen}");
    assert!(screen.contains("runs on agy"), "{screen}");
    assert!(screen.contains("Claude Code sessions"), "{screen}");
}

#[test]
fn narrow_terminal_stacks_vertically() {
    let mut pair = connected();
    leader_m(&mut pair.0);
    pump(&mut pair);
    let screen = render(&mut pair.0, 56, 28);
    assert!(screen.contains("MCP servers"), "{screen}");
    assert!(screen.contains("dovetail"), "{screen}");
    assert!(screen.contains("report_status"), "{screen}");
}
