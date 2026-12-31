//! What is open beside the chat: a permission request, questions ([`super::round`]), a
//! research task ([`super::report`]), a worker ([`super::worker`]) or a file ([`super::file`]).
//!
//! The user judges a request by what it shows, so every field of its input is on the page, whole.
//! Everything from outside goes to the page as text, never as HTML, with the characters nobody
//! can see written out ([`format::visible`]).

use std::collections::BTreeSet;

use dovetail_api::Snapshot;
use dovetail_api::agent::{AgentId, AgentKind};
use dovetail_api::effort::BuildId;
use dovetail_api::inbox::{
    CLOSE_EFFORT_PERMISSION, CONFIG_CHANGE_PERMISSION, InboxId, InboxItem, InboxKind,
    PLAN_PERMISSION, RELEASE_TAKEOVER_PERMISSION, REMOVE_WORKTREE_PERMISSION,
    REOPEN_EFFORT_PERMISSION, START_JOB_PERMISSION, START_SLICE_PERMISSION, TASK_DONE_PERMISSION,
    UPGRADE_READY_PERMISSION,
};
use dovetail_api::task::TaskId;
use serde::Serialize;
use serde_json::{Map, Value};

use super::board::Board;
use super::round::{self, Round};
use super::{Shown, Tone, area, board, build, file, home, idea, report, tone, worker};
use crate::format::visible;
use crate::host::{HostView, Runner};
use crate::state::State;

/// The permission items that Dovetail raises itself. All others are a session that stopped in the
/// middle of its turn, waiting to go on.
const OWN: [&str; 10] = [
    PLAN_PERMISSION,
    START_SLICE_PERMISSION,
    START_JOB_PERMISSION,
    REMOVE_WORKTREE_PERMISSION,
    RELEASE_TAKEOVER_PERMISSION,
    UPGRADE_READY_PERMISSION,
    CLOSE_EFFORT_PERMISSION,
    REOPEN_EFFORT_PERMISSION,
    TASK_DONE_PERMISSION,
    CONFIG_CHANGE_PERMISSION,
];

/// What is open beside the chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Page {
    /// Nothing.
    Closed {
        /// A request or a question that opens by itself, once the user is not typing.
        #[cfg_attr(test, ts(type = "number | null"))]
        due: Option<u64>,
        /// `due` is a question: what is in the message box would become words about it.
        due_question: bool,
    },
    /// A permission request.
    Request(Box<Request>),
    /// Questions.
    Round(Box<Round>),
    /// A research task.
    Report(Box<report::Report>),
    /// A worker.
    Worker(Box<worker::WorkerPage>),
    /// A task.
    Task(Box<board::TaskPage>),
    /// Work to try.
    Build(Box<build::BuildPage>),
    /// The goals.
    Goals(Box<board::Goals>),
    /// The usage limits.
    Usage(Box<board::Usage>),
    /// The settings.
    Settings(Box<board::SettingsPage>),
    /// An idea, beside its chat.
    Idea(Box<idea::IdeaPage>),
    /// A file.
    File(Box<file::ViewedFile>),
}

/// A permission request, ready to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Request {
    /// The inbox item, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub item: u64,
    /// The open project's id, for `Act`: every project counts its items from one.
    pub project: String,
    /// Who asks, such as "The coordinator asks you".
    pub who: String,
    /// The colour of a worker.
    pub tone: Option<Tone>,
    /// How many more from the same one wait after this.
    pub more: u32,
    /// What it wants, as one question.
    pub title: String,
    /// What to know before saying yes.
    pub cautions: Vec<String>,
    /// Why it wants it.
    pub why: Vec<String>,
    /// The command, the change or the text, whole.
    pub blocks: Vec<Block>,
    /// A plan, as HTML; empty for anything else.
    pub plan: String,
    /// Everything else it sent along.
    pub facts: Vec<Fact>,
    /// What can be changed about it before the answer.
    pub offers: Vec<board::Offer>,
    /// What "Always allow" adds; empty when there is no rule to add.
    pub always: Vec<String>,
    /// The word on the button for yes.
    pub yes: String,
    /// The word on the button for no.
    pub no: String,
    /// Yes is the main thing to press: not for what destroys something.
    pub main: bool,
    /// A reason for no can be given.
    pub reason: bool,
    /// Why yes cannot be said here.
    pub blocked: Option<String>,
}

/// A piece of text under a name: a command, or what changes in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Block {
    /// What it is, or the file's name.
    pub name: String,
    /// Its lines.
    pub lines: Vec<Line>,
    /// The text as it was sent, for "Copy".
    pub copy: String,
}

/// One line of a [`Block`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Line {
    /// Whether it is added or taken away.
    pub change: Option<Change>,
    /// The line.
    pub text: String,
}

/// What a change does with a [`Line`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// Added.
    Add,
    /// Taken away.
    Del,
}

/// A name and a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Fact {
    /// What it is.
    pub name: String,
    /// The value.
    pub value: String,
}

/// The page that `shown` names.
pub fn page(state: &State, shown: &Shown, host: &HostView) -> Page {
    let snap = state.snap();
    if let Some(looking) = &shown.file {
        return Page::File(Box::new(file::view(looking)));
    }
    if let Some(reading) = shown.report.as_ref().filter(|r| !r.away) {
        return Page::Report(Box::new(report::view(snap, reading)));
    }
    if let Some(looking) = &shown.worker {
        return Page::Worker(Box::new(worker::view(snap, looking)));
    }
    if let Some(looking) = &shown.board {
        let page = match looking.board {
            Board::Task { task } => board::task(snap, TaskId(task)).map(|t| Page::Task(t.into())),
            Board::Build { build } => {
                build::page(snap, BuildId(build)).map(|b| Page::Build(b.into()))
            }
            Board::Goals => Some(Page::Goals(board::goals(snap).into())),
            Board::Usage => Some(Page::Usage(board::usage(looking).into())),
            Board::Settings => Some(Page::Settings(board::settings(snap, looking).into())),
        };
        if let Some(page) = page {
            return page;
        }
    }
    if let Some(item) = shown.page.and_then(|id| permission(snap, id)) {
        return Page::Request(Box::new(request(snap, item, host)));
    }
    if let (Some(_), Some(opened)) = (shown.page, &shown.round) {
        return Page::Round(Box::new(round::round(snap, shown, opened)));
    }
    if let Some(idea) = idea::on_page(snap, shown) {
        return Page::Idea(Box::new(idea::view(snap, idea)));
    }
    let due = due(snap, shown);
    Page::Closed {
        due: due.map(|i| i.id.0),
        due_question: due.is_some_and(|i| matches!(i.kind, InboxKind::Question { .. })),
    }
}

/// The permission item `id`, if it still waits.
pub fn permission(snap: &Snapshot, id: InboxId) -> Option<&InboxItem> {
    let item = snap.inbox.iter().find(|i| i.id == id)?;
    matches!(item.kind, InboxKind::Permission { .. }).then_some(item)
}

/// Whether `item` holds up a turn until it is answered.
fn holds(item: &InboxItem) -> bool {
    matches!(&item.kind, InboxKind::Permission { tool, .. } if !OWN.contains(&tool.as_str()))
}

/// Whether `item` asks for the go of a plan.
fn is_plan(item: &InboxItem) -> bool {
    matches!(&item.kind, InboxKind::Permission { tool, .. } if tool == PLAN_PERMISSION)
}

/// The request that `agent` cannot go on without, the oldest first.
pub fn asks(snap: &Snapshot, agent: &AgentId) -> Option<u64> {
    let items = snap.inbox.iter().filter(|i| i.agent == *agent && holds(i));
    items.map(|i| i.id.0).min()
}

/// What the one the user talks to (the coordinator, and on Home the greeter) asks and has not
/// been on the page yet: a request it cannot go on without first, then a question or a plan. Everybody
/// else's waits until the user opens it.
fn due<'a>(snap: &'a Snapshot, shown: &Shown) -> Option<&'a InboxItem> {
    let talks = if snap.started_at_home {
        AgentKind::Home
    } else {
        AgentKind::Coordinator
    };
    let agent = snap.agents.iter().find(|a| a.kind == talks)?;
    let new = snap.inbox.iter().filter(|i| {
        i.agent == agent.id
            && !shown.seen.contains(&i.id)
            && (holds(i) || matches!(i.kind, InboxKind::Question { .. }) || is_plan(i))
    });
    new.min_by_key(|i| (!holds(i), i.id))
}

/// Everything that waits for an answer, in the order it arrived: what `n` goes through. A round
/// of questions is one stop, its first: they are on the page together.
pub fn waiting(snap: &Snapshot) -> Vec<&InboxItem> {
    let mut items: Vec<_> = snap
        .inbox
        .iter()
        .filter(|i| {
            matches!(
                i.kind,
                InboxKind::Permission { .. }
                    | InboxKind::Question { .. }
                    | InboxKind::Proposal { .. }
            )
        })
        .collect();
    items.sort_by_key(|i| i.id);
    let mut rounds = BTreeSet::new();
    items.retain(|i| i.round.is_none_or(|r| rounds.insert((&i.agent, r))));
    items
}

/// The request from the same agent that is next after `answered`: one that holds its turn comes
/// first.
pub fn next_from(snap: &Snapshot, agent: &AgentId, answered: InboxId) -> Option<InboxId> {
    let mut others = snap.inbox.iter().filter(|i| {
        i.agent == *agent && i.id != answered && matches!(i.kind, InboxKind::Permission { .. })
    });
    let first = others.next()?;
    let best = others.fold(first, |best, i| {
        if (!holds(i), i.id) < (!holds(best), best.id) {
            i
        } else {
            best
        }
    });
    Some(best.id)
}

/// What the page calls `agent` at the start of a sentence.
pub fn name(snap: &Snapshot, agent: &AgentId) -> String {
    match snap.agents.iter().find(|a| a.id == *agent) {
        Some(a) if a.kind == AgentKind::Coordinator => "The coordinator".into(),
        Some(a) if a.kind == AgentKind::Home => "Dovetail".into(),
        Some(a) => match idea::of(snap, agent) {
            Some(idea) => format!("The chat about “{}”", visible(&idea.title)),
            None => a.name.clone(),
        },
        None => agent.0.clone(),
    }
}

/// The parts of a request that depend on what it asks.
#[derive(Default)]
struct Asks {
    title: String,
    cautions: Vec<String>,
    why: Vec<String>,
    blocks: Vec<Block>,
    plan: String,
    facts: Vec<Fact>,
    offers: Vec<board::Offer>,
    yes: &'static str,
    no: &'static str,
    /// No is safer: yes is not filled.
    destroys: bool,
    /// No takes no reason.
    silent: bool,
}

fn request(snap: &Snapshot, item: &InboxItem, host: &HostView) -> Request {
    let InboxKind::Permission {
        tool,
        input,
        reason,
        suggestions,
    } = &item.kind
    else {
        unreachable!("only permission items are shown as requests");
    };
    let mut fields = Fields::new(input);
    let mut asks = match tool.as_str() {
        START_SLICE_PERMISSION => start_worker(snap, &mut fields),
        START_JOB_PERMISSION => start_job(snap, &mut fields),
        PLAN_PERMISSION => plan(snap, &mut fields),
        REMOVE_WORKTREE_PERMISSION => remove_worktree(snap, item, &mut fields),
        RELEASE_TAKEOVER_PERMISSION => release_lock(&mut fields),
        UPGRADE_READY_PERMISSION => upgrade(&mut fields),
        CLOSE_EFFORT_PERMISSION => effort(&mut fields, "Close", "Close it", "Keep it open"),
        REOPEN_EFFORT_PERMISSION => effort(&mut fields, "Reopen", "Reopen it", "Leave it closed"),
        TASK_DONE_PERMISSION => task_done(&mut fields),
        CONFIG_CHANGE_PERMISSION => settings(&mut fields),
        _ => from_claude(tool, &mut fields),
    };
    // What Dovetail did not know to look for is shown all the same.
    fields.rest(&mut asks);
    if let Some(reason) = reason {
        asks.why.insert(0, visible(reason));
    }
    if let Some(title) = &item.title {
        asks.why.insert(0, format!("It says: {}", visible(title)));
    }
    let joined = matches!(
        host,
        HostView::Connected {
            by: Runner::Terminal
        }
    );
    let restarting = input.get("restarting").and_then(Value::as_bool) == Some(true);
    let blocked = match tool == UPGRADE_READY_PERMISSION {
        true if restarting => Some("You said yes already."),
        true if joined => Some("Say yes in the terminal app: the upgrade restarts it."),
        _ => None,
    };
    let by_dovetail = [
        UPGRADE_READY_PERMISSION,
        RELEASE_TAKEOVER_PERMISSION,
        REMOVE_WORKTREE_PERMISSION,
    ];
    let who = if by_dovetail.contains(&tool.as_str()) {
        "Dovetail".into()
    } else {
        name(snap, &item.agent)
    };
    let others = snap.inbox.iter().filter(|i| {
        i.agent == item.agent && i.id != item.id && matches!(i.kind, InboxKind::Permission { .. })
    });
    Request {
        item: item.id.0,
        project: snap
            .project
            .as_ref()
            .map_or_else(String::new, |p| p.id.0.clone()),
        who: format!("{who} asks you"),
        tone: tone(snap, &item.agent),
        more: others.count().try_into().unwrap_or(u32::MAX),
        title: asks.title,
        cautions: asks.cautions,
        why: asks.why,
        blocks: asks.blocks,
        plan: asks.plan,
        facts: asks.facts,
        offers: asks.offers,
        always: suggestions.iter().map(|s| visible(&s.label)).collect(),
        yes: asks.yes.into(),
        no: asks.no.into(),
        main: !asks.destroys,
        reason: !asks.silent,
        blocked: blocked.map(Into::into),
    }
}

/// A request of Claude Code's, told by what its input holds rather than by the tool's name, which
/// differs between versions.
fn from_claude(tool: &str, fields: &mut Fields) -> Asks {
    let mut asks = Asks {
        yes: "Allow",
        no: "Deny",
        ..Asks::default()
    };
    let path = fields
        .text("file_path")
        .or_else(|| fields.text("notebook_path"));
    let file = path.as_deref().map(|p| visible(&home::short(p)));
    let named = |what: &str| file.clone().unwrap_or_else(|| what.to_owned());
    if let Some(command) = fields.text("command") {
        asks.title = "May it run this command?".into();
        asks.blocks.push(block("Command", &command));
        if let Some(said) = fields.text("description") {
            asks.why.push(format!("It says: {}", visible(&said)));
        }
        if fields.flag("dangerouslyDisableSandbox") {
            asks.cautions
                .push("It asks to run outside the sandbox.".into());
        }
    } else if let Some((old, new)) = fields.change() {
        asks.title = "May it change this file?".into();
        asks.blocks.push(diff(&named("The change"), &old, &new));
        if fields.flag("replace_all") {
            asks.why
                .push("It changes every place where this text is found.".into());
        }
    } else if let Some(edits) = fields.edits() {
        asks.title = "May it change this file?".into();
        let count = edits.len();
        for (n, edit) in edits.into_iter().enumerate() {
            let every = if edit.every { ", every place" } else { "" };
            let name = format!(
                "{} · change {} of {count}{every}",
                named("The change"),
                n + 1
            );
            asks.blocks.push(diff(&name, &edit.old, &edit.new));
        }
    } else if let Some(content) = fields.text("content").filter(|_| path.is_some()) {
        asks.title = "May it write this file?".into();
        asks.why
            .push("This replaces the whole file, if there is one.".into());
        asks.blocks.push(block(&named("The file"), &content));
    } else if let Some(source) = fields.text("new_source") {
        asks.title = "May it change this notebook?".into();
        asks.blocks.push(block(&named("The cell"), &source));
    } else if path.is_some() {
        asks.title = format!("May it use {} on this file?", visible(tool));
        asks.blocks.push(block("File", &named("")));
    } else if let Some(url) = fields.text("url") {
        asks.title = "May it open this web page?".into();
        asks.blocks.push(block("Address", &url));
    } else if let Some(query) = fields.text("query") {
        asks.title = "May it search for this?".into();
        asks.blocks.push(block("Search", &query));
    } else {
        asks.title = match tool.strip_prefix("mcp__").and_then(|t| t.split_once("__")) {
            Some((server, name)) => {
                format!("May it use {} from {}?", visible(name), visible(server))
            }
            None => format!("May it use {}?", visible(tool)),
        };
    }
    // A change or a file shows its whole name above it, unless it has no lines of its own.
    if let (Some(path), true) = (&path, asks.blocks.is_empty()) {
        asks.facts.push(fact("File", path));
    }
    asks.facts.push(fact("Tool", tool));
    asks
}

fn start_worker(snap: &Snapshot, fields: &mut Fields) -> Asks {
    let name = fields.text("name").unwrap_or_default();
    let mut asks = Asks {
        title: format!("Start a worker called {}?", visible(&name)),
        yes: "Start it",
        no: "Do not start it",
        ..Asks::default()
    };
    if let Some(task) = fields.number("task") {
        let title = snap.tasks.iter().find(|t| t.id.0 == task);
        let title = title.map_or_else(String::new, |t| format!(" {}", t.title));
        asks.facts.push(fact("Task", &format!("#{task}{title}")));
    }
    for (key, name) in [
        ("repo", "Repo"),
        ("driver", "Runs on"),
        ("model", "Model"),
        ("effort", "Effort"),
    ] {
        if let Some(value) = fields.text(key) {
            asks.facts.push(fact(name, &value));
        }
    }
    if let Some(brief) = fields.text("brief") {
        asks.blocks.push(block("Its brief", &brief));
    }
    asks
}

/// A job for an area: what a worker's start shows, and whether it is reviewed.
fn start_job(snap: &Snapshot, fields: &mut Fields) -> Asks {
    let area = fields.text("area").unwrap_or_default();
    let mut asks = Asks {
        title: format!("Give {} this job?", visible(&area)),
        yes: "Give it the job",
        no: "Do not",
        ..start_worker(snap, fields)
    };
    // The stages it was given when it was asked for: the pipeline file may say others by now.
    let reviewed = fields.flag("reviewed");
    if let (Some(size), Some(stages)) = (fields.text("size"), fields.text("stages")) {
        let (size, stages) = (visible(&size), visible(&stages));
        let mut why = format!("The coordinator calls it {size}: {stages}.");
        if !reviewed {
            why.push_str(" Nobody reviews it before it lands.");
        }
        asks.why.push(why);
    }
    asks
}

/// The plan of an effort's work, which nothing starts before.
fn plan(snap: &Snapshot, fields: &mut Fields) -> Asks {
    let name = fields.text("name").unwrap_or_default();
    let mut asks = Asks {
        title: format!("{}: is this the plan?", visible(&board::goal_name(&name))),
        yes: "Go",
        no: "Change something",
        ..Asks::default()
    };
    // Its number says nothing to the user.
    fields.drop("effort");
    if let Some(text) = fields.text("plan") {
        asks.plan = crate::format::markdown(&text);
    }
    let build = fields.number("build").map(BuildId);
    if let Some(go) = build.and_then(|id| build::go(snap, id)) {
        let facts = go.facts.into_iter();
        asks.facts = facts.map(|(name, value)| fact(name, &value)).collect();
        asks.offers = go.offers;
        if let Some(caution) = go.caution {
            asks.cautions.push(caution);
            asks.yes = "Start anyway";
        }
    }
    asks
}

fn remove_worktree(snap: &Snapshot, item: &InboxItem, fields: &mut Fields) -> Asks {
    let folder = fields.text("worktree");
    let mut asks = Asks {
        yes: "Remove it",
        no: "Keep it",
        destroys: true,
        silent: true,
        ..Asks::default()
    };
    if let Some(folder) = &folder {
        asks.facts.push(fact("Folder", &home::short(folder)));
    }
    if let Some(branch) = fields.text("branch") {
        asks.facts.push(fact("Branch", &branch));
    }
    if let Some(n) = fields.number("unpushed_commits") {
        asks.facts.push(fact("Commits not pushed", &n.to_string()));
    }
    let changes = fields.list("uncommitted");
    if !changes.is_empty() {
        asks.blocks
            .push(block("Changes not committed", &changes.join("\n")));
    }
    asks.title = match fields.number("files") {
        // Not a git worktree: what goes is the files themselves.
        Some(files) => {
            asks.facts.push(fact("Files", &files.to_string()));
            "Delete this folder and its files?".into()
        }
        // Asked for a job, about work from before it.
        None if area::of(snap, &item.agent).is_some() => {
            "Remove the code copy and lose its unsaved work?".into()
        }
        None => format!(
            "Remove the worktree of {} and lose its unsaved work?",
            visible(&name(snap, &item.agent))
        ),
    };
    asks
}

fn release_lock(fields: &mut Fields) -> Asks {
    let mut asks = Asks {
        title: "Release the take-over lock?".into(),
        yes: "Release it",
        no: "Keep it locked",
        silent: true,
        ..Asks::default()
    };
    if let Some(reason) = fields.text("reason") {
        asks.why.push(visible(&reason));
    }
    if let Some(session) = fields.text("session") {
        asks.facts.push(fact("Session", &session));
    }
    asks
}

fn upgrade(fields: &mut Fields) -> Asks {
    let mut asks = Asks {
        title: "Restart to install the new version?".into(),
        why: vec!["Dovetail restarts once every agent is idle.".into()],
        yes: "Restart when all are idle",
        no: "Install at the next quit",
        silent: true,
        ..Asks::default()
    };
    if let Some(source) = fields.text("source") {
        asks.facts.push(fact("Built from", &source));
    }
    let differing = fields.list("differing");
    if !differing.is_empty() {
        asks.blocks.push(block(
            "Your copies of these differ, and stay as they are",
            &differing.join("\n"),
        ));
    }
    let waiting = fields.list("waiting");
    if fields.flag("restarting") && !waiting.is_empty() {
        asks.why
            .push(format!("It waits for: {}.", visible(&waiting.join(", "))));
    }
    asks
}

fn effort(fields: &mut Fields, verb: &str, yes: &'static str, no: &'static str) -> Asks {
    let name = fields.text("name").unwrap_or_default();
    let mut asks = Asks {
        title: format!("{verb} the effort {}?", visible(&name)),
        yes,
        no,
        ..Asks::default()
    };
    if let Some(why) = fields.text("why") {
        asks.why.push(visible(&why));
    }
    // Its number says nothing to the user.
    fields.drop("effort");
    asks
}

fn task_done(fields: &mut Fields) -> Asks {
    let id = fields.number("task").unwrap_or_default();
    let mut asks = Asks {
        title: format!("Mark task #{id} done?"),
        yes: "Mark it done",
        no: "Not yet",
        ..Asks::default()
    };
    if let Some(title) = fields.text("title") {
        asks.facts.push(fact("Task", &title));
    }
    if let Some(evidence) = fields.text("evidence") {
        asks.blocks.push(block("What shows it is done", &evidence));
    }
    asks
}

/// A change of `config.toml`. `held`: the user edited the file by hand, and it waits to be used.
fn settings(fields: &mut Fields) -> Asks {
    let held = fields.flag("held");
    let stages = fields.text("file").is_some();
    let mut asks = Asks {
        title: if stages {
            "Change the stages of your work?".into()
        } else if held {
            "Use your edit of the settings?".into()
        } else {
            "Change the settings?".into()
        },
        yes: if held { "Use it" } else { "Change them" },
        no: if held { "Do not use it" } else { "Leave them" },
        silent: held,
        ..Asks::default()
    };
    asks.cautions = fields.list("cautions").iter().map(|c| visible(c)).collect();
    if let Some(why) = fields.text("why").filter(|w| !w.is_empty()) {
        asks.why.push(visible(&why));
    }
    for change in fields.array("changes") {
        let part = |key: &str| change.get(key).map(written).unwrap_or_default();
        asks.facts.push(fact(
            &part("key"),
            &format!(
                "{} → {} ({})",
                part("before"),
                part("after"),
                part("applies")
            ),
        ));
    }
    if let Some(diff) = fields.text("diff") {
        let lines = diff.lines().map(|line| {
            let change = match line.chars().next() {
                Some('+') => Some(Change::Add),
                Some('-') => Some(Change::Del),
                _ => None,
            };
            // The page puts its own sign in front.
            let text = match change {
                Some(_) => line.get(1..).unwrap_or_default().trim_start_matches(' '),
                None => line,
            };
            Line {
                change,
                text: visible(text),
            }
        });
        asks.blocks.push(Block {
            name: "config.toml".into(),
            lines: lines.collect(),
            copy: diff,
        });
    }
    asks
}

/// The fields of an input that are not on the page yet.
struct Fields(Map<String, Value>);

struct Edit {
    old: String,
    new: String,
    every: bool,
}

impl Fields {
    fn new(input: &Value) -> Self {
        match input {
            Value::Object(map) => Self(map.clone()),
            other => Self(Map::from_iter([("input".into(), other.clone())])),
        }
    }

    fn drop(&mut self, key: &str) {
        self.0.remove(key);
    }

    /// Takes the field, if it is what `read` looks for; else it stays and is shown as it is.
    fn take<T>(&mut self, key: &str, read: impl Fn(&Value) -> Option<T>) -> Option<T> {
        let value = read(self.0.get(key)?)?;
        self.0.remove(key);
        Some(value)
    }

    fn text(&mut self, key: &str) -> Option<String> {
        self.take(key, |v| v.as_str().map(str::to_owned))
    }

    fn number(&mut self, key: &str) -> Option<i64> {
        self.take(key, Value::as_i64)
    }

    fn flag(&mut self, key: &str) -> bool {
        self.take(key, Value::as_bool).unwrap_or(false)
    }

    fn array(&mut self, key: &str) -> Vec<Value> {
        self.take(key, |v| v.as_array().cloned())
            .unwrap_or_default()
    }

    fn list(&mut self, key: &str) -> Vec<String> {
        self.array(key).iter().map(written).collect()
    }

    fn change(&mut self) -> Option<(String, String)> {
        let both = ["old_string", "new_string"];
        if !both
            .iter()
            .all(|k| self.0.get(*k).is_some_and(Value::is_string))
        {
            return None;
        }
        Some((self.text(both[0])?, self.text(both[1])?))
    }

    /// The changes of an edit that makes several. All or nothing: a part that is not understood
    /// leaves the whole list to be shown as it is.
    fn edits(&mut self) -> Option<Vec<Edit>> {
        self.take("edits", |v| {
            let edit = |e: &Value| {
                let fields = e.as_object()?;
                let known = ["old_string", "new_string", "replace_all"];
                if !fields.keys().all(|k| known.contains(&k.as_str())) {
                    return None;
                }
                Some(Edit {
                    old: e.get("old_string")?.as_str()?.to_owned(),
                    new: e.get("new_string")?.as_str()?.to_owned(),
                    every: e.get("replace_all").and_then(Value::as_bool) == Some(true),
                })
            };
            v.as_array()?.iter().map(edit).collect()
        })
    }

    /// Puts every field that is left on the page: short ones as facts, long ones as blocks.
    fn rest(self, asks: &mut Asks) {
        for (key, value) in self.0 {
            if value.is_null() {
                continue;
            }
            let text = match &value {
                Value::Object(_) | Value::Array(_) => {
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                }
                _ => written(&value),
            };
            if text.contains('\n') {
                asks.blocks.push(block(&visible(&key), &text));
            } else {
                asks.facts.push(fact(&key, &text));
            }
        }
    }
}

/// A value as words: a string without its quotes.
fn written(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn fact(name: &str, value: &str) -> Fact {
    Fact {
        name: visible(name),
        value: visible(value),
    }
}

fn line(change: Option<Change>, text: &str) -> Line {
    Line {
        change,
        text: visible(text),
    }
}

fn block(name: &str, text: &str) -> Block {
    Block {
        name: name.to_owned(),
        lines: text.split('\n').map(|l| line(None, l)).collect(),
        copy: text.to_owned(),
    }
}

/// `old` becoming `new`: what both start and end with stays, and between them the old lines go and
/// the new ones come.
fn diff(name: &str, old: &str, new: &str) -> Block {
    let (before, after): (Vec<_>, Vec<_>) = (old.split('\n').collect(), new.split('\n').collect());
    let start = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let end = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_end, new_end) = (before.len() - end, after.len() - end);
    let same = |l: &&str| line(None, l);
    let lines = before[..start]
        .iter()
        .map(same)
        .chain(
            before[start..old_end]
                .iter()
                .map(|l| line(Some(Change::Del), l)),
        )
        .chain(
            after[start..new_end]
                .iter()
                .map(|l| line(Some(Change::Add), l)),
        )
        .chain(before[old_end..].iter().map(same))
        .collect();
    Block {
        name: name.to_owned(),
        lines,
        copy: new.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::agent::Agent;
    use dovetail_api::inbox::RuleSuggestion;
    use dovetail_api::{ServerMsg, Snapshot};
    use serde_json::json;

    /// The sample data's coordinator with `items` waiting.
    fn with(items: &[(u64, &str, Value)]) -> (Snapshot, AgentId) {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let coordinator = |a: &&Agent| a.kind == AgentKind::Coordinator;
        let agent = snap
            .agents
            .iter()
            .find(coordinator)
            .expect("one")
            .id
            .clone();
        snap.inbox = items
            .iter()
            .map(|(id, tool, input)| InboxItem {
                id: InboxId(*id),
                agent: agent.clone(),
                at_ms: 0,
                title: None,
                options: Vec::new(),
                round: None,
                kind: InboxKind::Permission {
                    tool: (*tool).into(),
                    input: input.clone(),
                    reason: None,
                    suggestions: vec![RuleSuggestion {
                        label: "Bash(cargo test:*)".into(),
                        raw: json!({}),
                    }],
                },
            })
            .collect();
        (snap, agent)
    }

    fn shown_of(snap: Snapshot, id: u64) -> Request {
        let mut state = State::default();
        state.receive(ServerMsg::Snapshot(snap));
        let shown = Shown {
            page: Some(InboxId(id)),
            ..Shown::default()
        };
        match page(&state, &shown, &HostView::Connecting) {
            Page::Request(request) => *request,
            other => panic!("{other:?}"),
        }
    }

    /// The user says yes to what they read. Everything the agent sent must be there, as written,
    /// and nothing may hide in it.
    #[test]
    fn text_from_outside_stays_text_and_nothing_is_left_out() {
        let command = "echo '<script>alert(1)</script>' \u{202e}fr- mr\nrm -rf ~\r# done";
        let input = json!({
            "command": command,
            "description": "<img src=x onerror=alert(1)>",
            "timeout": 5,
            "dangerouslyDisableSandbox": true,
            "something_new": {"a": "b"},
        });
        let (snap, _) = with(&[(1, "Bash", input)]);
        let request = shown_of(snap, 1);
        let lines: Vec<_> = request.blocks[0].lines.iter().map(|l| &l.text).collect();
        assert_eq!(
            lines,
            [
                "echo '<script>alert(1)</script>' ⟨U+202E⟩fr- mr",
                "rm -rf ~⟨U+000D⟩# done"
            ]
        );
        assert_eq!(request.blocks[0].copy, command);
        let all = serde_json::to_string(&request).expect("json");
        for part in ["onerror", "timeout", "something_new", "outside the sandbox"] {
            assert!(all.contains(part), "{part} is missing: {all}");
        }

        // Nothing on the page, nor in the parts it is made of, is ever inserted as HTML. The one
        // exception is the part that takes the words `format.rs` wrote.
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/src");
        for folder in ["page", "parts"] {
            for entry in std::fs::read_dir(source.join(folder)).expect(folder) {
                let path = entry.expect("entry").path();
                if path.ends_with("parts/Words.tsx") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("a text file");
                assert!(!text.contains("innerHTML"), "{}", path.display());
                assert!(!text.contains("InnerHTML"), "{}", path.display());
            }
        }
    }

    #[test]
    fn a_change_shows_what_goes_and_what_comes() {
        let input =
            json!({"file_path": "/r/a.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nc"});
        let (snap, _) = with(&[(1, "Edit", input)]);
        let block = &shown_of(snap, 1).blocks[0];
        assert_eq!(block.name, "/r/a.rs");
        let lines: Vec<_> = block
            .lines
            .iter()
            .map(|l| (l.change, l.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                (None, "a"),
                (Some(Change::Del), "b"),
                (Some(Change::Add), "B"),
                (None, "c")
            ]
        );
    }

    /// Only the coordinator's own blocked turn opens by itself, and only once.
    #[test]
    fn only_a_blocked_turn_of_the_one_you_talk_to_opens_by_itself() {
        let (mut snap, agent) = with(&[
            (1, TASK_DONE_PERMISSION, json!({"task": 1})),
            (2, "Bash", json!({"command": "ls"})),
        ]);
        let mut shown = Shown::default();
        let due = |snap: &Snapshot, shown: &Shown| super::due(snap, shown).map(|i| i.id.0);
        assert_eq!(due(&snap, &shown), Some(2));
        shown.seen.insert(InboxId(2));
        assert_eq!(due(&snap, &shown), None);

        // A plan comes by itself, after what holds up a turn.
        let bash = snap.inbox[1].clone();
        if let InboxKind::Permission { tool, .. } = &mut snap.inbox[1].kind {
            *tool = PLAN_PERMISSION.into();
        }
        assert_eq!(due(&snap, &Shown::default()), Some(2));
        snap.inbox[1] = bash;

        // A worker's stays quiet.
        let worker = snap.agents.iter().find(|a| a.kind == AgentKind::Slice);
        let worker = worker.expect("a worker").id.clone();
        for item in &mut snap.inbox {
            item.agent = worker.clone();
        }
        assert_eq!(due(&snap, &Shown::default()), None);
        assert_eq!(asks(&snap, &worker), Some(2));
        assert_eq!(asks(&snap, &agent), None);
    }
}
