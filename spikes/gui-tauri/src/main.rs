//! Throwaway spike: a React page in a Tauri window that holds only the messages on screen.
//! Rust keeps the whole chat and hands out pages of it. `measure.py` starts it and reads the
//! `MARK` lines. Settings come from the environment:
//!
//! - `SPIKE_MODE`: `empty` (no page content), `paged` (only messages near the screen) or `full`
//!   (every message in the page, plus seven more chats in its memory, as the old GUI did);
//! - `SPIKE_TOTAL`: how many messages the chat has;
//! - `SPIKE_QUICK`: stop after the first memory reading, without scrolling;
//! - `SPIKE_JS_FORMAT`: the page formats the markdown itself (react-markdown), not Rust;
//! - `SPIKE_SETTLE`: seconds to sit still before each reading;
//! - `SPIKE_TUNE`: any of `nohw` (no GPU) and `cache` (smallest web cache), comma-separated.

use std::time::Instant;

use pulldown_cmark::{Event, Options, Parser, html};
use serde::Serialize;
use tauri::{Manager, State};

#[derive(Serialize, Clone)]
struct Entry {
    id: usize,
    who: &'static str,
    time: String,
    text: String,
    /// The text as HTML, when Rust does the formatting.
    html: Option<String>,
}

#[derive(Serialize)]
struct Info {
    mode: String,
    total: usize,
    quick: bool,
    settle: u64,
}

struct Chat {
    started: Instant,
    mode: String,
    entries: Vec<Entry>,
}

const TEXTS: [&str; 6] = [
    "Where are we with the Mac build? I need it before the weekend.",
    "**It builds on a Mac now.** Two tests still fail, and both are about how file changes are reported.\n\n- **Folders and clipboard** work on both systems.\n- **Memory limits** come last. They are the one part that can wait.\n\n| Part | Linux | Mac |\n|---|---|---|\n| Build | Passes | Passes |\n| Tests | Passes | 2 failing |\n| Install script | Passes | Not tried |\n\nThe fix is in `settings/live.rs`. I'll tell you when both pass.",
    "Core has landed its part. Every message now keeps its tag, old ones included.\n\n```rust\npub fn tag(entry: &Entry) -> Option<&Tag> {\n    entry.effort.as_ref().map(|e| &e.tag)\n}\n```\n\nScreens can start on the filter as soon as it gets the code.",
    "Good. Start on the chat filter as well.",
    "Started. It already has a question for you: **which key should filter chats**. The planned one opens Efforts today, so pressing it would do two things at once. I would use `Space F`, because it is free and close to the one we planned.",
    "Done, and a fresh reviewer checked it against the plan.\n\nWhat I settled without asking:\n\n1. Old messages get their tag from the goal they belonged to.\n2. The filter clears when you leave the chat.\n3. Search shows the tag beside each result.\n\nBoth areas are off again. They keep their notes for next time.",
];

fn entries(total: usize) -> Vec<Entry> {
    (0..total)
        .map(|id| Entry {
            id,
            who: if matches!(id % 6, 0 | 3) { "You" } else { "Coordinator" },
            time: format!("{:02}:{:02}", 8 + id / 60 % 12, id % 60),
            text: format!("{} ({id})", TEXTS[id % 6]),
            html: None,
        })
        .collect()
}

/// Markdown to HTML. HTML inside a message is shown as text, never run.
fn to_html(text: &str) -> String {
    let events = Parser::new_ext(text, Options::ENABLE_TABLES).map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        other => other,
    });
    let mut out = String::with_capacity(text.len() * 2);
    html::push_html(&mut out, events);
    out
}

#[tauri::command]
fn info(chat: State<Chat>) -> Info {
    Info { mode: chat.mode.clone(), total: chat.entries.len(), quick: std::env::var_os("SPIKE_QUICK").is_some(), settle: std::env::var("SPIKE_SETTLE").ok().and_then(|s| s.parse().ok()).unwrap_or(5) }
}

#[tauri::command]
fn page(chat: State<Chat>, start: usize, count: usize) -> Vec<Entry> {
    let format = std::env::var_os("SPIKE_JS_FORMAT").is_none();
    let shown = chat.entries.iter().skip(start).take(count).cloned();
    shown.map(|e| Entry { html: format.then(|| to_html(&e.text)), ..e }).collect()
}

#[tauri::command]
fn mark(chat: State<Chat>, name: String) {
    eprintln!("MARK {} {name}", chat.started.elapsed().as_millis());
}

fn main() {
    let started = Instant::now();
    let var = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
    let total = var("SPIKE_TOTAL", "2000").parse().expect("SPIKE_TOTAL is a number");
    let tune = var("SPIKE_TUNE", "");
    tauri::Builder::default()
        .manage(Chat { started, mode: var("SPIKE_MODE", "paged"), entries: entries(total) })
        .invoke_handler(tauri::generate_handler![info, page, mark])
        .setup(move |app| {
            let window = app.get_webview_window("main").expect("the main window");
            #[cfg(target_os = "linux")]
            window.with_webview(move |webview| {
                use webkit2gtk::{
                    CacheModel, HardwareAccelerationPolicy, SettingsExt, WebContextExt, WebViewExt,
                };
                let view = webview.inner();
                if tune.contains("nohw") && let Some(settings) = WebViewExt::settings(&view) {
                    settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
                }
                if tune.contains("cache") && let Some(context) = view.context() {
                    context.set_cache_model(CacheModel::DocumentViewer);
                }
            })?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the window runs");
}
