//! The conversation buffer: reading column, scrolling and folding, chat input, agent switching.

mod support;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use dovetail_api::{
    Command, Event, ServerMsg,
    agents::agent::{AgentCommand, AgentEvent, AgentKind, AgentStatus, SlashCommand},
    agents::conversation::{
        ConversationCommand, ConversationEvent, ConversationTail, EntryId, EntryKind,
    },
    app::AppCommand,
};
use dovetail_tui::Mode;
use dovetail_tui::layout::region::RegionId;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use support::*;

/// The b.png world with a rich coordinator conversation, focus on the main region.
fn reading_app() -> dovetail_tui::App {
    let mut snap = world();
    snap.conversations
        .insert(agent_id("coordinator"), rich_conversation(NOW_MS));
    snap.agents[0].status = AgentStatus::Idle;
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    assert_eq!(app.focus(), RegionId::Main);
    app
}

fn cell_bg(app: &mut dovetail_tui::App, w: u16, h: u16, x: u16, y: u16) -> ratatui::style::Color {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
    terminal.draw(|f| app.draw(f)).expect("draw");
    terminal.backend().buffer()[(x, y)].bg
}

// --- snapshots at three widths ---

#[test]
fn reading_at_80_columns() {
    insta::assert_snapshot!(render(&mut reading_app(), 80, 40));
}

#[test]
fn reading_at_120_columns() {
    insta::assert_snapshot!(render(&mut reading_app(), 120, 40));
}

#[test]
fn reading_at_200_columns() {
    insta::assert_snapshot!(render(&mut reading_app(), 200, 40));
}

#[test]
fn a_wide_pane_centres_the_reading_column_at_120_columns() {
    let mut app = reading_app();
    let screen = render(&mut app, 260, 40);
    let line = screen
        .lines()
        .find(|l| l.contains("What's blocking slice-7?"))
        .expect("prompt line");
    // Side column 98 wide on the right, main pane 162 on the left; less border and inset (2)
    // and CHAT_PADDING (2 a side) leaves 154; a 120 column centred in that starts 17 in.
    let at = line.chars().take_while(|c| *c != 'W').count();
    assert_eq!(at, 2 + 2 + 17, "{line}");
}

/// Task #59: `config.toml`'s `reading_width` arrives in the snapshot and sets the column.
#[test]
fn the_reading_column_takes_its_width_from_the_snapshot() {
    let mut snap = world();
    snap.conversations
        .insert(agent_id("coordinator"), rich_conversation(NOW_MS));
    snap.agents[0].status = AgentStatus::Idle;
    snap.reading_width = 80;
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    let screen = render(&mut app, 260, 40);
    let line = screen
        .lines()
        .find(|l| l.contains("What's blocking slice-7?"))
        .expect("prompt line");
    // As above, with an 80 column centred in 154: (154 - 80) / 2 = 37 in.
    let at = line.chars().take_while(|c| *c != 'W').count();
    assert_eq!(at, 2 + 2 + 37, "{line}");
}

#[test]
fn rendering_shows_labels_blank_rows_and_folded_tool_lines() {
    let mut app = reading_app();
    let screen = render(&mut app, 120, 60);
    assert!(screen.contains("── You · 10:06 ─"));
    assert!(screen.contains("── coordinator · 10:14 ─"));
    assert!(screen.contains("▸ read 2 files · checked slice-7's stream · 4 s"));
    assert!(screen.contains("• the handler in"));
    assert!(screen.contains("│ Merge order: #1231 first, then the 500 fix."));
}

// --- colours ---

#[test]
fn bold_italic_and_code_get_their_own_colours_on_screen() {
    let mut app = reading_app();
    let mut terminal = Terminal::new(TestBackend::new(120, 60)).expect("terminal");
    terminal.draw(|f| app.draw(f)).expect("draw");
    let theme = dovetail_tui::Theme::default();
    let buffer = terminal.backend().buffer();
    // The conversation only: the side panel may quote the same words.
    let main = dovetail_tui::layout::region::layout(buffer.area, false, true, false).main;
    let find = |needle: &str| {
        for y in 0..buffer.area.height {
            let row: String = (main.x..main.x + main.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect();
            if let Some(at) = row.find(needle) {
                let x = row[..at].chars().count() as u16;
                return buffer[(x, y)].clone();
            }
        }
        panic!("{needle} not on screen");
    };
    assert_eq!(find("It needs a key.").fg, theme.bold);
    assert_eq!(find("FS_EVAL_VIRTUAL_KEY").fg, theme.code);
    assert_eq!(find("eval path, which").fg, theme.italic);
    assert_eq!(
        find("Make sure slice-4").fg,
        theme.dim,
        "older turns are dimmed"
    );
}

// --- solid background ---

#[test]
fn the_conversation_never_paints_a_background_and_has_no_toggle_for_one() {
    let mut app = reading_app();
    let probe = |app: &mut dovetail_tui::App| cell_bg(app, 120, 40, 60, 5);
    assert_eq!(probe(&mut app), ratatui::style::Color::Reset);
    // `<leader>B` and `:solid` are gone: neither changes anything.
    type_keys(&mut app, " B");
    assert_eq!(probe(&mut app), ratatui::style::Color::Reset);
    type_keys(&mut app, ":solid");
    app.on_key(enter(), 99);
    assert_eq!(probe(&mut app), ratatui::style::Color::Reset);
}

// --- scrolling and turns ---

fn long_app() -> dovetail_tui::App {
    let mut snap = world();
    let mut entries = Vec::new();
    for turn in 0..12u64 {
        entries.push(entry(
            turn * 10 + 1,
            NOW_MS - 600_000 + turn as i64 * 1000,
            EntryKind::User,
            &format!("question {turn}"),
        ));
        entries.push(entry(
            turn * 10 + 2,
            NOW_MS - 600_000 + turn as i64 * 1000,
            EntryKind::Assistant,
            &format!("answer {turn}\n\nsecond paragraph {turn}\n\nthird paragraph {turn}"),
        ));
    }
    snap.conversations.insert(
        agent_id("coordinator"),
        ConversationTail {
            entries,
            has_more: false,
        },
    );
    snap.agents[0].status = AgentStatus::Idle;
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    app
}

#[test]
fn the_view_follows_the_bottom_until_you_scroll_up() {
    let mut app = long_app();
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("third paragraph 11"));
    assert!(!screen.contains("question 0"));
    app.on_key(key('k'), 0);
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("third paragraph 11"),
        "one line up still shows the end"
    );
    app.on_key(key('G'), 1);
    assert!(render(&mut app, 100, 30).contains("third paragraph 11"));
}

#[test]
fn gg_goes_to_the_top_and_capital_g_back_to_the_bottom() {
    let mut app = long_app();
    render(&mut app, 100, 30);
    type_keys(&mut app, "gg");
    let top = render(&mut app, 100, 30);
    assert!(top.contains("question 0"));
    assert!(!top.contains("third paragraph 11"));
    app.on_key(key('G'), 9);
    assert!(render(&mut app, 100, 30).contains("third paragraph 11"));
}

#[test]
fn j_scrolls_down_and_stops_at_the_bottom() {
    let mut app = long_app();
    render(&mut app, 100, 30);
    type_keys(&mut app, "gg");
    render(&mut app, 100, 30);
    for _ in 0..5 {
        app.on_key(key('j'), 0);
    }
    let screen = render(&mut app, 100, 30);
    assert!(
        !screen.contains("question 0"),
        "scrolled past the first line"
    );
    for _ in 0..500 {
        app.on_key(key('j'), 0);
    }
    assert!(render(&mut app, 100, 30).contains("third paragraph 11"));
}

#[test]
fn double_bracket_jumps_between_turns() {
    let mut app = long_app();
    render(&mut app, 100, 30);
    type_keys(&mut app, "gg");
    render(&mut app, 100, 30);
    type_keys(&mut app, "]]");
    let screen = render(&mut app, 100, 30);
    let first_row = screen
        .lines()
        .nth(6)
        .expect("header row below the turn's blank row");
    assert!(first_row.contains("── You · "), "{first_row}");
    assert!(screen.contains("question 1"), "{screen}");
    type_keys(&mut app, "[[");
    assert!(render(&mut app, 100, 30).contains("question 0"));
}

#[test]
fn capital_zc_folds_the_whole_turn_and_capital_zo_unfolds_it() {
    let mut app = long_app();
    render(&mut app, 100, 30);
    type_keys(&mut app, "gg");
    render(&mut app, 100, 30);
    type_keys(&mut app, "zC");
    let folded = render(&mut app, 100, 30);
    assert!(folded.contains("question 0"));
    assert!(folded.contains("▸ 1 entries folded · zo to unfold"));
    assert!(!folded.contains("answer 0"));
    type_keys(&mut app, "zO");
    assert!(render(&mut app, 100, 30).contains("answer 0"));
}

#[test]
fn every_agent_keeps_its_own_place() {
    let mut app = long_app();
    render(&mut app, 100, 30);
    type_keys(&mut app, "gg");
    render(&mut app, 100, 30);
    // Open slice-7 and come back.
    type_keys(&mut app, " c");
    app.on_key(key('l'), 0);
    select(&mut app, "slice-7");
    app.on_key(enter(), 0);
    assert_eq!(app.open_agent(), Some(&agent_id("slice-7")));
    render(&mut app, 100, 30);
    app.on_key(key(' '), 50);
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), 51);
    assert_eq!(app.open_agent(), Some(&agent_id("coordinator")));
    assert!(render(&mut app, 100, 30).contains("question 0"));
}

// --- agent switching ---

#[test]
fn leader_c_jumps_to_the_coordinator_and_leader_tab_alternates() {
    let mut app = app_with(world());
    select(&mut app, "slice-4");
    app.on_key(enter(), 0);
    assert_eq!(app.open_agent(), Some(&agent_id("slice-4")));
    type_keys(&mut app, " c");
    assert_eq!(app.open_agent(), Some(&agent_id("coordinator")));
    assert_eq!(app.focus(), RegionId::Main);
    app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE), 0);
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), 1);
    assert_eq!(app.open_agent(), Some(&agent_id("slice-4")));
    app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE), 5);
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), 6);
    assert_eq!(app.open_agent(), Some(&agent_id("coordinator")));
}

#[test]
fn alternating_with_no_previous_agent_says_so() {
    let mut app = app_with(world());
    app.on_key(key(' '), 0);
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), 1);
    assert_eq!(app.note(), Some("no previous agent"));
}

// --- insert mode (plan A11) ---

#[test]
fn i_from_the_tree_targets_the_coordinator_unless_an_agent_is_selected() {
    let mut app = app_with(world());
    press(&mut app, "i");
    assert_eq!(app.mode(), Mode::Insert);
    type_keys(&mut app, "hello");
    app.on_key(enter(), 99);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("coordinator"),
            text: "hello".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
    // Typing moved focus to the main pane; `h` goes back to the tree.
    app.on_key(key('l'), 300);
    select(&mut app, "slice-7");
    press(&mut app, "i");
    type_keys(&mut app, "key is dev");
    app.on_key(enter(), 199);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("slice-7"),
            text: "key is dev".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
    assert_eq!(
        app.open_agent(),
        Some(&agent_id("slice-7")),
        "typing to an agent shows it"
    );
}

#[test]
fn i_from_the_inbox_targets_the_coordinator() {
    let mut app = app_with(world());
    type_keys(&mut app, " n");
    press(&mut app, "i");
    type_keys(&mut app, "x");
    app.on_key(enter(), 50);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("coordinator"),
            text: "x".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
}

#[test]
fn i_in_the_main_region_targets_the_agent_it_shows() {
    let mut app = app_with(world());
    select(&mut app, "slice-4");
    app.on_key(enter(), 0);
    app.take_commands();
    press(&mut app, "i");
    type_keys(&mut app, "go");
    app.on_key(enter(), 99);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("slice-4"),
            text: "go".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
}

#[test]
fn the_chat_input_takes_enter_shift_enter_alt_enter_ctrl_w_and_ctrl_u() {
    let mut app = app_with(world());
    press(&mut app, "i");
    type_keys(&mut app, "first line");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), 100);
    type_keys(&mut app, "second");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT), 101);
    type_keys(&mut app, "third of four");
    app.on_key(ctrl('w'), 102);
    app.on_key(ctrl('w'), 103);
    app.on_key(ctrl('u'), 104);
    type_keys(&mut app, "third");
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("› first line"), "{screen}");
    assert!(screen.contains("INSERT · coordinator"));
    app.on_key(enter(), 200);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("coordinator"),
            text: "first line\nsecond\nthird".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
    assert_eq!(app.mode(), Mode::Normal);
}

#[test]
fn ctrl_k_leaves_the_chat_bar_and_ctrl_j_comes_back_to_the_cursor() {
    let mut app = app_with(world());
    press(&mut app, "i");
    type_keys(&mut app, "ac");
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), 100);
    app.on_key(ctrl('k'), 101);
    assert_eq!(app.mode(), Mode::Normal);
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("› ac · i or ^j to go on typing"),
        "{screen}"
    );
    app.on_key(ctrl('j'), 102);
    assert_eq!(app.mode(), Mode::Insert);
    type_keys(&mut app, "b");
    app.on_key(enter(), 103);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("coordinator"),
            text: "abc".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
}

#[test]
fn esc_keeps_the_draft_for_the_next_time() {
    let mut app = app_with(world());
    press(&mut app, "i");
    type_keys(&mut app, "half a thought");
    app.on_key(esc(), 50);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.take_commands().is_empty());
    press(&mut app, "i");
    assert!(render(&mut app, 100, 30).contains("› half a thought"));
}

#[test]
fn an_empty_message_sends_nothing() {
    let mut app = app_with(world());
    press(&mut app, "i");
    app.on_key(enter(), 1);
    assert!(app.take_commands().is_empty());
    assert_eq!(app.mode(), Mode::Normal);
}

#[test]
fn a_long_chat_message_wraps_and_the_input_grows_to_a_limit() {
    let mut app = app_with(world());
    press(&mut app, "i");
    for _ in 0..30 {
        type_keys(&mut app, "word word word ");
    }
    let screen = render(&mut app, 100, 30);
    assert!(screen.lines().filter(|l| l.contains("word word")).count() <= 6);
    assert!(screen.contains("word"));
}

#[test]
fn the_chat_input_wraps_at_word_boundaries() {
    let mut app = app_with(world());
    press(&mut app, "i");
    let words = "please rebase the payments slice onto main, rerun the integration \
                 suite, and tell me whether the flaky checkout-redirect test \
                 still fails";
    type_keys(&mut app, words);
    let screen = render(&mut app, 80, 24);
    // The input rows, cut at the conversation pane's right border.
    let input: Vec<&str> = screen
        .lines()
        .filter_map(|l| l.strip_prefix('│')?.split('│').next())
        .skip_while(|l| !l.contains("› please"))
        .take_while(|l| !l.trim().is_empty())
        .collect();
    assert!(input.len() > 1, "{screen}");
    // Every row ends on a whole word: the words read back unbroken.
    let read: Vec<&str> = input
        .iter()
        .flat_map(|l| l.trim().trim_start_matches('›').split_whitespace())
        .collect();
    assert_eq!(
        read,
        words.split_whitespace().collect::<Vec<_>>(),
        "{screen}"
    );
    insta::assert_snapshot!(screen);
}

// --- streaming and history ---

#[test]
fn a_streamed_reply_grows_in_place_with_a_cursor() {
    let mut snap = world();
    snap.conversations
        .insert(agent_id("coordinator"), rich_conversation(NOW_MS));
    snap.conversations
        .get_mut(&agent_id("coordinator"))
        .expect("tail")
        .entries
        .push(entry(7, NOW_MS, EntryKind::Assistant, "Streaming"));
    let mut app = app_with(snap);
    let before = render(&mut app, 120, 50);
    assert!(before.contains("Streaming▌"), "{before}");
    let seq = app.snapshot().seq + 1;
    app.on_server(ServerMsg::Event {
        seq,
        event: Event::Conversation(ConversationEvent::AssistantDelta {
            agent: agent_id("coordinator"),
            entry: EntryId(7),
            text: " now **bold**".into(),
        }),
    });
    assert!(render(&mut app, 120, 50).contains("Streaming now bold▌"));
}

#[test]
fn reaching_the_top_with_older_history_asks_for_it_once() {
    let mut snap = world();
    let mut tail = rich_conversation(NOW_MS);
    tail.has_more = true;
    snap.conversations.insert(agent_id("coordinator"), tail);
    snap.agents[0].status = AgentStatus::Idle;
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    render(&mut app, 120, 20);
    type_keys(&mut app, "gg");
    assert!(render(&mut app, 120, 20).contains("↑ older history"));
    let asked = app.take_commands();
    assert_eq!(
        asked,
        vec![Command::Conversation(ConversationCommand::Load {
            agent: agent_id("coordinator"),
            before: Some(EntryId(1))
        })]
    );
    render(&mut app, 120, 20);
    type_keys(&mut app, "gg");
    assert!(app.take_commands().is_empty(), "asked only once");
}

#[test]
fn older_history_arriving_above_keeps_the_lines_being_read_in_place() {
    let mut snap = world();
    let mut tail = rich_conversation(NOW_MS);
    tail.has_more = true;
    snap.conversations.insert(agent_id("coordinator"), tail);
    snap.agents[0].status = AgentStatus::Idle;
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    render(&mut app, 120, 14);
    type_keys(&mut app, "gg");
    app.take_commands();
    // Scroll down a little and remember what the top row says.
    for _ in 0..4 {
        app.on_key(key('j'), 0);
    }
    let before = render(&mut app, 120, 14);
    // The first row of the pane that has text on it.
    let row = |screen: &str| {
        screen
            .lines()
            .skip(1)
            .map(|line| {
                line.chars()
                    .skip(44)
                    .collect::<String>()
                    .trim_end_matches([' ', '│'])
                    .trim()
                    .to_string()
            })
            .find(|text| !text.is_empty())
            .unwrap_or_default()
    };
    let reading = row(&before);
    assert!(!reading.is_empty());
    // Ten older entries arrive.
    let older: Vec<_> = (0..10)
        .map(|i| {
            entry(
                100 + i,
                NOW_MS - 60 * 60_000,
                EntryKind::Assistant,
                &format!("ancient {i}"),
            )
        })
        .collect();
    let seq = app.snapshot().seq + 1;
    app.on_server(ServerMsg::Event {
        seq,
        event: Event::Conversation(ConversationEvent::Page {
            agent: agent_id("coordinator"),
            entries: older,
            has_more: false,
        }),
    });
    assert_eq!(row(&render(&mut app, 120, 14)), reading);
}

#[test]
fn i_from_the_tree_moves_focus_to_the_pane_that_holds_the_input() {
    let mut app = app_with(world());
    press(&mut app, "i");
    assert_eq!(app.focus(), RegionId::Main);
}

#[test]
fn slash_picks_a_command_and_at_asks_the_core_for_paths() {
    let mut snap = world();
    snap.commands.insert(
        agent_id("coordinator"),
        ["compact", "grilling"]
            .map(|name| SlashCommand {
                name: name.into(),
                description: format!("{name} things"),
                argument_hint: String::new(),
            })
            .to_vec(),
    );
    let mut app = app_with(snap);
    press(&mut app, "i");
    type_keys(&mut app, "/gr");
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("/grilling") && screen.contains("grilling things"),
        "{screen}"
    );
    app.on_key(enter(), 100);
    type_keys(&mut app, "the plan @READ");
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::ListPaths {
            agent: agent_id("coordinator"),
            dir: None
        })]
    );
    app.on_server(ServerMsg::Event {
        seq: 1,
        event: Event::Conversation(ConversationEvent::PathsListed {
            agent: agent_id("coordinator"),
            dir: None,
            paths: vec!["README.md".into(), "src/main.rs".into()],
        }),
    });
    app.on_key(enter(), 101);
    app.on_key(enter(), 102);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::Prompt {
            agent: agent_id("coordinator"),
            text: "/grilling the plan @README.md".into(),
            attachments: Vec::new(),
            effort: None,
        })]
    );
}

#[test]
fn a_side_chat_asked_for_opens_when_it_appears() {
    let mut app = app_with(world());
    press(&mut app, " sq");
    type_keys(&mut app, "why is the build slow?");
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Agent(AgentCommand::NewSideChat {
            question: "why is the build slow?".into()
        })]
    );
    let chat = agent("side-1", AgentKind::SideChat, AgentStatus::Working, None);
    app.on_server(ServerMsg::Event {
        seq: 1,
        event: Event::Agent(AgentEvent::Upserted(chat)),
    });
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("┌ side-1 "), "{screen}");
}

#[test]
fn bang_prefix_intercepts_as_run_shell_and_refuses_bare_bang() {
    let mut app = app_with(world());
    press(&mut app, "i");
    assert_eq!(app.mode(), Mode::Insert);

    // Typing `!git status` switches the chat input prefix to `$ ` and emits RunShell on Enter.
    type_keys(&mut app, "!git status");
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("$ !git status"),
        "shell mode should render `$ ` prefix: {screen}"
    );
    app.on_key(enter(), 100);
    assert_eq!(
        app.take_commands(),
        vec![Command::Conversation(ConversationCommand::RunShell {
            agent: agent_id("coordinator"),
            command: "git status".into(),
        })]
    );
    assert_eq!(app.mode(), Mode::Normal);

    // Bare `!` (or `!   `) refuses without sending, keeps the draft, and stays in Insert mode.
    press(&mut app, "i");
    type_keys(&mut app, "!   ");
    app.on_key(enter(), 101);
    assert!(
        app.take_commands().is_empty(),
        "bare `!` must not emit a command"
    );
    assert_eq!(app.mode(), Mode::Insert);
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("`!` needs a command to run; nothing was sent"),
        "bare `!` should show refusal note: {screen}"
    );
    assert!(
        screen.contains("$ !"),
        "bare `!` should keep the draft in the input: {screen}"
    );
}

// --- code block navigation and copy ---

#[test]
fn code_block_navigation_and_copy_emits_exact_raw_text() {
    let long_cmd =
        "FS_EVAL_VIRTUAL_KEY=dev cargo test -p dovetail-tui --no-fail-fast -- --nocapture";
    let mut snap = world();
    snap.agents[0].status = AgentStatus::Idle;
    snap.conversations.insert(
        agent_id("coordinator"),
        ConversationTail {
            entries: vec![
                entry(1, NOW_MS - 30_000, EntryKind::User, "show me commands"),
                entry(
                    2,
                    NOW_MS - 20_000,
                    EntryKind::Assistant,
                    &format!(
                        "First:\n\n```bash\n{long_cmd}\necho done\n```\n\nSecond:\n\n```\nplain_value\n```\n\nThird:\n\n```rust\nlet x = 42;\n```"
                    ),
                ),
            ],
            has_more: false,
        },
    );
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    assert_eq!(app.focus(), RegionId::Main);

    // Narrow render so the long bash command wraps with `  ↳ `.
    let screen = render(&mut app, 80, 40);
    assert!(screen.contains("bash  [copy]"), "{screen}");
    assert!(
        screen.contains("  ↳ "),
        "long command should wrap: {screen}"
    );

    // Without prior selection, `y` copies the last visible code block.
    assert_eq!(
        press(&mut app, "y"),
        vec![Command::App(AppCommand::Copy {
            text: "let x = 42;".into(),
        })]
    );
    let screen = render(&mut app, 80, 40);
    assert!(screen.contains("copied 1 line"), "{screen}");

    // `]c` selects the first block (wrapped bash) and highlights its `[copy]` badge.
    press(&mut app, "]c");
    let mut terminal = Terminal::new(TestBackend::new(80, 40)).expect("terminal");
    terminal.draw(|f| app.draw(f)).expect("draw");
    let theme = dovetail_tui::Theme::default();
    let buffer = terminal.backend().buffer();
    let mut found_highlighted_badge = false;
    let mut screen_text = String::new();
    for y in 0..buffer.area.height {
        let row: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        if let Some(at) = row.find("bash  [copy]") {
            let badge_x = row[..at].chars().count() as u16 + 6;
            let cell = &buffer[(badge_x, y)];
            assert_eq!(cell.fg, theme.accent().fg.unwrap());
            assert_eq!(cell.bg, theme.selected().bg.unwrap());
            found_highlighted_badge = true;
        }
        screen_text.push_str(&row);
        screen_text.push('\n');
    }
    assert!(
        found_highlighted_badge,
        "selected block's [copy] badge should be highlighted:\n{screen_text}"
    );
    assert!(
        screen_text.contains("code block 1/3 (bash) · y to copy"),
        "{screen_text}"
    );

    // `y` copies the selected block verbatim: no fences, no indent, no `  ↳ ` wrap marks.
    assert_eq!(
        press(&mut app, "y"),
        vec![Command::App(AppCommand::Copy {
            text: format!("{long_cmd}\necho done"),
        })]
    );
    let screen = render(&mut app, 80, 40);
    assert!(screen.contains("copied 2 lines"), "{screen}");

    // `]c` advances to block 2 (unlabelled), then `[c` steps back to block 1.
    press(&mut app, "]c");
    let screen = render(&mut app, 80, 40);
    assert!(screen.contains("code block 2/3 · y to copy"), "{screen}");
    assert_eq!(
        press(&mut app, "y"),
        vec![Command::App(AppCommand::Copy {
            text: "plain_value".into(),
        })]
    );

    press(&mut app, "[c");
    let screen = render(&mut app, 80, 40);
    assert!(
        screen.contains("code block 1/3 (bash) · y to copy"),
        "{screen}"
    );
}

#[test]
fn code_block_selection_and_copy_respects_older_history_banner_offset() {
    let mut snap = world();
    snap.agents[0].status = AgentStatus::Idle;
    snap.conversations.insert(
        agent_id("coordinator"),
        ConversationTail {
            entries: vec![
                entry(1, NOW_MS - 30_000, EntryKind::User, "snippet"),
                entry(
                    2,
                    NOW_MS - 20_000,
                    EntryKind::Assistant,
                    "```rust\nfn banner_ok() {}\n```",
                ),
            ],
            has_more: true,
        },
    );
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("↑ older history"),
        "older-history banner should be rendered: {screen}"
    );

    press(&mut app, "]c");
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminal");
    terminal.draw(|f| app.draw(f)).expect("draw");
    let theme = dovetail_tui::Theme::default();
    let buffer = terminal.backend().buffer();
    let mut highlighted = false;
    for y in 0..buffer.area.height {
        let row: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        if let Some(at) = row.find("rust  [copy]") {
            let badge_x = row[..at].chars().count() as u16 + 6;
            assert_eq!(buffer[(badge_x, y)].bg, theme.selected().bg.unwrap());
            highlighted = true;
        }
    }
    assert!(
        highlighted,
        "header_line +1 banner offset should highlight the exact [copy] row"
    );

    assert_eq!(
        press(&mut app, "y"),
        vec![Command::App(AppCommand::Copy {
            text: "fn banner_ok() {}".into(),
        })]
    );
}

#[test]
fn folded_turn_drops_its_code_blocks_from_navigation_and_copy() {
    let mut snap = world();
    snap.agents[0].status = AgentStatus::Idle;
    snap.conversations.insert(
        agent_id("coordinator"),
        ConversationTail {
            entries: vec![
                entry(1, NOW_MS - 40_000, EntryKind::User, "first turn"),
                entry(
                    2,
                    NOW_MS - 30_000,
                    EntryKind::Assistant,
                    "```rust\nlet hidden = 1;\n```",
                ),
                entry(3, NOW_MS - 20_000, EntryKind::User, "second turn"),
                entry(
                    4,
                    NOW_MS - 10_000,
                    EntryKind::Assistant,
                    "```sh\necho visible\n```",
                ),
            ],
            has_more: false,
        },
    );
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    // Use a short viewport and jump to the top so the cursor is on turn 1.
    render(&mut app, 100, 14);
    press(&mut app, "gg");
    render(&mut app, 100, 14);
    press(&mut app, "zC");
    let screen = render(&mut app, 100, 24);
    assert!(screen.contains("entries folded"), "{screen}");

    // Only turn 2's code block remains selectable and copyable.
    press(&mut app, "]c");
    let screen = render(&mut app, 100, 24);
    assert!(
        screen.contains("code block 1/1 (sh) · y to copy"),
        "{screen}"
    );
    assert_eq!(
        press(&mut app, "y"),
        vec![Command::App(AppCommand::Copy {
            text: "echo visible".into(),
        })]
    );
}

#[test]
fn code_block_keys_show_note_when_no_code_blocks_exist() {
    let mut snap = world();
    snap.agents[0].status = AgentStatus::Idle;
    snap.conversations.insert(
        agent_id("coordinator"),
        ConversationTail {
            entries: vec![
                entry(1, NOW_MS - 20_000, EntryKind::User, "hello"),
                entry(2, NOW_MS - 10_000, EntryKind::Assistant, "just plain prose"),
            ],
            has_more: false,
        },
    );
    let mut app = app_with(snap);
    app.on_key(key('h'), 0);
    render(&mut app, 100, 30);

    assert!(press(&mut app, "]c").is_empty());
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("no code blocks in this conversation"),
        "{screen}"
    );

    assert!(press(&mut app, "[c").is_empty());
    let screen = render(&mut app, 100, 30);
    assert!(
        screen.contains("no code blocks in this conversation"),
        "{screen}"
    );

    assert!(press(&mut app, "y").is_empty());
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("no code blocks to copy"), "{screen}");

    // Running `:copy-code` in a non-conversation buffer (tree) shows a note and emits nothing.
    app.on_key(key('l'), 10);
    assert_ne!(app.focus(), RegionId::Main);
    type_keys(&mut app, ":copy-code");
    app.on_key(enter(), 20);
    assert!(app.take_commands().is_empty());
    let screen = render(&mut app, 100, 30);
    assert!(screen.contains("no code blocks in this view"), "{screen}");
}
