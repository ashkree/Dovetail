//! Integration tests for the `activity` domain: inbox permissions and questions, status
//! updates, peer messages, and usage/rate-limit events.

mod common;

use common::*;

use dovetail_api::inbox::InboxCommand;
use dovetail_api::{
    Command,
    agent::{AgentKind, AgentStatus, PermissionMode},
    conversation::EntryKind,
    inbox::{InboxKind, OptionMark, PermissionAnswer, QuestionAnswer, QuestionOption},
};
use dovetail_core::config::Config;
use dovetail_driver::{ControlAnswer, ReplayOptions, Sent};
use dovetail_tools::report::{AddOption, AskQuestion, AskUser, ReportTool, WithdrawQuestion};
use dovetail_tools::{Tool, report::ReportStatus};

#[test]
fn a_peer_message_becomes_an_agent_message_entry() {
    let fake = fixture("peer_message");
    let mut h = Harness::start(fake, true, Config::default());
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the reply", |s| finished_turns(s) == 1);
    let entries = h.entries(COORDINATOR);
    let text =
        dovetail_api::conversation::agent_message_text("scout", false, "The report.\nSecond line.");
    assert!(
        entries.contains(&(EntryKind::AgentMessage, text)),
        "{entries:?}"
    );
    assert!(
        !entries
            .iter()
            .any(|(k, t)| *k == EntryKind::Notice && t.contains("scout"))
    );
}

/// Task #26: Claude Code 2.1.319 can send a `rate_limit_event` with only the weekly window
/// (`rate_limit_week_only` holds the live line). The core reports the weekly window and no 5-hour
/// one; the header turns that into `5h —` (dovetail-tui `usage_header` tests).
#[test]
fn a_rate_limit_event_with_only_the_weekly_window_reaches_the_ui_as_such() {
    let mut h = Harness::start(fixture("rate_limit_week_only"), true, Config::default());
    prompt(&h, "Reply with exactly the word: alpha");
    h.wait_for("the usage limits", |s| s.usage.seven_day.is_some());
    assert_eq!(s_util(&h.snap.usage.seven_day), Some(0.06));
    assert_eq!(
        h.snap.usage.seven_day.as_ref().and_then(|w| w.resets_at_ms),
        Some(1_794_754_800_000)
    );
    assert_eq!(h.snap.usage.five_hour, None);
    h.quit();
}

#[test]
fn concurrent_permissions_are_answered_in_any_order_and_non_auto_init_warns() {
    let fake = fixture("concurrent_permissions").with_options(ReplayOptions {
        wait_for_answers: true,
        ..ReplayOptions::default()
    });
    let mut h = Harness::start(fake.clone(), true, Config::default());
    prompt(&h, "read two files");
    h.wait_for("two permission requests", |s| {
        s.inbox
            .iter()
            .filter(|i| matches!(i.kind, InboxKind::Permission { .. }))
            .count()
            == 2
    });
    // The fixture's init reports `default`: run as manual and warn.
    assert!(h.snap.warnings.iter().any(|w| w.text.contains("not auto")));
    let coordinator = h
        .snap
        .agents
        .iter()
        .find(|a| a.kind == AgentKind::Coordinator)
        .unwrap();
    assert_eq!(coordinator.permission_mode, PermissionMode::Manual);

    let ids: Vec<_> = h.snap.inbox.iter().map(|i| i.id).collect();
    // The second first, then the first: neither blocks the other.
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: ids[1],
        answer: PermissionAnswer::Allow,
    }));
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: ids[0],
        answer: PermissionAnswer::AllowAlways,
    }));
    h.wait_for("the reply", |s| finished_turns(s) == 1);
    let answers: Vec<_> = fake
        .sent()
        .into_iter()
        .filter_map(|s| match s {
            Sent::Answer { id, answer } => Some((id, answer)),
            _ => None,
        })
        .collect();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0].1, ControlAnswer::allow());
    // "Always allow" sends the offered rule, kept to this session (never written to the repo).
    match &answers[1].1 {
        ControlAnswer::Allow {
            updated_permissions,
            ..
        } => assert_eq!(updated_permissions[0]["destination"], "session"),
        other => panic!("{other:?}"),
    }
    assert!(
        h.entries(COORDINATOR)
            .contains(&(EntryKind::Assistant, "uno dos".into()))
    );
    h.quit();
}

#[test]
fn a_subagents_permission_request_reaches_the_inbox_marked_as_its() {
    let fake = fixture("subagent_permission").with_options(ReplayOptions {
        wait_for_answers: true,
        ..ReplayOptions::default()
    });
    let mut h = Harness::start(fake, true, Config::default());
    prompt(&h, "foreground subagent");
    h.wait_for("the request", |s| {
        s.inbox.iter().any(|i| {
            matches!(&i.kind, InboxKind::Permission { reason: Some(r), .. } if r.starts_with("from subagent"))
        })
    });
    // The foreground subagent is a node under the coordinator while it runs.
    let sub = subagent(&h.snap).expect("a subagent node");
    assert_eq!(sub.kind, AgentKind::Subagent { background: false });
    assert_eq!(sub.name, "Read one.txt file");
    assert_eq!(sub.status, AgentStatus::Working);
    let id = h.snap.inbox[0].id;
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item: id,
        answer: PermissionAnswer::Deny { message: None },
    }));
    h.wait_for("the reply", |s| finished_turns(s) == 1);
    let sub = subagent(&h.snap).expect("a subagent node");
    assert_eq!(sub.status, AgentStatus::Done);
    let progress = sub.progress.as_ref().expect("progress");
    assert_eq!(progress.tool_uses, 1);
    assert!(
        progress
            .summary
            .as_deref()
            .is_some_and(|s| s.contains("uno")),
        "{progress:?}"
    );
    h.quit();
}

#[test]
fn report_status_sets_the_line_cut_at_120_characters() {
    let mut h = Harness::start(fixture("plain_turn"), true, Config::default());
    let socket = h.socket();
    let (text, is_error) = result_text(socket_call(
        &socket,
        tool(
            COORDINATOR,
            Tool::Report(ReportTool::ReportStatus(ReportStatus {
                status: format!("{}\nsecond line", "x".repeat(200)),
            })),
        ),
    ));
    assert!(!is_error, "{text}");
    h.wait_for("the status line", |s| {
        s.agents.iter().any(|a| a.status_line.len() == 120)
    });

    h.quit();
}

#[test]
fn ask_user_returns_at_once_and_an_inbox_answer_arrives_as_a_message() {
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    // `socket_call` times out after 5 s, so a held call would fail here.
    let (text, is_error) = ask(&h, "Which port?");
    assert!(!is_error && text.starts_with("Question sent"), "{text}");
    h.wait_for("the question", |s| open_questions(s).len() == 1);
    // It is in the conversation too.
    assert!(
        h.entries(COORDINATOR)
            .iter()
            .any(|(k, t)| *k == EntryKind::Notice && t.contains("Which port?")),
        "{:?}",
        h.entries(COORDINATOR)
    );
    let id = open_questions(&h.snap)[0];
    h.send(Command::Inbox(InboxCommand::AnswerQuestion {
        item: id,
        text: "8080".into(),
    }));
    wait_sent(&fake, "Answer to your question 'Which port?': 8080");
    h.wait_for("the item to clear", |s| open_questions(s).is_empty());
    h.quit();
}

#[test]
fn a_chat_message_leaves_the_question_open_to_be_answered() {
    let fake = fixture("plain_turn");
    let mut h = Harness::start(fake.clone(), true, Config::default());
    ask(&h, "Which port?");
    ask(&h, "Which host?");
    h.wait_for("both questions", |s| open_questions(s).len() == 2);
    let [port, host] = open_questions(&h.snap)[..] else {
        panic!("two questions");
    };
    prompt(&h, "8080 on localhost");
    wait_sent(&fake, "8080 on localhost");
    h.wait_for("the reply", |s| finished_turns(s) == 1);
    assert_eq!(open_questions(&h.snap), [port, host], "both still open");

    h.send(Command::Inbox(InboxCommand::AnswerQuestion {
        item: port,
        text: "8080".into(),
    }));
    wait_sent(&fake, "Answer to your question 'Which port?': 8080");
    // The agent takes the other back, which the chat had settled.
    let withdraw = Tool::Report(ReportTool::WithdrawQuestion(WithdrawQuestion {
        question: host,
    }));
    let (text, is_error) = h.call(withdraw);
    assert!(!is_error, "{text}");
    h.wait_for("no question left", |s| open_questions(s).is_empty());
    h.quit();
}

/// A round of questions with options. Talking about one leaves it open; only the agent that
/// asked can add an answer to it; and all the answers reach that agent as one message.
#[test]
fn a_round_is_talked_about_and_answered_as_one_message() {
    let fake = fixture("plain_turn");
    let dir = real_tempdir();
    let paths = test_paths(dir.path());
    seed(
        &paths,
        session_row(
            "slice-a",
            AgentKind::Slice,
            None,
            dir.path(),
            dir.path().join("t.jsonl"),
            None,
        ),
    );
    let mut h = Harness::start_on(fake.clone(), paths);
    let question = |text: &str, labels: [&str; 2]| AskQuestion {
        question: text.into(),
        title: None,
        options: labels
            .map(|label| QuestionOption {
                label: label.into(),
                why: "it is".into(),
                mark: None,
            })
            .into(),
    };
    // Two answers that read the same are refused, and nothing of the round is raised.
    let (text, is_error) = h.call(Tool::Report(ReportTool::AskUser(AskUser {
        question: String::new(),
        title: None,
        options: Vec::new(),
        questions: vec![
            question("Fine?", ["Yes", "No"]),
            question("Twice?", ["Same", " Same\n"]),
        ],
    })));
    assert!(is_error && text.contains("twice"), "{text}");
    let (text, is_error) = h.call(Tool::Report(ReportTool::AskUser(AskUser {
        question: String::new(),
        title: Some("Tags".into()),
        options: Vec::new(),
        questions: vec![
            question("One tag or several?", ["One", "Several"]),
            question("Show them?", ["Yes", "No"]),
        ],
    })));
    assert!(!is_error, "{text}");
    h.wait_for("the round", |s| open_questions(s).len() == 2);
    let [first, second] = open_questions(&h.snap)[..] else {
        panic!("two questions");
    };
    assert!(h.snap.inbox.iter().all(|i| i.round == Some(first)));

    h.send(Command::Inbox(InboxCommand::TalkAbout {
        item: first,
        text: "what about two at most?".into(),
        attachments: Vec::new(),
    }));
    wait_sent_containing(&fake, "1. One (recommended): it is");
    wait_sent_containing(&fake, "The user writes: what about two at most?");
    let shown = (
        EntryKind::User,
        "About \"One tag or several?\"\n\nwhat about two at most?".to_owned(),
    );
    h.wait_until("the words in the chat", |h| {
        h.entries(COORDINATOR).contains(&shown)
    });
    assert_eq!(open_questions(&h.snap).len(), 2, "still open");

    let add = |agent: &str| {
        let call = Tool::Report(ReportTool::AddOption(AddOption {
            question: first,
            // Kept to one line, so it cannot pass for two numbered options.
            label: "Two at\nmost".into(),
            why: "your idea".into(),
            mark: OptionMark::Yours,
        }));
        result_text(socket_call(&h.socket(), tool(agent, call)))
    };
    let (text, is_error) = add("slice-a");
    assert!(is_error, "{text}");
    let (text, is_error) = add(COORDINATOR);
    assert!(!is_error && text.contains("option 3"), "{text}");
    h.wait_for("the added option", |s| {
        s.inbox.iter().any(|i| i.options.len() == 3)
    });
    let picked = h.snap.inbox.iter().find(|i| i.id == first).unwrap();
    let picked = picked.answer_from("3");
    assert_eq!(picked, "Two at most");

    let before = fake.user_messages().len();
    h.send(Command::Inbox(InboxCommand::AnswerRound {
        answers: vec![
            QuestionAnswer {
                item: first,
                text: picked,
            },
            QuestionAnswer {
                item: second,
                text: "Yes".into(),
            },
        ],
    }));
    h.wait_for("the round to clear", |s| open_questions(s).is_empty());
    wait_sent(
        &fake,
        "Answers to your questions:\n- 'One tag or several?': Two at most\n- 'Show them?': Yes",
    );
    assert_eq!(fake.user_messages().len(), before + 1);
    h.quit();
}

/// Claude Code with no login says so on the message it writes itself (the fixture is a recorded
/// run). The warning tells the user what to do, and goes once a session gets an answer.
#[test]
fn a_missing_login_is_a_warning_until_a_session_works() {
    let fake = fixture("not_logged_in").with_options(ReplayOptions {
        pause_before: vec![3],
        ..ReplayOptions::default()
    });
    let mut h = Harness::start(fake.clone(), true, Config::default());
    prompt(&h, "hi");
    h.wait_for("the warning", |s| {
        s.warnings
            .iter()
            .any(|w| w.is_login() && w.text.contains("/login"))
    });
    prompt(&h, "again");
    wait_sent(&fake, "again");
    fake.resume();
    h.wait_for("the warning to go", |s| {
        !s.warnings.iter().any(|w| w.is_login())
    });
    h.quit();
}
