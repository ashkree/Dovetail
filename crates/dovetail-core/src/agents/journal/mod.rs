//! Coordinator handoffs and fresh sessions (`:handoff`, `:fresh`, and driver switches; ADR 0032 §4).
//!
//! - **Ephemeral handoff file.** `<data>/projects/<id>/handoff.md`, overwritten atomically on each
//!   handoff (`:handoff` or `SwitchDriver { handoff: true }`), never written into `<working_dir>/.dovetail/`.
//!   Holds a `## Handoff` section (the coordinator's reply) and a `## Facts` section (Dovetail's
//!   open tasks, slices, and Needs you).
//! - **`:handoff`.** Asks the coordinator for a concise handoff; when its turn ends, saves
//!   `handoff.md` (when registered) and starts a new coordinator session seeded with the handoff
//!   and open tasks. The previous transcript stays on disk; no item is raised.
//! - **`:fresh`.** Starts a new coordinator session with no handoff and no seed message.
//! - **Driver switch (`SwitchDriver`).** Moves the coordinator between drivers (`ClaudeDriver`
//!   and `AgyDriver`) through the same exit-and-relaunch flow, keeping the old driver on the row
//!   until the outgoing session exits. With `handoff: true`, if the outgoing session cannot answer
//!   (for example, Claude Code at its usage limit), it falls back to a facts-only seed naming the
//!   old transcript path so the new session can read it.

use std::path::{Path, PathBuf};

use dovetail_api::activity::inbox::{InboxItem, InboxKind};
use dovetail_api::agents::{
    agent::{Agent, AgentId, AgentKind, AgentStatus},
    conversation::EntryKind,
    journal::{JournalEvent, JournalState},
    model::{DriverKind, ReasoningEffort},
};
use dovetail_api::tracking::task::{Bucket, Task, TaskStatus};
use jiff::civil::Date;

use crate::engine::{COORDINATOR, Core, Input};
use crate::inbox::Waiter;
use crate::sessions::SessionError;
use crate::sessions::model::describe;
use crate::storage::ModelChoice;

mod switch;
pub(crate) use switch::SwitchTarget;
use switch::{apply_switch, fallback_seed_prompt};

/// The heading of the coordinator's part of `handoff.md`.
const HANDOFF_HEADING: &str = "## Handoff";

/// Today's date in the system's time zone.
pub(crate) fn today() -> Date {
    jiff::Zoned::now().date()
}

/// The local date of a Unix time in milliseconds.
pub(crate) fn date_of(ms: i64) -> Option<Date> {
    let at = jiff::Timestamp::from_millisecond(ms).ok()?;
    Some(at.to_zoned(jiff::tz::TimeZone::system()).date())
}

/// Extracts the `## Handoff` section from `handoff.md`, or returns the whole file trimmed when
/// there is no `## Handoff` heading.
pub(crate) fn handoff(text: &str) -> &str {
    let mut offset = 0;
    let mut found = None;
    for l in text.split_inclusive('\n') {
        if l.trim_end() == HANDOFF_HEADING {
            found = Some(offset + l.len());
            break;
        }
        offset += l.len();
    }
    let Some(start) = found else {
        return text.trim();
    };
    let body = &text[start..];
    let end = body
        .match_indices("\n## ")
        .map(|(i, _)| i)
        .next()
        .unwrap_or(body.len());
    body[..end].trim()
}

/// Why a handoff request has no reply from the coordinator.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoHandoff {
    #[error("the coordinator has not run yet")]
    NeverRan,
    #[error("it could not be asked: {0}")]
    NotSent(String),
    #[error("its turn was interrupted")]
    Interrupted,
    #[error("its turn ended with an error: {0}")]
    Errored(String),
    #[error("its turn ended with no reply")]
    NoReply,
    #[error("its session ended before it answered")]
    SessionEnded,
}

/// Formats an ephemeral `handoff.md` with the coordinator's reply (or why it has none) and
/// Dovetail's current facts.
pub(crate) fn format_handoff(
    date: Date,
    time: &str,
    handoff: Result<&str, &NoHandoff>,
    facts: &str,
) -> String {
    let body = match handoff {
        Ok(text) => text.trim().to_owned(),
        Err(why) => format!("_No handoff from the coordinator: {why}._"),
    };
    format!(
        "# Handoff ({date} {time})\n\n{HANDOFF_HEADING}\n\n{body}\n\n## Facts\n\n{}\n",
        facts.trim()
    )
}

/// Atomically writes `text` to `path` (`<data>/projects/<id>/handoff.md`), overwriting any
/// previous handoff. Writes to a sibling `.handoff.md.tmp` first and renames over the target,
/// so a failed write leaves any existing file intact.
pub(crate) fn write_handoff(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(".handoff.md.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Open tasks by bucket, Now first, in board order.
pub(crate) fn open_tasks(tasks: &[Task]) -> String {
    let mut open: Vec<&Task> = tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status,
                TaskStatus::Todo | TaskStatus::InProgress | TaskStatus::Review
            )
        })
        .collect();
    if open.is_empty() {
        return "No open tasks.".into();
    }
    // `None` (Unsorted) sorts after Later.
    open.sort_by_key(|t| (t.bucket.is_none(), t.bucket, t.order, t.id.0));
    let mut out = String::new();
    let mut current: Option<Option<Bucket>> = None;
    for task in open {
        if current != Some(task.bucket) {
            current = Some(task.bucket);
            let name = match task.bucket {
                Some(Bucket::Now) => "Now",
                Some(Bucket::Next) => "Next",
                Some(Bucket::Later) => "Later",
                None => "Unsorted",
            };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("**{name}**\n\n"));
        }
        let mut tags = Vec::new();
        if let Some(p) = task.p_level {
            tags.push(format!("{p:?}"));
        }
        if task.status == TaskStatus::InProgress {
            tags.push("in progress".into());
        }
        if task.status == TaskStatus::Review {
            tags.push("in review".into());
        }
        if let Some(pr) = task.pr {
            tags.push(format!("PR #{pr}"));
        }
        let tags = if tags.is_empty() {
            String::new()
        } else {
            format!(" ({})", tags.join(", "))
        };
        out.push_str(&format!("- #{} {}{tags}\n", task.id.0, task.title));
    }
    out.trim_end().to_owned()
}

/// Dovetail's facts for the day's block: open tasks by bucket, slices and their status, and
/// what is left in Needs you.
pub(crate) fn facts(tasks: &[Task], agents: &[&Agent], inbox: &[&InboxItem]) -> String {
    let mut out = format!("### Open tasks\n\n{}\n\n### Slices\n\n", open_tasks(tasks));
    let slices: Vec<&&Agent> = agents
        .iter()
        .filter(|a| a.kind == AgentKind::Slice)
        .collect();
    if slices.is_empty() {
        out.push_str("No slices.\n");
    }
    for slice in slices {
        let task = slice
            .task
            .map(|t| format!(" on #{}", t.0))
            .unwrap_or_default();
        let line = if slice.status_line.is_empty() {
            String::new()
        } else {
            format!(": {}", slice.status_line)
        };
        out.push_str(&format!(
            "- {}{task}, {}{line}\n",
            slice.name,
            status_word(slice.status)
        ));
    }
    out.push_str("\n### Needs you\n\n");
    if inbox.is_empty() {
        out.push_str("Nothing left.\n");
    }
    let name = |id: &AgentId| {
        agents
            .iter()
            .find(|a| &a.id == id)
            .map_or_else(|| id.0.clone(), |a| a.name.clone())
    };
    for item in inbox {
        let what = match &item.kind {
            InboxKind::Permission { tool, .. } => format!("permission: {tool}"),
            InboxKind::Question { text } => format!("question: {}", first_line(text)),
            InboxKind::FinishedTurn { preview } => {
                format!("finished turn: {}", first_line(preview))
            }
            InboxKind::Error { text } => format!("error: {}", first_line(text)),
            InboxKind::Proposal { kind, text, .. } => {
                format!("{} proposal: {}", kind.as_str(), first_line(text))
            }
            InboxKind::UnfiledFinding { label, sources, .. } => {
                format!("unfiled finding: {label} ({sources} sources)")
            }
            InboxKind::NewTangents { count } => format!("{count} new tangents to triage"),
        };
        out.push_str(&format!("- {}, {what}\n", name(&item.agent)));
    }
    out.trim_end().to_owned()
}

fn status_word(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::SettingUp => "setting up",
        AgentStatus::Working => "working",
        AgentStatus::Idle => "idle",
        AgentStatus::NeedsYou => "needs you",
        AgentStatus::Done => "done",
        AgentStatus::Error => "failed",
    }
}

/// Longest line quoted in the facts.
const LINE_MAX: usize = 100;

fn first_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() > LINE_MAX {
        let cut: String = line.chars().take(LINE_MAX - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_owned()
    }
}

/// What `:handoff` (and `SwitchDriver { handoff: true }`) asks the outgoing coordinator.
fn handoff_prompt() -> &'static str {
    "The user is starting a fresh coordinator session. Write a concise handoff for the next \
     coordinator, under a page of markdown: the open threads; what you were about to do; \
     decisions in flight and why; anything the user asked you to remember; what matters first \
     next. Reply with the handoff only: Dovetail saves your reply internally alongside its own \
     facts (tasks, slices, Needs you). Do not write any file yourself, and start no other work."
}

/// Why a coordinator gets a new session.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fresh {
    /// `:handoff` or `SwitchDriver { handoff: true }` at `time` (HH:MM) on `date`.
    Handoff { date: Date, time: String },
    /// `:fresh` or `SwitchDriver { handoff: false }` at `time` (HH:MM): no handoff, no seed.
    Clean { date: Date, time: String },
    /// Working directory changed (ADR 0031): fresh session in `new_dir`.
    WorkingDir { date: Date, new_dir: PathBuf },
}

impl Fresh {
    fn date(&self) -> Date {
        match self {
            Fresh::Handoff { date, .. }
            | Fresh::Clean { date, .. }
            | Fresh::WorkingDir { date, .. } => *date,
        }
    }
}

/// The seed of the fresh coordinator after a working-directory change (ADR 0031 §5): where it
/// runs now, the latest handoff and the open tasks. The app sends it at the restart; the CLI
/// (`dovetail project set-dir`, apps closed) holds it as a coordinator note for the next start.
pub(crate) fn working_dir_seed(
    today: Date,
    old_dir: &Path,
    new_dir: &Path,
    transcript: Option<&Path>,
    handoff: Option<&str>,
    tasks: &[Task],
) -> String {
    let transcript_note = transcript
        .map(|p| format!(" The previous session's transcript is at {}.", p.display()))
        .unwrap_or_default();
    let handoff_block = match handoff {
        Some(text) => format!("# Handoff\n\n{text}"),
        None => "No previous handoff.".to_owned(),
    };
    format!(
        "This is a fresh coordinator session for {today} in `{}`. The project's working \
         directory changed from `{}` (files there were left untouched).{transcript_note}\n\n\
         {handoff_block}\n\n# Open tasks\n\n{}\n\n\
         Read this, check anything you need to, then tell the user in a few lines what you \
         would pick up first. Start no work until they answer.",
        new_dir.display(),
        old_dir.display(),
        open_tasks(tasks)
    )
}

/// The `## Handoff` part of the handoff file at `path`; `None` when there is none or it is empty.
pub(crate) fn read_handoff(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let body = handoff(&text).to_owned();
    (!body.is_empty()).then_some(body)
}

/// The notice posted in the coordinator's chat when it gets a new session. It says where the
/// previous transcript is, when that is known: no item is raised (task #38).
fn fresh_notice(kind: &Fresh, old_transcript: Option<&Path>) -> String {
    let kept = match old_transcript {
        Some(path) => format!(
            "The previous session's transcript is kept at {}.",
            path.display()
        ),
        None => "The previous session's transcript is kept.".to_owned(),
    };
    match kind {
        Fresh::Handoff { time, .. } => {
            format!(
                "Fresh start at {time}: a new coordinator session, seeded with the handoff. {kept}"
            )
        }
        Fresh::Clean { time, .. } => {
            format!("Fresh coordinator at {time}: a new session with no handoff. {kept}")
        }
        Fresh::WorkingDir { new_dir, .. } => format!(
            "Working directory changed to {}: a fresh coordinator session started. {kept}",
            new_dir.display()
        ),
    }
}

/// A `:fresh` / `:handoff` whose outgoing session is stopping: the new one starts when it has
/// exited ([`Core::coordinator_exited`] or [`Core::fresh_agent_exited`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingFresh {
    /// The session being restarted (coordinator or effort lead).
    pub(crate) agent: AgentId,
    kind: Fresh,
    /// `None` for a clean start: the new session gets no first message.
    seed: Option<String>,
    /// Set by `Command::SwitchDriver`: applied once the old session has exited.
    switch: Option<SwitchTarget>,
}

/// The first prompt of a fresh coordinator seeded with a handoff and the open tasks.
fn seed_prompt(
    today: Date,
    time: &str,
    date: Date,
    handoff: &str,
    tasks: &str,
    old_transcript: Option<&Path>,
) -> String {
    let transcript = old_transcript
        .map(|p| format!(" Its transcript is at {}.", p.display()))
        .unwrap_or_default();
    format!(
        "This is a fresh coordinator session, started at {time} on {today}. The previous \
         coordinator left the handoff below; its conversation is kept but not continued.\
         {transcript}\n\n# Handoff from {date}\n\n{handoff}\n\n# Open tasks\n\n{tasks}\n\n\
         Read this, check anything you need to, then tell the user in a few lines what you \
         would pick up first. Start no work until they answer."
    )
}

/// A `:handoff` or driver switch waiting for the outgoing session's handoff reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Closing {
    /// The session writing the handoff (coordinator or effort lead).
    pub(crate) agent: AgentId,
    /// The local date when the handoff started.
    pub(crate) date: Date,
    /// The coordinator's reply so far: the text of its latest `result`.
    pub(crate) reply: Option<String>,
    /// Set when no more is coming: the reply is final, or why there is none.
    pub(crate) done: Option<Result<String, NoHandoff>>,
    /// `"HH:MM"` when the handoff was requested.
    pub(crate) time: String,
    /// Set by `Command::SwitchDriver` (`handoff: true`).
    pub(crate) switch: Option<SwitchTarget>,
}

impl Core {
    /// Path to the project's ephemeral `handoff.md`, or `None` when not registered.
    fn handoff_path(&self) -> Option<PathBuf> {
        let project = self.tracking.project.registered()?;
        Some(self.paths.handoff(&project.id))
    }

    /// Coordinator handoff state as the UI sees it.
    pub(crate) fn journal_state(&self) -> Option<JournalState> {
        Some(JournalState {
            closing: self.agents.closing.is_some(),
        })
    }

    fn emit_journal(&mut self) {
        if let Some(state) = self.journal_state() {
            self.emit(dovetail_api::Event::Journal(JournalEvent::Changed(state)));
        }
    }

    /// `:handoff`: asks the coordinator for its handoff, saves it internally, and starts a new
    /// coordinator session seeded with it. Refused while the coordinator's turn runs (it is not
    /// interrupted) or before it has run at all.
    pub(crate) fn handoff_start(&mut self) {
        self.handoff_start_for(AgentId(COORDINATOR.into()));
    }

    /// `:handoff` for a specific session (coordinator or effort lead).
    pub(crate) fn handoff_start_for(&mut self, id: AgentId) {
        let Some(row) = self.agents.rows.get(&id) else {
            self.fail(format!("no agent {}", id.0));
            return;
        };
        if !matches!(
            row.agent.kind,
            AgentKind::Coordinator | AgentKind::EffortLead | AgentKind::Home
        ) {
            self.fail("`:handoff` acts only on the coordinator, an effort lead, or Home");
            return;
        }
        if self.sessions.live.get(&id).is_some_and(|l| l.turn.running) {
            self.fail("turn running; try again when it finishes");
            return;
        }
        if row.transcript_path.is_none() {
            self.fail("this session has not run yet, so there is no handoff to carry over");
            return;
        }
        let time = jiff::Zoned::now().strftime("%H:%M").to_string();
        self.ask_for_handoff_of(id, time, None);
    }

    /// `:fresh`: a new coordinator session with no handoff. The same refusals as `:handoff`;
    /// nothing is written to `handoff.md`.
    pub(crate) fn fresh_session(&mut self) {
        self.fresh_session_for(AgentId(COORDINATOR.into()));
    }

    /// `:fresh` for a specific session (coordinator or effort lead).
    pub(crate) fn fresh_session_for(&mut self, id: AgentId) {
        let Some(row) = self.agents.rows.get(&id) else {
            self.fail(format!("no agent {}", id.0));
            return;
        };
        if !matches!(
            row.agent.kind,
            AgentKind::Coordinator | AgentKind::EffortLead | AgentKind::Home
        ) {
            self.fail("`:fresh` acts only on the coordinator, an effort lead, or Home");
            return;
        }
        if self.sessions.live.get(&id).is_some_and(|l| l.turn.running) {
            self.fail("turn running; try again when it finishes");
            return;
        }
        if self.agents.closing.is_some() {
            self.fail("already waiting for a handoff");
            return;
        }
        if self.agents.pending_fresh.is_some() {
            self.fail("a fresh session is starting");
            return;
        }
        if row.transcript_path.is_none() {
            self.fail("this session has not run yet, nothing to clear");
            return;
        }
        let date = today();
        let time = jiff::Zoned::now().strftime("%H:%M").to_string();
        let label = row.agent.name.clone();
        self.activity(
            dovetail_api::activity::ActivityKind::Lifecycle,
            Some(&id),
            format!("fresh {label} at {time}, no handoff"),
        );
        self.begin_fresh(PendingFresh {
            agent: id,
            kind: Fresh::Clean { date, time },
            seed: None,
            switch: None,
        });
    }

    pub(super) fn ask_for_handoff(&mut self, time: String, switch: Option<SwitchTarget>) {
        self.ask_for_handoff_of(AgentId(COORDINATOR.into()), time, switch);
    }

    fn ask_for_handoff_of(&mut self, id: AgentId, time: String, switch: Option<SwitchTarget>) {
        if self.agents.closing.is_some() {
            self.fail("already waiting for a handoff");
            return;
        }
        if self.agents.pending_fresh.is_some() {
            self.fail("a fresh session is starting");
            return;
        }
        let date = today();
        self.agents.closing = Some(Closing {
            agent: id.clone(),
            date,
            reply: None,
            done: None,
            time,
            switch,
        });
        self.emit_journal();
        let has_run = self
            .agents
            .rows
            .get(&id)
            .is_some_and(|r| r.transcript_path.is_some());
        let sent = if !has_run {
            Err(NoHandoff::NeverRan)
        } else {
            let prompt = handoff_prompt();
            self.send_text(
                &id,
                prompt,
                EntryKind::ToAgent,
                format!("Dovetail: {prompt}"),
            )
            .map_err(|e| NoHandoff::NotSent(e.to_string()))
        };
        if let Err(why) = sent {
            self.closing_done(Err(why));
        }
    }

    /// A `result` from the coordinator while a handoff is in flight: its text is the handoff so
    /// far. `last` is true when the session has nothing left to do, so the reply is final.
    pub(crate) fn closing_result(
        &mut self,
        text: Option<String>,
        interrupted: bool,
        errored: bool,
        last: bool,
    ) {
        let Some(closing) = &mut self.agents.closing else {
            return;
        };
        if !errored && let Some(text) = text.as_deref().filter(|t| !t.trim().is_empty()) {
            closing.reply = Some(text.to_owned());
        }
        if !last {
            return;
        }
        let reply = if interrupted {
            Err(NoHandoff::Interrupted)
        } else if errored {
            let detail = text
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "unknown error".into());
            Err(NoHandoff::Errored(detail))
        } else {
            match closing.reply.take() {
                Some(text) => Ok(text),
                None => Err(NoHandoff::NoReply),
            }
        };
        self.closing_done(reply);
    }

    /// The coordinator's session ended while waiting for its handoff.
    pub(crate) fn closing_exit(&mut self) {
        if self
            .agents
            .closing
            .as_ref()
            .is_some_and(|c| c.done.is_none())
        {
            self.closing_done(Err(NoHandoff::SessionEnded));
        }
    }

    /// No more is coming for the handoff: finalize from the loop ([`Input::HandoffReady`]),
    /// which can read the tasks.
    fn closing_done(&mut self, reply: Result<String, NoHandoff>) {
        if let Some(closing) = &mut self.agents.closing {
            closing.done = Some(reply);
            let _ = self.inputs.send(Input::HandoffReady);
        }
    }

    /// Writes the ephemeral `handoff.md` (for the coordinator), starts the fresh session, and
    /// tells the UI.
    pub(crate) async fn finish_handoff(&mut self) {
        let Some(Closing {
            agent,
            date,
            done: Some(reply),
            time,
            switch,
            ..
        }) = self.agents.closing.take()
        else {
            return;
        };
        let is_coordinator = agent.0 == COORDINATOR;
        let effort_id = self.agents.rows.get(&agent).and_then(|r| r.agent.effort_id);
        let tasks = match self.db.load_tasks().await {
            Ok(tasks) => tasks,
            Err(e) => {
                tracing::warn!("reading tasks for handoff: {e}");
                Vec::new()
            }
        };
        let scoped_tasks: Vec<Task> = match effort_id {
            Some(eid) => tasks.iter().filter(|t| t.effort == eid).cloned().collect(),
            None => tasks.clone(),
        };
        let agents: Vec<&Agent> = self.agents.rows.values().map(|r| &r.agent).collect();
        let inbox: Vec<&InboxItem> = self.activity.inbox.values().map(|e| &e.item).collect();
        let facts = facts(&scoped_tasks, &agents, &inbox);
        // A same-driver `:handoff` without a handoff would lose the context it exists to carry
        // over: the old session stays, and nothing is written. A driver switch proceeds on facts
        // alone so a session at its limit cannot trap the user.
        if switch.is_none()
            && let Err(why) = &reply
        {
            self.fail(format!("fresh start cancelled, no handoff: {why}"));
            self.emit_journal();
            return;
        }
        if is_coordinator && let Some(path) = self.handoff_path() {
            let text = format_handoff(date, &time, reply.as_deref(), &facts);
            match write_handoff(&path, &text) {
                Ok(()) => {
                    tracing::info!(path = %path.display(), "handoff written");
                    let note = match (&reply, &switch) {
                        (Ok(_), _) => format!("fresh start at {time}: handoff saved"),
                        (Err(why), Some(target)) => format!(
                            "switch to {} without a handoff ({why}): facts saved",
                            target.driver.label()
                        ),
                        (Err(why), None) => format!("fresh start cancelled ({why})"),
                    };
                    self.activity(dovetail_api::activity::ActivityKind::Lifecycle, None, note);
                }
                Err(e) => {
                    self.fail(format!("writing {}: {e}", path.display()));
                    if switch.is_none() {
                        self.emit_journal();
                        return;
                    }
                }
            }
        }
        let old_transcript = self
            .agents
            .rows
            .get(&agent)
            .and_then(|r| r.transcript_path.clone());
        let kind = Fresh::Handoff {
            date,
            time: time.clone(),
        };
        let seed = match (&reply, &switch) {
            (Ok(handoff), _) => {
                let mut tasks_section = open_tasks(&scoped_tasks);
                if let Some(eid) = effort_id
                    && let Some(effort) = self.tracking.efforts.get(&eid)
                {
                    let w = &effort.where_was_i;
                    let mut card = String::new();
                    if !w.last_done.trim().is_empty() {
                        card.push_str(&format!("- Last done: {}\n", w.last_done.trim()));
                    }
                    if !w.waits_on_you.trim().is_empty() {
                        card.push_str(&format!("- Waits on you: {}\n", w.waits_on_you.trim()));
                    }
                    if !w.next_step.trim().is_empty() {
                        card.push_str(&format!("- Next step: {}\n", w.next_step.trim()));
                    }
                    if !card.is_empty() {
                        tasks_section = format!(
                            "## Where was I ({})\n\n{card}\n## Tasks\n\n{tasks_section}",
                            effort.name
                        );
                    }
                }
                seed_prompt(
                    today(),
                    &time,
                    date,
                    handoff.trim(),
                    &tasks_section,
                    old_transcript.as_deref(),
                )
            }
            (Err(why), Some(_)) => {
                fallback_seed_prompt(today(), &time, why, &facts, old_transcript.as_deref())
            }
            (Err(_), None) => return,
        };
        self.begin_fresh(PendingFresh {
            agent,
            kind,
            seed: Some(seed),
            switch,
        });
        self.emit_journal();
    }

    /// Stops the running session; the new one starts once it has exited.
    pub(super) fn begin_fresh(&mut self, pending: PendingFresh) {
        let id = pending.agent.clone();
        self.agents.pending_shell.remove(&id);
        self.agents.pending_fresh = Some(pending);
        match self.sessions.live.get_mut(&id) {
            Some(live) => {
                live.stopping = true;
                live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
            }
            None => {
                if id.0 == COORDINATOR {
                    self.coordinator_exited();
                } else {
                    self.fresh_agent_exited();
                }
            }
        }
    }

    /// The project's working directory changed (ADR 0031 §5): restarts the coordinator in
    /// `new_dir` (at once when idle, after its turn when busy, or held for its next start when
    /// offline) as a fresh session seeded with the latest handoff and open tasks.
    pub(crate) async fn restart_for_working_dir(&mut self, old_dir: &Path, new_dir: &Path) {
        let id = AgentId(COORDINATOR.into());
        let Some(row) = self.agents.rows.get(&id).cloned() else {
            return;
        };
        // Its Claude Code memory comes along (a copy: the old session keeps its own).
        if row.agent.driver == dovetail_api::model::DriverKind::Claude {
            let claude_home = row
                .claude_home
                .clone()
                .unwrap_or_else(crate::profile::default_dir);
            match crate::session::carry::copy_memory(&claude_home, old_dir, new_dir) {
                Ok(copy) if !copy.clashes.is_empty() => {
                    self.notice(&id, crate::tracking::project_ops::memory_clash_note(&copy));
                }
                Ok(_) => {}
                Err(e) => self.notice(&id, format!("coordinator memory was not copied: {e}")),
            }
        }
        let has_run = row.transcript_path.is_some();
        let is_live = self.sessions.live.contains_key(&id);
        if !has_run && !is_live {
            return;
        }
        let today = today();
        let latest_handoff = self.latest_handoff();
        let tasks = self.db.load_tasks().await.unwrap_or_default();
        let seed = working_dir_seed(
            today,
            old_dir,
            new_dir,
            row.transcript_path.as_deref(),
            latest_handoff.as_deref(),
            &tasks,
        );
        let kind = Fresh::WorkingDir {
            date: today,
            new_dir: new_dir.to_path_buf(),
        };
        if let Some(live) = self.sessions.live.get_mut(&id) {
            // A fresh start already waiting starts in the new folder anyway: keep its seed.
            if self.agents.pending_fresh.is_some() {
                return;
            }
            self.agents.pending_fresh = Some(PendingFresh {
                agent: id.clone(),
                kind,
                seed: Some(seed),
                switch: None,
            });
            if !live.turn.busy() && self.quitting.is_none() {
                live.stopping = true;
                live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
            }
        } else {
            self.agents.pending_shell.remove(&id);
            self.update_agent(&id, |row| {
                row.session_id = Some(uuid::Uuid::new_v4().to_string());
                row.transcript_path = None;
            });
            self.notice(&id, fresh_notice(&kind, row.transcript_path.as_deref()));
            self.hold_for_coordinator(seed);
        }
    }

    /// The saved handoff, if there is one: the seed of a fresh coordinator.
    fn latest_handoff(&self) -> Option<String> {
        read_handoff(&self.handoff_path()?)
    }

    /// The local date of the coordinator's newest conversation entry, read before anything is
    /// added to its conversation (used by [`Core::morning_tangents`]).
    pub(crate) fn coordinator_last_used_date(&self) -> Option<Date> {
        let id = AgentId(COORDINATOR.into());
        let tail = self.agents.tails.get(&id)?;
        tail.entries.last().and_then(|e| date_of(e.at_ms))
    }

    /// Starts (or resumes) the coordinator. When the coordinator was previously recorded in
    /// another folder (before ADR 0021), it starts fresh in its current folder seeded with any
    /// saved handoff and the open tasks.
    pub(crate) async fn start_coordinator(&mut self) {
        let id = AgentId(COORDINATOR.into());
        let today = today();
        // A coordinator recorded in another folder (the repo, before ADR 0021) cannot resume
        // in its own: it starts fresh there, seeded as `:fresh` seeds one.
        let folder = self.tracking.project.coordinator_folder(&self.paths);
        if self.filed_elsewhere(&id, &folder) {
            self.moved_coordinator(today).await;
            return;
        }
        if let Err(e) = self.ensure_live(&id) {
            self.fail(e);
        }
    }

    /// The coordinator moved to its own folder (ADR 0021 point 8): a new session there, seeded
    /// with the latest handoff, if any, and the open tasks. The old session stays on disk; a
    /// Needs-you note says how to reopen it by hand, since Claude Code resumes it only from the
    /// folder it ran in.
    async fn moved_coordinator(&mut self, today: Date) {
        let id = AgentId(COORDINATOR.into());
        let Some(row) = self.agents.rows.get(&id) else {
            return;
        };
        let old_session = row.session_id.clone().unwrap_or_default();
        let old_transcript = row.transcript_path.clone();
        self.agents.pending_shell.remove(&id);
        self.update_agent(&id, |row| {
            row.session_id = Some(uuid::Uuid::new_v4().to_string());
            row.transcript_path = None;
        });
        let folder = self.tracking.project.coordinator_folder(&self.paths);
        let repos: Vec<String> = self
            .tracking
            .project
            .repos()
            .iter()
            .map(|r| format!("`{}` ({})", r.name, r.path.display()))
            .collect();
        let latest_handoff = self.latest_handoff();
        let handoff_block = match &latest_handoff {
            Some(text) => format!("# Handoff\n\n{text}"),
            None => "No previous handoff.".to_owned(),
        };
        let tasks = self.db.load_tasks().await.unwrap_or_default();
        let attached = if repos.is_empty() {
            "It has no repos.".to_owned()
        } else {
            format!("Its repos are attached: {}.", repos.join(", "))
        };
        let seed = format!(
            "This is a fresh coordinator session for {today}. Dovetail now runs the coordinator \
             in its own folder, `{}`, not in a checkout. {attached} When you start a slice, \
             name its repo with `repo` if there are several. The previous coordinator's \
             conversation is kept but not continued.\n\n{handoff_block}\n\n# Open tasks\n\n{}\n\n\
             Read this, check anything you need to, then tell the user in a few lines what you \
             would pick up first. Start no work until they answer.",
            folder.display(),
            open_tasks(&tasks)
        );
        tracing::info!("coordinator moved to {}", folder.display());
        self.notice(
            &id,
            format!(
                "The coordinator now runs in {}: a fresh session started, seeded with the open \
                 tasks{}.",
                folder.display(),
                if latest_handoff.is_some() {
                    " and the latest handoff"
                } else {
                    ""
                }
            ),
        );
        if let Err(e) = self.send_text(&id, &seed, EntryKind::ToAgent, format!("Dovetail: {seed}"))
        {
            self.fail(e);
        }
        let reopen = match &old_transcript {
            Some(path) => format!(
                " Its transcript is {}; `claude --resume {old_session}` in the folder it ran in \
                 reopens it.",
                path.display()
            ),
            None => String::new(),
        };
        self.raise(
            &id,
            InboxKind::Error {
                text: format!(
                    "The coordinator moved to its own folder (ADR 0021), so a fresh session \
                     started. The previous one is kept.{reopen}"
                ),
            },
            Waiter::None,
        );
    }

    /// Gives `id` (coordinator or effort lead) a new session and sends it `seed`. The old session
    /// id and transcript stay on disk; the notice names the transcript when it is known.
    fn fresh_agent(
        &mut self,
        id: &AgentId,
        kind: &Fresh,
        seed: Option<&str>,
        switch: Option<SwitchTarget>,
    ) {
        let date = kind.date();
        let Some(row) = self.agents.rows.get(id) else {
            return;
        };
        let old_transcript = row.transcript_path.clone();
        let switched = switch.is_some();
        let is_coordinator = id.0 == COORDINATOR;
        let is_home = row.agent.kind == AgentKind::Home;
        self.agents.pending_shell.remove(id);
        self.update_agent(id, |row| {
            row.session_id = Some(uuid::Uuid::new_v4().to_string());
            row.transcript_path = None;
            if let Some(target) = &switch {
                apply_switch(row, target);
            }
        });
        if switched {
            self.agents.commands.remove(id);
            self.emit(dovetail_api::Event::Agent(
                dovetail_api::agents::agent::AgentEvent::CommandsChanged {
                    agent: id.clone(),
                    commands: Vec::new(),
                },
            ));
        }
        tracing::info!(%date, agent = %id.0, ?kind, switched, "fresh session");
        self.notice(id, fresh_notice(kind, old_transcript.as_deref()));
        let started = if let Some(seed) = seed {
            if is_coordinator || is_home {
                self.send_text(id, seed, EntryKind::ToAgent, format!("Dovetail: {seed}"))
            } else {
                let cwd = self.tracking.project.coordinator_folder(&self.paths);
                self.launch(id, cwd, None).and_then(|()| {
                    self.send_text(id, seed, EntryKind::ToAgent, format!("Dovetail: {seed}"))
                })
            }
        } else if is_coordinator || is_home {
            self.ensure_live(id)
        } else {
            let cwd = self.tracking.project.coordinator_folder(&self.paths);
            self.launch(id, cwd, None)
        };
        if let Err(e) = started {
            self.fail(e);
        }
    }

    /// The coordinator's session exited: if it stopped to take in changed repos, it resumes now
    /// with them and is told; if a fresh start was waiting, it begins now.
    pub(crate) fn coordinator_exited(&mut self) {
        if let Some(note) = self.tracking.reattach.take() {
            self.hold_for_coordinator(note);
            if self.agents.pending_fresh.is_none() {
                if self.quitting.is_none()
                    && let Err(e) = self.ensure_live(&AgentId(COORDINATOR.into()))
                {
                    self.fail(e);
                }
                return;
            }
        }
        if self
            .agents
            .pending_fresh
            .as_ref()
            .is_some_and(|p| p.agent.0 == COORDINATOR)
            && let Some(PendingFresh {
                agent,
                kind,
                seed,
                switch,
            }) = self.agents.pending_fresh.take()
            && self.quitting.is_none()
        {
            self.fresh_agent(&agent, &kind, seed.as_deref(), switch);
        }
    }

    /// An effort lead stopped for `:handoff` / `:fresh`: start its replacement session now.
    pub(crate) fn fresh_agent_exited(&mut self) {
        if let Some(PendingFresh {
            agent,
            kind,
            seed,
            switch,
        }) = self.agents.pending_fresh.take()
            && self.quitting.is_none()
        {
            self.fresh_agent(&agent, &kind, seed.as_deref(), switch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::tracking::task::{PLevel, TaskId};

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn the_fresh_notice_names_the_kept_transcript_or_says_it_is_kept() {
        let path = Path::new("/home/u/.claude/projects/p/abc.jsonl");
        let kinds = [
            Fresh::Handoff {
                date: d("2026-11-11"),
                time: "14:05".into(),
            },
            Fresh::Clean {
                date: d("2026-11-11"),
                time: "14:05".into(),
            },
        ];
        for kind in &kinds {
            let known = fresh_notice(kind, Some(path));
            assert!(
                known.ends_with(
                    "The previous session's transcript is kept at \
                                 /home/u/.claude/projects/p/abc.jsonl."
                ),
                "{known}"
            );
            let unknown = fresh_notice(kind, None);
            assert!(
                unknown.ends_with("The previous session's transcript is kept."),
                "{unknown}"
            );
            for text in [&known, &unknown] {
                assert!(!text.contains("Needs-you"), "{text}");
            }
        }
        assert!(
            !fresh_notice(&kinds[0], None).contains("journal/"),
            "notice must not mention retired daily journal paths"
        );
    }

    #[test]
    fn a_hand_written_file_is_all_handoff() {
        let text = "# Handoff 2026-11-10\n\n## Open threads\n\n- PR #20\n\n## Tomorrow\n\nM14\n";
        assert_eq!(handoff(text), text.trim());
    }

    #[test]
    fn format_handoff_gives_its_handoff_section_and_facts() {
        let text = format_handoff(
            d("2026-11-10"),
            "14:05",
            Ok("Open: PR #20.\n\n### Detail\n\nmore"),
            "### Open tasks\n\n- #1",
        );
        assert!(text.starts_with("# Handoff (2026-11-10 14:05)\n"), "{text}");
        assert_eq!(handoff(&text), "Open: PR #20.\n\n### Detail\n\nmore");
        assert!(
            text.contains("## Facts\n\n### Open tasks\n\n- #1"),
            "{text}"
        );
    }

    #[test]
    fn write_handoff_overwrites_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handoff.md");
        let first = format_handoff(d("2026-11-10"), "11:00", Ok("first"), "facts");
        write_handoff(&path, &first).unwrap();
        let second = format_handoff(d("2026-11-10"), "14:05", Ok("second"), "facts");
        write_handoff(&path, &second).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("first"), "previous handoff must be replaced");
        assert_eq!(handoff(&text), "second");
        // No temporary file left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_handoff_says_why() {
        let text = format_handoff(
            d("2026-11-10"),
            "14:05",
            Err(&NoHandoff::Interrupted),
            "facts",
        );
        assert_eq!(
            handoff(&text),
            "_No handoff from the coordinator: its turn was interrupted._"
        );
    }

    #[test]
    fn date_of_is_the_local_date() {
        let ms = jiff::Timestamp::now().as_millisecond();
        assert_eq!(date_of(ms), Some(today()));
    }

    fn task(id: i64, title: &str, bucket: Option<Bucket>, status: TaskStatus) -> Task {
        Task {
            id: TaskId(id),
            title: title.into(),
            status,
            p_level: None,
            bucket,
            order: id,
            deps: vec![],
            notes: String::new(),
            pr: None,
            follow_up_of: None,
            coordinator_created: false,
            related: vec![],
            effort: Default::default(),
            criterion: None,
        }
    }

    #[test]
    fn open_tasks_are_grouped_by_bucket_now_first() {
        let mut urgent = task(4, "fix quit", Some(Bucket::Now), TaskStatus::InProgress);
        urgent.p_level = Some(PLevel::P0);
        let tasks = vec![
            task(1, "someday", None, TaskStatus::Todo),
            task(2, "later", Some(Bucket::Later), TaskStatus::Todo),
            task(3, "done", Some(Bucket::Now), TaskStatus::Done),
            urgent,
            task(5, "next", Some(Bucket::Next), TaskStatus::Todo),
        ];
        assert_eq!(
            open_tasks(&tasks),
            "**Now**\n\n- #4 fix quit (P0, in progress)\n\n**Next**\n\n- #5 next\n\n\
             **Later**\n\n- #2 later\n\n**Unsorted**\n\n- #1 someday"
        );
        assert_eq!(open_tasks(&[]), "No open tasks.");
    }
}
