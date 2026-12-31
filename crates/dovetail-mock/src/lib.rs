//! `MockCore`: a seeded stand-in for the Dovetail core, speaking the same API.
//!
//! It invents believable activity (status changes, streamed markdown replies, inbox items,
//! subagents) and answers [`Command`]s. With the same seed it produces the same stream, so it
//! drives demos (`dovetail --mock`) and snapshot tests. Time is virtual: [`MockCore::next_message`] says
//! how long to wait before each message, and only [`spawn`] actually sleeps.

#![warn(missing_docs)]

mod browse;
mod builds;
mod research;
mod rng;
mod tangents;
mod world;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use dovetail_api::area::{Area, AreaCommand, AreaEvent, area_agent};
use dovetail_api::idea::{IdeaCommand, IdeaEvent, IdeaId, idea_agent};
use dovetail_api::{
    ApplyResult, Command, CoreLink, Event, PROTOCOL_VERSION, ServerMsg, Snapshot,
    activity::{ActivityItem, ActivityKind, AgentMessage},
    agent::{
        Agent, AgentId, AgentKind, AgentStatus, PermissionMode, SubagentProgress, TodoItem,
        TodoListId, TodoStatus, WorktreeRef,
    },
    app::Paste,
    apply,
    conversation::{Attachment, ConversationEntry, EntryId, EntryKind},
    decision::{Alternative, Decision, DecisionAuthor, DecisionId, NewDecision},
    inbox::{
        InboxId, InboxItem, InboxKind, OptionMark, PermissionAnswer, QuestionAnswer,
        QuestionOption, REMOVE_WORKTREE_PERMISSION, about_question, numbered_options,
        shown_answers,
    },
    journal::JournalState,
    mcp::{McpOutcome, McpRequest, McpStatus},
    project::{ProjectId, ProjectKind, ProjectSummary},
    status::{Warning, WarningId},
    tangent::{TangentSummary, tangent_agent, tangent_task},
    task::{Bucket, NewTask, Task, TaskChange, TaskId, TaskStatus},
    worktree::WorktreeInfo,
};
use dovetail_api::{
    activity::ActivityEvent,
    agent::{AgentCommand, AgentEvent},
    app::{AppCommand, AppEvent, Setting, Settings},
    canvas::CanvasCommand,
    conversation::{ConversationCommand, ConversationEvent},
    decision::{DecisionCommand, DecisionEvent},
    design::DesignCommand,
    effort::{Criterion, CriterionId, CriterionState, Effort, EffortCommand, EffortEvent},
    inbox::{InboxCommand, InboxEvent},
    journal::{JournalCommand, JournalEvent},
    library::{LibraryCommand, LibraryEvent},
    mcp::{McpCommand, McpEvent},
    model::{DriverKind, ModelCommand},
    project::{ProjectCommand, ProjectEvent},
    research::{ResearchCommand, ResearchEvent},
    status::{DriverUsage, LimitWindow, StatusCommand, StatusEvent, UsageGroup},
    tangent::{TangentCommand, TangentEvent},
    task::{TaskCommand, TaskEvent},
    worktree::{ChangesError, WorktreeCommand, WorktreeEvent},
};
use rng::Rng;
use world::{COORDINATOR, agent_id, round_cents};

/// How a [`MockCore`] starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MockConfig {
    /// Seed for every random choice.
    pub seed: u64,
    /// Virtual clock at the start, in Unix milliseconds.
    pub start_ms: i64,
    /// Also a plan to give the go for, and work to try.
    pub builds: bool,
}

impl Default for MockConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            // 2026-11-01 09:00 UTC: a fixed time keeps output reproducible.
            start_ms: 1_793_523_600_000,
            builds: false,
        }
    }
}

/// A message and how long to wait before delivering it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheduled {
    /// Virtual milliseconds since the previous message.
    pub delay_ms: u64,
    /// The message.
    pub msg: ServerMsg,
}

type Action = Box<dyn FnOnce(&mut MockCore) + Send>;

struct Pending {
    delay_ms: u64,
    /// The reply this step belongs to, so an interrupt can drop the rest of it.
    reply_of: Option<AgentId>,
    action: Action,
}

/// The mock core. Holds the authoritative state and folds its own events in with [`apply`].
pub struct MockCore {
    rng: Rng,
    state: Snapshot,
    /// Messages already produced, delivered with no delay.
    ready: VecDeque<ServerMsg>,
    /// Future steps, each run when its delay has passed.
    pending: VecDeque<Pending>,
    /// Agents in the middle of a streamed reply.
    replying: BTreeSet<AgentId>,
    next_entry: u64,
    next_inbox: u64,
    next_activity: u64,
    next_message: u64,
    next_subagent: u64,
    next_task: i64,
    reply_count: u64,
    /// What [`AppCommand::Paste`] answers, in turn; see [`MockCore::queue_clipboard`].
    clipboard: VecDeque<Paste>,
    /// The servers `/mcp` lists, for every session; actions change them ([`world::mcp_servers`]).
    mcp: Vec<dovetail_api::mcp::McpServer>,
    /// Tokens in each session's context, as the core counts them from the stream (M13c).
    context_tokens: BTreeMap<AgentId, u64>,
    /// The seeded task's research content, for [`ResearchCommand::Load`].
    research: research::Research,
    /// Pages [`AppCommand::OpenExternal`] was asked to open, oldest first; the mock opens nothing.
    opened: Vec<String>,
    /// Tangents' content, for [`TangentCommand::Load`] (ADR 0017).
    tangents: tangents::Tangents,
    settings: Settings,
    quit: bool,
}

/// The mock sessions' window: they run `claude-opus-5-5`, a 1M model.
const CONTEXT_WINDOW: u64 = 1_000_000;

impl MockCore {
    /// A mock core with its starting world.
    pub fn new(config: MockConfig) -> Self {
        let mut state = world::initial(config.start_ms);
        if config.builds {
            builds::seed(&mut state);
        }
        let mut core = Self {
            rng: Rng::new(config.seed),
            next_task: state.tasks.iter().map(|t| t.id.0).max().unwrap_or(0) + 1,
            next_inbox: state.inbox.iter().map(|i| i.id.0).max().unwrap_or(0) + 1,
            next_activity: state.activity.iter().map(|a| a.id).max().unwrap_or(0) + 1,
            next_message: state.messages.iter().map(|m| m.id).max().unwrap_or(0) + 1,
            state,
            ready: VecDeque::new(),
            pending: VecDeque::new(),
            replying: BTreeSet::new(),
            next_entry: 100,
            next_subagent: 1,
            reply_count: 0,
            clipboard: VecDeque::new(),
            mcp: world::mcp_servers(),
            context_tokens: BTreeMap::new(),
            research: research::seeded(config.start_ms),
            tangents: tangents::seeded(config.start_ms).1,
            opened: Vec::new(),
            settings: Settings {
                file: "/home/you/.config/dovetail/config.toml".into(),
                default_model: Some("opus".into()),
                side_chat_model: Some("sonnet".into()),
                home_model: None,
                max_slices: 3,
                max_efforts: 4,
                coordinator_gb: 4,
                slice_gb: 3,
                accounts: vec!["personal".into(), "work".into()],
            },
            quit: false,
        };
        core.after(3_000, |core| core.finish_setup(&agent_id("picker")));
        core
    }

    /// The opening messages of a connection: [`ServerMsg::Hello`] and the current snapshot.
    pub fn connect(&self) -> Vec<ServerMsg> {
        vec![
            ServerMsg::Hello {
                protocol: PROTOCOL_VERSION,
            },
            ServerMsg::Snapshot(self.state.trimmed()),
        ]
    }

    /// The core's own copy of the state.
    pub fn state(&self) -> &Snapshot {
        &self.state
    }

    /// The pages `gx` asked to open ([`AppCommand::OpenExternal`]), oldest first. The mock opens
    /// no browser.
    pub fn opened(&self) -> &[String] {
        &self.opened
    }

    /// Queues what the next [`AppCommand::Paste`] answers. The mock reads no real
    /// clipboard: with nothing queued it refuses, as the core does with no clipboard tool.
    pub fn queue_clipboard(&mut self, paste: Paste) {
        self.clipboard.push_back(paste);
    }

    /// The answer to a menu request, changing the sample servers as Claude Code would.
    fn mcp_answer(&mut self, request: &McpRequest) -> McpOutcome {
        let Some(name) = request.server() else {
            return McpOutcome::Status(self.mcp.clone());
        };
        let Some(server) = self.mcp.iter_mut().find(|s| s.name == name) else {
            return McpOutcome::Failed(format!("Server not found: {name}"));
        };
        match request {
            McpRequest::Toggle { enabled, .. } => {
                server.status = if *enabled {
                    McpStatus::Connected
                } else {
                    McpStatus::Disabled
                };
                McpOutcome::Done
            }
            McpRequest::Reconnect { .. } => match &server.error {
                Some(error) => McpOutcome::Failed(error.clone()),
                None => McpOutcome::Done,
            },
            McpRequest::Authenticate { .. } if !server.has_auth() => McpOutcome::Failed(
                "Server type \"stdio\" does not support OAuth authentication".into(),
            ),
            McpRequest::Authenticate { .. } => McpOutcome::AuthUrl {
                url: "https://login.example/start".into(),
                callback_expected: false,
            },
            McpRequest::OAuthCallback { .. } => {
                server.status = McpStatus::Connected;
                McpOutcome::Done
            }
            McpRequest::ClearAuth { .. } => {
                server.status = McpStatus::NeedsAuth;
                McpOutcome::Done
            }
            McpRequest::Status => unreachable!("a status request names no server"),
        }
    }

    /// Whether a [`AppCommand::Quit`] has been handled.
    pub fn has_quit(&self) -> bool {
        self.quit
    }

    /// The next message and its delay, or `None` after [`AppCommand::Quit`].
    pub fn next_message(&mut self) -> Option<Scheduled> {
        if self.quit {
            return None;
        }
        let delay_ms = self.peek_delay();
        let msg = self.pop();
        Some(Scheduled { delay_ms, msg })
    }

    /// Virtual milliseconds until the next message.
    pub fn peek_delay(&mut self) -> u64 {
        if !self.ready.is_empty() {
            return 0;
        }
        if self.pending.is_empty() {
            self.plan_something();
        }
        self.pending.front().map_or(0, |p| p.delay_ms)
    }

    /// Lets `ms` of virtual time pass without delivering anything.
    pub fn advance(&mut self, ms: u64) {
        if let Some(front) = self.pending.front_mut() {
            let passed = ms.min(front.delay_ms);
            front.delay_ms -= passed;
            self.state.now_ms += passed as i64;
        }
    }

    /// Delivers the next message, running steps until one produces something.
    pub fn pop(&mut self) -> ServerMsg {
        loop {
            if let Some(msg) = self.ready.pop_front() {
                return msg;
            }
            if self.pending.is_empty() {
                self.plan_something();
            }
            if let Some(step) = self.pending.pop_front() {
                self.state.now_ms += step.delay_ms as i64;
                (step.action)(self);
            }
        }
    }

    /// A stopped job ends at once: the mock's areas have no queue.
    fn change_area(&mut self, command: AreaCommand) {
        let find = |areas: &[Area], command: &AreaCommand| {
            let found = areas.iter().find(|a| match command {
                AreaCommand::SetNotes { area, .. } | AreaCommand::Close { area } => a.id == *area,
                AreaCommand::StopJob { job } => a.jobs.iter().any(|j| j.id == *job),
            });
            found.cloned()
        };
        let Some(mut area) = find(&self.state.areas, &command) else {
            return self.fail("this area is gone".into());
        };
        match command {
            AreaCommand::SetNotes { notes, .. } => area.notes = notes,
            AreaCommand::StopJob { .. } => {
                area.jobs.clear();
                self.update_agent(&area_agent(area.id), |a| {
                    a.status = AgentStatus::Idle;
                    a.task = None;
                    a.worktree = None;
                });
            }
            AreaCommand::Close { area } => return self.emit(Event::Area(AreaEvent::Removed(area))),
        }
        self.emit(Event::Area(AreaEvent::Upserted(area)));
    }

    /// The mock's ideas write no pages of their own.
    fn change_idea(&mut self, command: IdeaCommand) {
        let id = match command {
            IdeaCommand::Start { text } => {
                let id = IdeaId(self.state.ideas.iter().map(|i| i.id.0).max().unwrap_or(0) + 1);
                let chat = world::idea_chat(id, AgentStatus::Working, self.state.now_ms);
                let agent = chat.id.clone();
                self.emit(Event::Agent(AgentEvent::Upserted(chat)));
                let idea = world::idea(id, &text, "");
                self.emit(Event::Idea(IdeaEvent::Upserted(idea)));
                self.append(&agent, EntryKind::User, text);
                self.refresh_totals();
                return self.schedule_reply(agent, true);
            }
            IdeaCommand::Look { idea }
            | IdeaCommand::Send { idea }
            | IdeaCommand::Close { idea } => idea,
        };
        let Some(mut idea) = self.state.ideas.iter().find(|i| i.id == id).cloned() else {
            return self.fail("that idea is closed".into());
        };
        match command {
            IdeaCommand::Send { .. } => {
                idea.sent_ms = Some(self.state.now_ms);
                idea.changed = false;
                self.emit(Event::Idea(IdeaEvent::Upserted(idea)));
            }
            IdeaCommand::Close { .. } => {
                self.remove_agent(&idea_agent(id));
                self.emit(Event::Idea(IdeaEvent::Removed(id)));
            }
            IdeaCommand::Start { .. } | IdeaCommand::Look { .. } => {}
        }
    }

    /// Carries out a command. Its effects are delivered before anything already scheduled.
    pub fn handle(&mut self, command: Command) {
        match command {
            // The mock serves the frozen TUI, which changes projects only by `:project add`.
            Command::Project(ProjectCommand::Create { .. })
            | Command::Project(ProjectCommand::Rename { .. })
            | Command::Project(ProjectCommand::SetAccount { .. })
            | Command::Project(ProjectCommand::AddRepo { .. })
            | Command::Project(ProjectCommand::RemoveRepo { .. }) => {
                self.fail("the mock does not change projects".into())
            }
            Command::Conversation(ConversationCommand::Prompt {
                agent,
                text,
                attachments,
                // The mock has no efforts: a tag is dropped.
                effort: _,
            }) => {
                if self.agent(&agent).is_none() {
                    return self.fail(format!("no agent {}", agent.0));
                }
                self.append_with(&agent, EntryKind::User, text, attachments);
                self.update_agent(&agent, |a| a.status = AgentStatus::Working);
                self.schedule_reply(agent, true);
            }
            Command::Idea(command) => self.change_idea(command),
            Command::Conversation(ConversationCommand::ListPaths { agent, dir }) => {
                let paths = world::paths(dir.as_deref());
                self.emit(Event::Conversation(ConversationEvent::PathsListed {
                    agent,
                    dir,
                    paths,
                }));
            }
            Command::Mcp(McpCommand::Request { agent, request }) => {
                let outcome = self.mcp_answer(&request);
                self.emit(Event::Mcp(McpEvent::Reply {
                    agent,
                    request,
                    outcome,
                }));
            }
            Command::App(AppCommand::Paste { agent }) => {
                let paste = self
                    .clipboard
                    .pop_front()
                    .unwrap_or_else(|| Paste::Refused("the mock core has no clipboard".into()));
                self.emit(Event::App(AppEvent::Pasted { agent, paste }));
            }
            // The mock reads no files, so a pasted path stays text.
            Command::App(AppCommand::PasteText { agent, text }) => {
                self.emit(Event::App(AppEvent::Pasted {
                    agent,
                    paste: Paste::Text(text),
                }))
            }
            // The mock touches nothing outside itself: no clipboard, no editor and no native
            // claude. The answer still comes, so the UI takes its terminal back.
            Command::App(AppCommand::Copy { .. }) => {}
            Command::App(AppCommand::LoadSettings) => {
                self.emit(Event::App(AppEvent::SettingsLoaded(self.settings.clone())));
            }
            Command::App(AppCommand::ChangeSetting(setting)) => {
                self.change_setting(setting);
            }
            Command::App(AppCommand::OpenEditor { .. }) => {
                self.fail("the mock core opens no editor".into())
            }
            Command::App(AppCommand::TerminalReleased) => {}
            Command::App(AppCommand::TakeOver { .. }) => {
                self.emit(Event::App(AppEvent::TerminalReturned {
                    error: Some("the mock core runs no native claude".into()),
                }))
            }
            Command::Agent(AgentCommand::Interrupt { agent }) => {
                if !self.replying.remove(&agent) {
                    return self.fail(format!("{} is not mid-turn", agent.0));
                }
                self.pending.retain(|p| p.reply_of.as_ref() != Some(&agent));
                self.append(&agent, EntryKind::Notice, "Interrupted".into());
                self.settle(&agent);
            }
            Command::Inbox(InboxCommand::AnswerPermission { item, answer }) => {
                let Some(found) = self.inbox_item(item) else {
                    return self.fail(format!("no inbox item {}", item.0));
                };
                if !matches!(found.kind, InboxKind::Permission { .. }) {
                    return self.fail("that item is not a permission request".into());
                }
                self.resolve(item);
                if let InboxKind::Permission { tool, .. } = &found.kind {
                    let verdict = match &answer {
                        PermissionAnswer::Allow => "allowed",
                        PermissionAnswer::AllowAlways => "always allowed",
                        PermissionAnswer::Deny { .. } => "denied",
                    };
                    self.activity(
                        Some(found.agent.clone()),
                        ActivityKind::Permission,
                        format!("{tool}: {verdict}"),
                    );
                }
                if let Some(build) = builds::asked_for(&found.kind) {
                    self.answer_plan(build, &answer);
                }
                let removal = matches!(&found.kind, InboxKind::Permission { tool, .. }
                    if tool == REMOVE_WORKTREE_PERMISSION);
                if removal {
                    // Yes removes the worktree with the slice; no keeps both.
                    match answer {
                        PermissionAnswer::Deny { .. } => self.append(
                            &found.agent,
                            EntryKind::Notice,
                            "Kept: the worktree has unsaved work".into(),
                        ),
                        _ => self.remove_agent(&found.agent),
                    }
                    return;
                }
                if let PermissionAnswer::Deny { message } = answer {
                    let text = match message {
                        Some(m) => format!("Denied: {m}"),
                        None => "Denied".into(),
                    };
                    self.append(&found.agent, EntryKind::Notice, text);
                }
            }
            Command::Inbox(InboxCommand::AnswerQuestion { item, text }) => {
                let Some(found) = self.inbox_item(item) else {
                    return self.fail(format!("no inbox item {}", item.0));
                };
                self.resolve(item);
                self.append(&found.agent, EntryKind::User, text);
            }
            Command::Inbox(InboxCommand::AnswerRound { answers }) => self.answer_round(answers),
            Command::Inbox(InboxCommand::TalkAbout {
                item,
                text,
                attachments,
            }) => self.talk_about(item, text, attachments),
            Command::Inbox(InboxCommand::Dismiss { item }) => {
                if self.inbox_item(item).is_none() {
                    return self.fail(format!("no inbox item {}", item.0));
                }
                self.resolve(item);
            }
            Command::Model(ModelCommand::Set {
                agent,
                model,
                effort,
            }) => {
                // Like the core: a subagent's switch goes to the session it runs in, and an
                // unknown model is refused with the old one kept.
                let Some(found) = self.agent(&agent) else {
                    return self.fail(format!("no agent {}", agent.0));
                };
                let target = match (found.kind, &found.parent) {
                    (AgentKind::Subagent { .. }, Some(parent)) => parent.clone(),
                    _ => agent.clone(),
                };
                let option = self.state.models.iter().find(|o| o.name == model).cloned();
                let Some(option) = option else {
                    return self.fail(format!(
                        "Could not switch {} to {model}: Model '{model}' not found",
                        target.0
                    ));
                };
                let effort = effort.filter(|e| option.supports(*e));
                self.update_agent(&target, |a| {
                    a.model = Some(option.resolved.clone().unwrap_or(option.name.clone()));
                    a.effort = effort;
                });
            }
            Command::Agent(AgentCommand::CyclePermissionMode { agent }) => {
                let Some(found) = self.agent(&agent) else {
                    return self.fail(format!("no agent {}", agent.0));
                };
                // Like the core: a side chat stays read-only.
                if matches!(found.kind, AgentKind::SideChat | AgentKind::Tangent) {
                    return self.fail(format!(
                        "{} is a side chat: it stays read-only, so its mode does not change",
                        found.name
                    ));
                }
                self.update_agent(&agent, |a| {
                    a.permission_mode = match a.permission_mode {
                        PermissionMode::Auto => PermissionMode::AcceptEdits,
                        PermissionMode::AcceptEdits => PermissionMode::Manual,
                        PermissionMode::Manual => PermissionMode::Auto,
                    }
                });
            }
            Command::Agent(AgentCommand::SetPermissionMode { agent, mode }) => {
                self.update_agent(&agent, |a| a.permission_mode = mode);
            }
            Command::Agent(AgentCommand::NewSlice {
                task, name, brief, ..
            }) => {
                if self.agent(&agent_id(&name)).is_some() {
                    return self.fail(format!("a slice named {name} exists"));
                }
                let mut slice = world::session(
                    &name,
                    AgentKind::Slice,
                    AgentStatus::SettingUp,
                    self.state.now_ms,
                );
                slice.task = task;
                slice.worktree = Some(world::worktree(&name));
                slice.status_line = "setup: cargo fetch".into();
                self.emit(Event::Agent(AgentEvent::Upserted(slice)));
                // Starting work on a task marks it started and puts it in Now; nothing moves it
                // back (plan B4, task #7).
                if let Some(mut started) = task.and_then(|t| self.task(t)) {
                    let before = started.clone();
                    if started.status == TaskStatus::Todo {
                        started.status = TaskStatus::InProgress;
                    }
                    if started.status != TaskStatus::Done {
                        started.bucket = Some(Bucket::Now);
                    }
                    if started != before {
                        self.emit(Event::Task(TaskEvent::Upserted(started)));
                    }
                }
                self.append(&agent_id(&name), EntryKind::User, brief);
                self.refresh_totals();
                let id = agent_id(&name);
                self.after(2_500, move |core| core.finish_setup(&id));
            }
            Command::Journal(JournalCommand::Handoff) => {
                let coordinator = agent_id(COORDINATOR);
                if self
                    .agent(&coordinator)
                    .is_some_and(|a| a.status == AgentStatus::Working)
                {
                    return self.fail("turn running; try again when it finishes".into());
                }
                if self.state.journal.as_ref().is_some_and(|j| j.closing) {
                    return self.fail("already waiting for the coordinator's handoff".into());
                }
                self.emit(Event::Journal(JournalEvent::Changed(JournalState {
                    closing: true,
                })));
                self.append(
                    &coordinator,
                    EntryKind::ToAgent,
                    "Dovetail: the user wants a fresh start. Write your handoff.".into(),
                );
                self.after(1_500, move |core| {
                    core.append(
                        &coordinator,
                        EntryKind::Assistant,
                        "Handoff: the tree view is close to done; the picker waits on review."
                            .into(),
                    );
                    core.emit(Event::Journal(JournalEvent::Changed(JournalState {
                        closing: false,
                    })));
                    core.append(
                        &coordinator,
                        EntryKind::Notice,
                        "Fresh start: a new coordinator session, seeded with the handoff. The \
                         previous session's transcript is kept."
                            .into(),
                    );
                    core.update_agent(&coordinator, |a| a.context_pct = Some(3));
                });
            }
            Command::Journal(JournalCommand::FreshSession) => {
                let coordinator = agent_id(COORDINATOR);
                if self
                    .agent(&coordinator)
                    .is_some_and(|a| a.status == AgentStatus::Working)
                {
                    return self.fail("turn running; try again when it finishes".into());
                }
                self.append(
                    &coordinator,
                    EntryKind::Notice,
                    "Fresh coordinator: a new session with no handoff. The previous session's \
                     transcript is kept."
                        .into(),
                );
                self.update_agent(&coordinator, |a| a.context_pct = Some(0));
            }
            Command::Journal(JournalCommand::HandoffAgent { agent }) => {
                if self
                    .agent(&agent)
                    .is_some_and(|a| a.status == AgentStatus::Working)
                {
                    return self.fail("turn running; try again when it finishes".into());
                }
                self.append(
                    &agent,
                    EntryKind::Notice,
                    "Fresh start: a new effort lead session, seeded with the handoff.".into(),
                );
                self.update_agent(&agent, |a| a.context_pct = Some(3));
            }
            Command::Journal(JournalCommand::FreshAgent { agent }) => {
                if self
                    .agent(&agent)
                    .is_some_and(|a| a.status == AgentStatus::Working)
                {
                    return self.fail("turn running; try again when it finishes".into());
                }
                self.append(
                    &agent,
                    EntryKind::Notice,
                    "Fresh session: a new effort lead session with no handoff.".into(),
                );
                self.update_agent(&agent, |a| a.context_pct = Some(0));
            }
            Command::Agent(AgentCommand::NewSideChat { question }) => {
                let n = (1..)
                    .find(|n| self.agent(&agent_id(&format!("side-{n}"))).is_none())
                    .unwrap_or(1);
                let name = format!("side-{n}");
                let chat = world::side_chat(&name, AgentStatus::Working, self.state.now_ms);
                self.emit(Event::Agent(AgentEvent::Upserted(chat)));
                let id = agent_id(&name);
                self.append(&id, EntryKind::User, question);
                self.refresh_totals();
                self.schedule_reply(id, true);
            }
            Command::Agent(AgentCommand::StartEffortLead { effort, brief }) => {
                if effort == dovetail_api::effort::UNSORTED_EFFORT {
                    return self.fail("cannot start an effort lead for Unsorted".into());
                }
                let Some(e) = self.state.efforts.iter().find(|e| e.id == effort).cloned() else {
                    return self.fail(format!("no effort {}", effort.0));
                };
                if e.status != dovetail_api::effort::EffortStatus::Open {
                    return self.fail(format!("effort {} is closed", e.name));
                }
                if self.state.agents.iter().any(|a| {
                    a.kind == AgentKind::EffortLead
                        && a.effort_id == Some(effort)
                        && a.status != AgentStatus::Done
                }) {
                    return self.fail(format!(
                        "effort {} already has an active effort lead",
                        e.name
                    ));
                }
                let name = format!("effort-{}", e.name);
                let mut lead = world::session(
                    &name,
                    AgentKind::EffortLead,
                    AgentStatus::Idle,
                    self.state.now_ms,
                );
                lead.effort_id = Some(effort);
                let id = lead.id.clone();
                self.emit(Event::Agent(AgentEvent::Upserted(lead)));
                let intro = match brief.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                    Some(b) => format!("Effort lead started for {}: {b}", e.name),
                    None => format!("Effort lead started for {}.", e.name),
                };
                self.append(&id, EntryKind::Notice, intro);
                self.refresh_totals();
            }
            Command::Agent(AgentCommand::CloseSlice { agent }) => {
                let Some(found) = self.agent(&agent) else {
                    return self.fail(format!("no agent {}", agent.0));
                };
                // Like the core's archive path: unsaved work in the worktree asks first.
                if let Some(wt) = found.worktree.clone()
                    && self.unsaved(&found, &wt)
                {
                    if !self.asking_to_remove(&agent) {
                        let kind = InboxKind::Permission {
                            tool: REMOVE_WORKTREE_PERMISSION.into(),
                            input: serde_json::json!({
                                "worktree": wt.path,
                                "branch": wt.branch,
                            }),
                            reason: Some(
                                "the slice has uncommitted or unpushed work, which removing it \
                                 would lose"
                                    .into(),
                            ),
                            suggestions: vec![],
                        };
                        self.raise(&agent, kind);
                    }
                    return;
                }
                self.remove_agent(&agent);
            }
            Command::Task(TaskCommand::Create(new)) => {
                let task = Task {
                    id: TaskId(self.next_task),
                    title: new.title,
                    status: TaskStatus::Todo,
                    p_level: new.p_level,
                    bucket: new.bucket,
                    order: self.next_order(new.bucket),
                    deps: vec![],
                    notes: new.notes,
                    pr: new.pr,
                    follow_up_of: new.follow_up_of,
                    coordinator_created: false,
                    related: vec![],
                    effort: Default::default(),
                    criterion: None,
                };
                self.next_task += 1;
                let id = task.id;
                self.activity(
                    None,
                    ActivityKind::Task,
                    format!("task #{} {}: created by you", id.0, task.title),
                );
                self.emit(Event::Task(TaskEvent::Upserted(task)));
                for other in new.related {
                    self.relate(id, other, true);
                }
            }
            Command::Decision(DecisionCommand::Log(new)) => {
                if self.task(new.task).is_none() {
                    return self.fail(format!("no task {}", new.task.0));
                }
                self.log_decision(DecisionAuthor::User, new);
            }
            Command::Task(TaskCommand::Update { id, patch }) => {
                let Some(mut task) = self.task(id) else {
                    return self.fail(format!("no task {}", id.0));
                };
                let mut relations = Vec::new();
                if let Some(text) = dovetail_api::task::describe_task_patch(id, &task.title, &patch)
                {
                    self.activity(None, ActivityKind::Task, text);
                }
                for change in patch {
                    match change {
                        TaskChange::Title(title) => task.title = title,
                        TaskChange::Status(status) => task.status = status,
                        TaskChange::PLevel(p_level) => task.p_level = p_level,
                        TaskChange::Bucket(bucket) => {
                            if bucket != task.bucket {
                                task.order = self.next_order(bucket);
                            }
                            task.bucket = bucket;
                        }
                        TaskChange::Notes(notes) => task.notes = notes,
                        TaskChange::Deps(deps) => task.deps = deps,
                        TaskChange::Pr(pr) => task.pr = pr,
                        TaskChange::Seen => task.coordinator_created = false,
                        TaskChange::Unseen => task.coordinator_created = true,
                        TaskChange::Relate(other) | TaskChange::Unrelate(other) => {
                            relations.push((other, matches!(change, TaskChange::Relate(_))));
                        }
                    }
                }
                self.emit(Event::Task(TaskEvent::Upserted(task)));
                for (other, on) in relations {
                    self.relate(id, other, on);
                }
            }
            Command::Task(TaskCommand::Archive { id }) => {
                let Some(mut task) = self.task(id) else {
                    return self.fail(format!("no task {}", id.0));
                };
                task.status = TaskStatus::Archived;
                self.emit(Event::Task(TaskEvent::Upserted(task)));
            }
            Command::Task(TaskCommand::Reorder { id, delta }) => self.reorder(id, delta),
            Command::Conversation(ConversationCommand::Load { agent, .. }) => {
                // The mock keeps no history beyond the tail.
                self.emit(Event::Conversation(ConversationEvent::Page {
                    agent,
                    entries: vec![],
                    has_more: false,
                }));
            }
            Command::Conversation(ConversationCommand::RunShell { agent, command }) => {
                if self.agent(&agent).is_none() {
                    return self.fail(format!("no agent {}", agent.0));
                }
                if command.trim().is_empty() {
                    return self.fail("empty shell command".into());
                }
                self.append(
                    &agent,
                    EntryKind::Shell,
                    format!("$ {command}\n(mock shell output)"),
                );
            }
            Command::Worktree(WorktreeCommand::Refresh) => {
                let now_ms = self.state.now_ms;
                let infos: Vec<WorktreeInfo> = self
                    .state
                    .agents
                    .iter()
                    .filter(|a| a.kind == AgentKind::Slice)
                    .filter_map(|a| Some(world::worktree_info(a, a.worktree.as_ref()?, now_ms)))
                    .collect();
                for info in infos {
                    self.emit(Event::Worktree(WorktreeEvent::Upserted(info)));
                }
            }
            Command::Worktree(WorktreeCommand::LoadChanges { agent }) => {
                let changes = match self.agent(&agent) {
                    Some(a) if a.worktree.is_some() => Ok(world::worktree_changes()),
                    _ => Err(ChangesError::NoWorktree),
                };
                self.emit(Event::Worktree(WorktreeEvent::ChangesLoaded {
                    agent,
                    changes,
                }));
            }
            Command::Worktree(WorktreeCommand::LoadFile { agent, path }) => {
                self.emit(Event::Worktree(WorktreeEvent::FileLoaded {
                    agent,
                    found: Some(std::path::Path::new("/sample").join(&path)),
                    path,
                    file: Ok("// A sample file.\nfn main() {}\n".into()),
                }));
            }
            Command::App(AppCommand::Resync) => self
                .ready
                .push_back(ServerMsg::Snapshot(self.state.trimmed())),
            Command::App(AppCommand::Quit { .. }) => self.quit = true,
            Command::Project(ProjectCommand::NewResearch { name }) => {
                self.new_research_project(name)
            }
            Command::Project(ProjectCommand::SetWorkingDir { id, path }) => {
                self.set_working_dir(id, path)
            }
            Command::Project(ProjectCommand::MoveRepo {
                project, repo, to, ..
            }) => self.move_repo(project, repo, to),
            Command::Project(ProjectCommand::RemoveOldLink { .. }) => {
                self.fail("the mock touches no files".into())
            }
            Command::Project(ProjectCommand::AdoptMoved { .. }) => {
                self.fail("the mock does not switch projects; the real app restarts on it".into())
            }
            Command::Project(ProjectCommand::Open { .. }) => {
                self.fail("the mock does not switch projects; the real app restarts on it".into())
            }
            // A pretend build, so the working indicator can be tried: it ends with a failure.
            Command::App(AppCommand::StartUpgrade { .. }) => {
                self.emit(Event::App(AppEvent::UpgradeBuilding(true)));
                self.after(6_000, |core| {
                    core.emit(Event::App(AppEvent::UpgradeBuilding(false)));
                    core.fail("not available in the mock".into());
                });
            }
            Command::Worktree(WorktreeCommand::Remove { .. })
            | Command::Project(ProjectCommand::Register { .. })
            | Command::Project(ProjectCommand::SetRecipeProfile { .. })
            | Command::Research(ResearchCommand::StartRound { .. })
            | Command::Research(ResearchCommand::CloseRound { .. })
            | Command::Research(ResearchCommand::DropRound { .. })
            | Command::Research(ResearchCommand::SetKind { .. })
            | Command::Canvas(CanvasCommand::CreateBlock { .. })
            | Command::Canvas(CanvasCommand::RenameBlock { .. })
            | Command::Canvas(CanvasCommand::AddCard { .. })
            | Command::Canvas(CanvasCommand::PlaceCard { .. })
            | Command::Canvas(CanvasCommand::SeeCard { .. })
            | Command::Canvas(CanvasCommand::MoveCard { .. })
            | Command::Canvas(CanvasCommand::DeleteCard { .. })
            | Command::Canvas(CanvasCommand::DropIncoming { .. })
            | Command::Canvas(CanvasCommand::LinkCards { .. })
            | Command::Canvas(CanvasCommand::UnlinkCards { .. })
            | Command::Canvas(CanvasCommand::CardFromReply { .. })
            | Command::Canvas(CanvasCommand::LoadCard { .. })
            | Command::Design(DesignCommand::StartPreview { .. })
            | Command::Design(DesignCommand::RestartPreview { .. })
            | Command::Design(DesignCommand::SelectVariant { .. })
            | Command::Design(DesignCommand::KeepVariants { .. })
            | Command::Effort(EffortCommand::Create(_))
            | Command::Effort(EffortCommand::Rename { .. })
            | Command::Effort(EffortCommand::Update { .. })
            | Command::Effort(EffortCommand::SetWhereWasI { .. })
            | Command::Effort(EffortCommand::ClaimCriterion { .. })
            | Command::Task(TaskCommand::Move { .. })
            | Command::Research(ResearchCommand::FileUnfiled { .. })
            | Command::Model(ModelCommand::SwitchDriver { .. }) => {
                self.fail("not available in the mock".into())
            }
            Command::Effort(
                command @ (EffortCommand::SetBuildSize { .. }
                | EffortCommand::MoveBuild { .. }
                | EffortCommand::Good { .. }
                | EffortCommand::ChangeBuild { .. }
                | EffortCommand::TryBuild { .. }
                | EffortCommand::StopTrying),
            ) => self.handle_build(command),
            Command::Effort(EffortCommand::AddCriterion { effort, text }) => {
                let last = self.state.efforts.iter().flat_map(|e| &e.criteria);
                let id = CriterionId(last.map(|c| c.id.0).max().unwrap_or(0) + 1);
                self.change_criteria(
                    |e| e.id == effort,
                    |criteria| {
                        criteria.push(Criterion {
                            id,
                            effort,
                            text,
                            state: CriterionState::Open,
                            evidence: None,
                            claim_title: None,
                            claimed_ms: None,
                        });
                    },
                );
            }
            Command::Effort(EffortCommand::UpdateCriterion { id, text }) => {
                self.change_criterion(id, |c| c.text = text);
            }
            Command::Effort(EffortCommand::RemoveCriterion { id }) => {
                self.change_criteria(
                    |e| e.criteria.iter().any(|c| c.id == id),
                    |criteria| criteria.retain(|c| c.id != id),
                );
            }
            Command::Effort(EffortCommand::ApproveCriterion { id }) => {
                self.change_criterion(id, |c| c.state = CriterionState::Met);
            }
            Command::Effort(EffortCommand::ReturnCriterion { id, .. }) => {
                self.change_criterion(id, |c| {
                    (c.state, c.evidence) = (CriterionState::Open, None);
                });
            }
            Command::Status(StatusCommand::LoadUsage) => {
                let limit = |name: &str, used_fraction, hours: i64| LimitWindow {
                    name: name.into(),
                    used_fraction,
                    resets_at_ms: Some(self.state.now_ms + hours * 3_600_000),
                };
                let claude = DriverUsage {
                    driver: DriverKind::Claude,
                    plan: Some("max".into()),
                    groups: vec![UsageGroup {
                        name: "Claude".into(),
                        models: String::new(),
                        windows: vec![limit("5-hour", 0.42, 3), limit("Weekly", 0.18, 90)],
                    }],
                    note: None,
                    failed: false,
                };
                let agy = DriverUsage::failed(DriverKind::Agy, "agy is not installed");
                self.emit(Event::Status(StatusEvent::UsageLoaded(vec![claude, agy])));
            }
            Command::App(AppCommand::OpenExternal { url }) => {
                if url.starts_with("http://") || url.starts_with("https://") {
                    self.opened.push(url);
                } else {
                    self.fail(format!("only web pages open in the browser, not {url}"));
                }
            }
            Command::Research(ResearchCommand::StartAsk { task }) => {
                let report = dovetail_api::research::ResearchWhat::Report;
                if self.research.load(task, &report).is_none() {
                    return self.fail(format!(
                        "task #{} has no report yet, so there is nothing to ask about",
                        task.0
                    ));
                }
                let name = format!("ask-{}", task.0);
                let ask = match self.agent(&agent_id(&name)) {
                    Some(ask) => ask,
                    None => world::ask(&name, task, self.state.now_ms),
                };
                self.emit(Event::Agent(AgentEvent::Upserted(ask)));
            }
            Command::Library(LibraryCommand::ListDocs) => {
                let docs = research::docs();
                self.emit(Event::Library(LibraryEvent::DocsListed { docs }));
            }
            Command::Library(LibraryCommand::LoadDoc { path }) => match research::doc(&path) {
                Some(document) => {
                    self.emit(Event::Library(LibraryEvent::DocLoaded { path, document }))
                }
                None => self.fail(format!(
                    "{} is not one of the project's docs",
                    path.display()
                )),
            },
            Command::Library(LibraryCommand::BrowseProject { id }) => {
                let found = self.state.projects.iter().find(|p| p.id == id).cloned();
                match found.and_then(|p| browse::project(&p, self.state.now_ms)) {
                    Some(browsed) => self.emit(Event::Library(LibraryEvent::ProjectBrowsed(
                        Box::new(browsed),
                    ))),
                    None => self.fail(format!("the mock has nothing to show for {}", id.0)),
                }
            }
            Command::Library(LibraryCommand::LoadBrowsed { project, what }) => {
                match browse::load(&project.0, &what) {
                    Some(document) => self.emit(Event::Library(LibraryEvent::BrowsedLoaded {
                        doc: dovetail_api::library::BrowsedDoc { project, what },
                        document,
                    })),
                    None => self.fail(format!("the mock has no such document: {what:?}")),
                }
            }
            Command::Area(command) => self.change_area(command),
            Command::Tangent(TangentCommand::New { question }) => self.new_tangent(question),
            Command::Tangent(TangentCommand::Attach { tangent, task }) => {
                let Some(t) = self.task(task) else {
                    return self.fail(format!("there is no task #{}", task.0));
                };
                self.leave_tangents(tangent, "attached to", &format!("#{} {}", task.0, t.title));
            }
            Command::Tangent(TangentCommand::File { tangent, project }) => {
                let Some(found) = self.tangent(tangent) else {
                    return self.fail(format!("there is no tangent #{}", tangent.0));
                };
                // Filed into the open project, it shows as a task; elsewhere the mock keeps
                // nothing.
                let open = self.state.project.as_ref().map(|p| p.id.clone());
                if open.as_ref() == Some(&project) {
                    self.handle(Command::Task(TaskCommand::Create(NewTask {
                        title: found.task.title.clone(),
                        p_level: None,
                        bucket: None,
                        notes: format!("{}\n\nFiled from Tangents.", found.task.notes),
                        follow_up_of: None,
                        pr: None,
                        related: vec![],
                        effort: Default::default(),
                        criterion: None,
                    })));
                }
                self.leave_tangents(tangent, "filed into", &project.0);
            }
            Command::Tangent(TangentCommand::StartFrom { tangent, project }) => {
                let Some(mut found) = self.tangent(tangent) else {
                    return self.fail(format!("there is no tangent #{}", tangent.0));
                };
                let open = self.state.project.as_ref().map(|p| p.id.clone());
                if open.as_ref() == Some(&project) {
                    self.handle(Command::Task(TaskCommand::Create(NewTask {
                        title: found.task.title.clone(),
                        p_level: None,
                        bucket: None,
                        notes: format!(
                            "Started from the tangent \"{}\" (Tangents #{}).",
                            found.task.title, tangent.0
                        ),
                        follow_up_of: None,
                        pr: None,
                        related: vec![],
                        effort: Default::default(),
                        criterion: None,
                    })));
                }
                found.task.status = TaskStatus::Done;
                found.task.notes = format!("{}\n\nStarted in {}.", found.task.notes, project.0);
                self.activity(
                    None,
                    ActivityKind::Task,
                    format!(
                        "tangent \"{}\" started as a task in {}",
                        found.task.title, project.0
                    ),
                );
                self.emit(Event::Tangent(TangentEvent::Upserted(found)));
                self.refresh_new_tangents();
            }
            Command::Tangent(TangentCommand::Drop { tangent }) => {
                self.leave_tangents(tangent, "dropped", "");
            }
            Command::Tangent(TangentCommand::Load { tangent, what }) => {
                match self.tangents.load(tangent, &what) {
                    Some(content) => self.emit(Event::Tangent(TangentEvent::Loaded {
                        tangent,
                        what,
                        content,
                    })),
                    None => self.fail(format!("the mock has no such tangent content: {what:?}")),
                }
            }
            Command::Research(ResearchCommand::Load { task, what }) => {
                match self.research.load(task, &what) {
                    Some(content) => self.emit(Event::Research(ResearchEvent::Loaded {
                        task,
                        what,
                        content,
                    })),
                    None => self.fail(format!("the mock has no such research: {what:?}")),
                }
            }
        }
    }

    // State helpers

    fn change_criterion(&mut self, id: CriterionId, change: impl FnOnce(&mut Criterion)) {
        self.change_criteria(
            |e| e.criteria.iter().any(|c| c.id == id),
            |criteria| {
                if let Some(criterion) = criteria.iter_mut().find(|c| c.id == id) {
                    change(criterion);
                }
            },
        );
    }

    fn change_criteria(
        &mut self,
        of: impl Fn(&Effort) -> bool,
        change: impl FnOnce(&mut Vec<Criterion>),
    ) {
        let Some(mut effort) = self.state.efforts.iter().find(|e| of(e)).cloned() else {
            return self.fail("no such criterion".into());
        };
        change(&mut effort.criteria);
        self.emit(Event::Effort(EffortEvent::Upserted(effort)));
    }

    fn change_setting(&mut self, setting: Setting) {
        let settings = &mut self.settings;
        match setting {
            Setting::DefaultModel(model) => settings.default_model = model,
            Setting::SideChatModel(model) => settings.side_chat_model = model,
            Setting::HomeModel(model) => settings.home_model = model,
            Setting::MaxSlices(n) => settings.max_slices = n,
            Setting::MaxEfforts(n) => settings.max_efforts = n,
            Setting::CoordinatorGb(n) => settings.coordinator_gb = n,
            Setting::SliceGb(n) => settings.slice_gb = n,
        }
        let settings = self.settings.clone();
        self.emit(Event::App(AppEvent::SettingsLoaded(settings)));
    }

    fn emit(&mut self, event: Event) {
        let seq = self.state.seq + 1;
        let applied = apply(&mut self.state, seq, event.clone());
        debug_assert_eq!(applied, ApplyResult::Applied);
        self.ready.push_back(ServerMsg::Event { seq, event });
    }

    fn fail(&mut self, message: String) {
        self.emit(Event::App(AppEvent::CommandFailed { message }));
    }

    /// `:project new <name> --research`: lists it in the switcher, as the real core does by
    /// resending the snapshot.
    fn new_research_project(&mut self, name: String) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return self.fail("a research project needs a name".into());
        }
        let taken = |p: &ProjectSummary| p.kind == ProjectKind::Research && p.name == name;
        if self.state.projects.iter().any(taken) {
            return self.fail(format!(
                "there is already a research project named `{name}`"
            ));
        }
        let mut id: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        id = id
            .split('-')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        if id.is_empty() {
            id = "project".into();
        }
        self.state.projects.push(ProjectSummary {
            id: ProjectId(id.clone()),
            name,
            repo_path: world::research_project_dir(&id),
            kind: ProjectKind::Research,
            ..ProjectSummary::default()
        });
        self.ready
            .push_back(ServerMsg::Snapshot(self.state.trimmed()));
    }

    /// `:project move`: the mock has no disk, so it trusts the path and only re-points the repo.
    fn move_repo(&mut self, id: ProjectId, repo: Option<String>, to: std::path::PathBuf) {
        let Some(mut summary) = self.state.projects.iter().find(|p| p.id == id).cloned() else {
            return self.fail(format!("there is no project {}", id.0));
        };
        let index = match &repo {
            Some(name) => summary.repos.iter().position(|r| r.name == *name),
            None if summary.repos.len() == 1 => Some(0),
            None => None,
        };
        let Some(index) = index else {
            return self.fail(match repo {
                Some(name) => format!("project {} has no repo named {name}", id.0),
                None => format!("project {} has several repos: name the one to move", id.0),
            });
        };
        let from = std::mem::replace(&mut summary.repos[index].path, to.clone());
        let name = summary.repos[index].name.clone();
        if index == 0 {
            summary.repo_path = to.clone();
        }
        let text = format!("moved {name} from {} to {}", from.display(), to.display());
        self.emit(Event::Project(ProjectEvent::Upserted(summary)));
        self.emit(Event::Project(ProjectEvent::Moved {
            project: id,
            repo: name,
            from,
            to,
            summary: text.clone(),
            old_link: None,
        }));
        self.activity(None, ActivityKind::Lifecycle, text);
    }

    fn set_working_dir(&mut self, id: ProjectId, path: Option<std::path::PathBuf>) {
        let Some(mut summary) = self.state.projects.iter().find(|p| p.id == id).cloned() else {
            return self.fail(format!("there is no project {}", id.0));
        };
        let normalized = match path {
            Some(p) => {
                if p.as_os_str().is_empty() || p.to_str().is_some_and(|s| s.trim().is_empty()) {
                    return self.fail("working directory path cannot be empty".into());
                }
                if let Some(owner) = self.state.projects.iter().find(|other| {
                    other.id != id && other.working_dir.as_deref() == Some(p.as_path())
                }) {
                    return self.fail(format!(
                        "{} is already the working directory of project {}",
                        p.display(),
                        owner.id.0
                    ));
                }
                Some(p)
            }
            None => None,
        };
        summary.working_dir = normalized.clone();
        if summary.repos.is_empty() {
            summary.repo_path = normalized
                .clone()
                .unwrap_or_else(|| world::research_project_dir(&summary.id.0));
        }
        let is_open = self.state.project.as_ref().is_some_and(|p| p.id == id);
        self.emit(Event::Project(ProjectEvent::Upserted(summary)));
        if is_open {
            let text = match &normalized {
                Some(dir) => format!("working directory set to {}", dir.display()),
                None => "working directory cleared to internal home/".into(),
            };
            self.activity(None, ActivityKind::Lifecycle, text);
        }
    }

    fn tangent(&self, id: TaskId) -> Option<TangentSummary> {
        self.state
            .tangents
            .iter()
            .find(|t| t.task.id == id)
            .cloned()
    }

    /// `:tangent`: a new tangent in Tangents and its session, answering in the side panel.
    fn new_tangent(&mut self, question: String) {
        let question = question.trim().to_owned();
        if question.is_empty() {
            return self.fail("a tangent needs a question: :tangent <question>".into());
        }
        let id = TaskId(
            self.state
                .tangents
                .iter()
                .map(|t| t.task.id.0)
                .max()
                .unwrap_or(0)
                + 1,
        );
        let task = Task {
            id,
            title: question
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect(),
            status: TaskStatus::Todo,
            p_level: None,
            bucket: None,
            order: id.0,
            deps: vec![],
            notes: "Asked from Dovetail.".into(),
            pr: None,
            follow_up_of: None,
            coordinator_created: false,
            related: vec![],
            effort: Default::default(),
            criterion: None,
        };
        self.emit(Event::Tangent(TangentEvent::Upserted(TangentSummary {
            task,
            research: None,
        })));
        let agent = world::tangent(id, AgentStatus::Working, self.state.now_ms);
        let agent_id = agent.id.clone();
        self.emit(Event::Agent(AgentEvent::Upserted(agent)));
        self.append(&agent_id, EntryKind::User, question);
        self.refresh_totals();
        self.schedule_reply(agent_id, true);
    }

    /// The mock's tangent turn ended: its answer is filed in Tangents.
    fn tangent_answered(&mut self, tangent: TaskId, body: &str) {
        let Some(mut found) = self.tangent(tangent) else {
            return;
        };
        let now = self.state.now_ms;
        found.research = Some(self.tangents.answer(tangent, body, now));
        self.emit(Event::Tangent(TangentEvent::Upserted(found)));
    }

    /// The tangent leaves Tangents (attached, filed or dropped): its session closes, and the
    /// "new tangents" count follows.
    fn leave_tangents(&mut self, tangent: TaskId, verb: &str, target: &str) {
        let Some(found) = self.tangent(tangent) else {
            return self.fail(format!("there is no tangent #{}", tangent.0));
        };
        self.activity(
            None,
            ActivityKind::Task,
            format!("tangent \"{}\" {verb} {target}", found.task.title)
                .trim_end()
                .to_owned(),
        );
        self.emit(Event::Tangent(TangentEvent::Removed(tangent)));
        let agent = tangent_agent(tangent);
        if self.agent(&agent).is_some() {
            self.remove_agent(&agent);
        }
        self.refresh_new_tangents();
    }

    /// Keeps the "new tangents" item's count true, and takes it out once none are left.
    fn refresh_new_tangents(&mut self) {
        let Some(item) = self
            .state
            .inbox
            .iter()
            .find(|i| matches!(i.kind, InboxKind::NewTangents { .. }))
            .cloned()
        else {
            return;
        };
        let count = self.state.tangents.iter().filter(|t| t.is_new()).count() as u32;
        if count == 0 {
            return self.resolve(item.id);
        }
        if item.kind != (InboxKind::NewTangents { count }) {
            self.emit(Event::Inbox(InboxEvent::Upserted(InboxItem {
                options: Vec::new(),
                round: None,
                kind: InboxKind::NewTangents { count },
                ..item
            })));
        }
    }

    fn after(&mut self, delay_ms: u64, action: impl FnOnce(&mut MockCore) + Send + 'static) {
        self.pending.push_back(Pending {
            delay_ms,
            reply_of: None,
            action: Box::new(action),
        });
    }

    fn reply_step(
        &mut self,
        agent: &AgentId,
        delay_ms: u64,
        action: impl FnOnce(&mut MockCore) + Send + 'static,
    ) {
        self.pending.push_back(Pending {
            delay_ms,
            reply_of: Some(agent.clone()),
            action: Box::new(action),
        });
    }

    fn entry_id(&mut self) -> EntryId {
        self.next_entry += 1;
        EntryId(self.next_entry)
    }

    /// Adds a finished entry to an agent's conversation.
    fn append(&mut self, agent: &AgentId, kind: EntryKind, text: String) {
        self.append_with(agent, kind, text, Vec::new());
    }

    /// Adds a finished entry with attached images.
    fn append_with(
        &mut self,
        agent: &AgentId,
        kind: EntryKind,
        text: String,
        attachments: Vec<Attachment>,
    ) {
        let id = self.entry_id();
        self.emit(Event::Conversation(ConversationEvent::Appended {
            agent: agent.clone(),
            entry: ConversationEntry {
                id,
                at_ms: self.state.now_ms,
                kind,
                text,
                attachments,
                effort: None,
            },
        }));
    }

    fn agent(&self, id: &AgentId) -> Option<Agent> {
        self.state.agents.iter().find(|a| &a.id == id).cloned()
    }

    fn task(&self, id: TaskId) -> Option<Task> {
        self.state.tasks.iter().find(|t| t.id == id).cloned()
    }

    fn inbox_item(&self, id: InboxId) -> Option<InboxItem> {
        self.state.inbox.iter().find(|i| i.id == id).cloned()
    }

    /// Adds `call` tokens to a session's context, or starts over at `compacted` tokens when the
    /// context would pass 95 %, and returns the fill the core would show. A session with no fill
    /// yet keeps none.
    fn grow_context(&mut self, agent: &AgentId, call: u64, compacted: u64) -> Option<u8> {
        let start = self
            .state
            .agents
            .iter()
            .find(|a| &a.id == agent)?
            .context_pct?;
        let tokens = self
            .context_tokens
            .entry(agent.clone())
            .or_insert(u64::from(start) * CONTEXT_WINDOW / 100);
        *tokens += call;
        if *tokens * 100 > CONTEXT_WINDOW * 95 {
            *tokens = compacted;
        }
        let pct = (*tokens * 100 + CONTEXT_WINDOW / 2) / CONTEXT_WINDOW;
        Some(u8::try_from(pct.min(100)).unwrap_or(100))
    }

    fn update_agent(&mut self, id: &AgentId, change: impl FnOnce(&mut Agent)) {
        if let Some(before) = self.agent(id) {
            let mut agent = before.clone();
            change(&mut agent);
            if agent != before {
                agent.last_activity_ms = self.state.now_ms;
                self.emit(Event::Agent(AgentEvent::Upserted(agent)));
            }
        }
    }

    fn refresh_totals(&mut self) {
        let totals = world::totals_of(&self.state);
        if totals != self.state.totals {
            self.emit(Event::Status(StatusEvent::TotalsChanged(totals)));
        }
    }

    fn next_order(&self, bucket: Option<Bucket>) -> i64 {
        self.state
            .tasks
            .iter()
            .filter(|t| t.bucket == bucket)
            .map(|t| t.order + 1)
            .max()
            .unwrap_or(0)
    }

    fn reorder(&mut self, id: TaskId, delta: i32) {
        let Some(task) = self.task(id) else {
            return self.fail(format!("no task {}", id.0));
        };
        let mut peers: Vec<Task> = self
            .state
            .tasks
            .iter()
            .filter(|t| t.bucket == task.bucket && t.status != TaskStatus::Archived)
            .cloned()
            .collect();
        peers.sort_by_key(|t| (t.order, t.id));
        let Some(from) = peers.iter().position(|t| t.id == id) else {
            return;
        };
        let to = (from as i64 + i64::from(delta)).clamp(0, peers.len() as i64 - 1) as usize;
        let moved = peers.remove(from);
        peers.insert(to, moved);
        for (order, mut peer) in peers.into_iter().enumerate() {
            if peer.order != order as i64 {
                peer.order = order as i64;
                self.emit(Event::Task(TaskEvent::Upserted(peer)));
            }
        }
    }

    /// Whether the agent is blocked on the user. A finished turn leaves it idle, not blocked.
    fn has_inbox(&self, agent: &AgentId) -> bool {
        self.state
            .inbox
            .iter()
            .any(|i| &i.agent == agent && !matches!(i.kind, InboxKind::FinishedTurn { .. }))
    }

    fn running_background_children(&self, parent: &AgentId) -> bool {
        self.state.agents.iter().any(|a| {
            a.parent.as_ref() == Some(parent)
                && a.kind == AgentKind::Subagent { background: true }
                && a.status == AgentStatus::Working
        })
    }

    /// Whether removing the slice's worktree would lose work: uncommitted changes or unpushed
    /// commits, from the worktree view's data (or what a refresh would show).
    fn unsaved(&self, agent: &Agent, wt: &WorktreeRef) -> bool {
        let info = self
            .state
            .worktrees
            .iter()
            .find(|w| w.agent == agent.id)
            .cloned()
            .unwrap_or_else(|| world::worktree_info(agent, wt, self.state.now_ms));
        info.unpushed.is_some_and(|n| n > 0) || info.changes.is_some_and(|c| !c.is_clean())
    }

    /// Whether the user is already asked about removing the slice's worktree.
    fn asking_to_remove(&self, agent: &AgentId) -> bool {
        self.state.inbox.iter().any(|i| {
            &i.agent == agent
                && matches!(&i.kind, InboxKind::Permission { tool, .. }
                    if tool == REMOVE_WORKTREE_PERMISSION)
        })
    }

    /// A round of questions with options from the coordinator, as `core_ask_user` raises one:
    /// for building and trying screens. [`spawn`] starts with it.
    pub fn ask_sample_round(&mut self) {
        let round = InboxId(self.next_inbox);
        for sample in world::ROUND {
            let options = sample
                .options
                .iter()
                .map(|(label, why, mark)| QuestionOption {
                    label: (*label).into(),
                    why: (*why).into(),
                    mark: *mark,
                });
            let options: Vec<_> = options.collect();
            let kind = InboxKind::Question {
                text: sample.text.into(),
            };
            self.raise_with(&agent_id(COORDINATOR), kind, |item| {
                item.title = Some(sample.title.into());
                item.options = options;
                item.round = Some(round);
            });
        }
    }

    /// Several answers at once, as one message.
    fn answer_round(&mut self, answers: Vec<QuestionAnswer>) {
        let mut gists = Vec::new();
        let mut agent = None;
        for answer in &answers {
            let found = self
                .inbox_item(answer.item)
                .filter(|i| matches!(i.kind, InboxKind::Question { .. }));
            let Some(found) = found else {
                return self.fail(format!("no question {}", answer.item.0));
            };
            gists.push(found.gist().to_owned());
            agent = Some(found.agent);
        }
        let Some(agent) = agent else {
            return self.fail("there is no answer to send".into());
        };
        let shown: Vec<(&str, &str)> = gists
            .iter()
            .zip(&answers)
            .map(|(gist, a)| (gist.as_str(), a.text.as_str()))
            .collect();
        let shown = shown_answers(&shown);
        for answer in answers {
            self.resolve(answer.item);
        }
        self.append(&agent, EntryKind::User, shown);
        self.schedule_reply(agent, true);
    }

    /// The user's words about an open question: it stays open. The mock makes an option of
    /// them, "new" when they ask for more ideas, so a screen shows one arriving.
    fn talk_about(&mut self, item: InboxId, text: String, attachments: Vec<Attachment>) {
        let found = self
            .inbox_item(item)
            .filter(|i| matches!(i.kind, InboxKind::Question { .. }));
        let Some(found) = found else {
            return self.fail(format!("no question {}", item.0));
        };
        let shown = about_question(found.gist(), &text);
        self.append_with(&found.agent, EntryKind::User, shown, attachments);
        self.after(1_200, move |core| {
            let Some(mut open) = core.inbox_item(item) else {
                return;
            };
            let asked = text.to_lowercase();
            let reply = if asked.contains("explain") {
                "The first one is the smallest step. The others can follow later."
            } else {
                let (label, mark) = if asked.contains("idea") {
                    ("Decide after a first try", OptionMark::New)
                } else {
                    (text.lines().next().unwrap_or_default(), OptionMark::Yours)
                };
                open.options.push(QuestionOption {
                    label: label.into(),
                    why: "from what you wrote".into(),
                    mark: Some(mark),
                });
                core.emit(Event::Inbox(InboxEvent::Upserted(open.clone())));
                "I added that to the question."
            };
            core.append(&open.agent, EntryKind::Assistant, reply.into());
        });
    }

    /// Adds an inbox item and marks its agent as needing the user.
    fn raise(&mut self, agent: &AgentId, kind: InboxKind) {
        self.raise_with(agent, kind, |_| {});
    }

    fn raise_with(&mut self, agent: &AgentId, kind: InboxKind, fill: impl FnOnce(&mut InboxItem)) {
        if self.agent(agent).is_none() {
            return;
        }
        let mut item = InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(self.next_inbox),
            agent: agent.clone(),
            at_ms: self.state.now_ms,
            kind,
        };
        fill(&mut item);
        if let InboxKind::Question { text } = &item.kind {
            // Like the core: the question shows in the conversation too.
            let mut notice = format!("Question for you (also in Needs you): {text}");
            if !item.options.is_empty() {
                notice.push_str("\n\n");
                notice.push_str(&numbered_options(&item.options));
            }
            self.append(agent, EntryKind::Notice, notice);
        }
        self.next_inbox += 1;
        self.emit(Event::Inbox(InboxEvent::Upserted(item)));
        if self.has_inbox(agent) {
            self.update_agent(agent, |a| a.status = AgentStatus::NeedsYou);
        } else {
            self.settle(agent);
        }
        self.refresh_totals();
    }

    /// Resolves an inbox item; its agent carries on if nothing else waits on the user.
    fn resolve(&mut self, item: InboxId) {
        let Some(found) = self.inbox_item(item) else {
            return;
        };
        self.emit(Event::Inbox(InboxEvent::Resolved { id: item }));
        if !self.has_inbox(&found.agent)
            && self.agent(&found.agent).map(|a| a.status) == Some(AgentStatus::NeedsYou)
        {
            let next = if self.replying.contains(&found.agent) {
                AgentStatus::Working
            } else {
                AgentStatus::Idle
            };
            self.update_agent(&found.agent, |a| a.status = next);
        }
        self.refresh_totals();
    }

    /// Puts an agent back to idle, or needs-you if something still waits on the user.
    fn settle(&mut self, agent: &AgentId) {
        let status = if self.has_inbox(agent) {
            AgentStatus::NeedsYou
        } else {
            AgentStatus::Idle
        };
        self.update_agent(agent, |a| a.status = status);
    }

    fn remove_agent(&mut self, agent: &AgentId) {
        let children: Vec<AgentId> = self
            .state
            .agents
            .iter()
            .filter(|a| a.parent.as_ref() == Some(agent))
            .map(|a| a.id.clone())
            .collect();
        for child in children {
            self.remove_agent(&child);
        }
        let items: Vec<InboxId> = self
            .state
            .inbox
            .iter()
            .filter(|i| &i.agent == agent)
            .map(|i| i.id)
            .collect();
        for item in items {
            self.emit(Event::Inbox(InboxEvent::Resolved { id: item }));
        }
        self.replying.remove(agent);
        self.pending.retain(|p| p.reply_of.as_ref() != Some(agent));
        self.emit(Event::Agent(AgentEvent::Removed(agent.clone())));
        self.refresh_totals();
    }

    fn finish_setup(&mut self, agent: &AgentId) {
        if self.agent(agent).map(|a| a.status) != Some(AgentStatus::SettingUp) {
            return;
        }
        self.update_agent(agent, |a| {
            a.status = AgentStatus::Working;
            a.status_line = "reading the brief".into();
            a.memory_mb = Some(205);
        });
        self.activity(
            Some(agent.clone()),
            ActivityKind::Lifecycle,
            format!("{} is set up", agent.0),
        );
        self.schedule_reply(agent.clone(), false);
    }

    fn activity(&mut self, agent: Option<AgentId>, kind: ActivityKind, text: String) {
        let item = ActivityItem {
            id: self.next_activity,
            at_ms: self.state.now_ms,
            agent,
            kind,
            text,
        };
        self.next_activity += 1;
        self.emit(Event::Activity(ActivityEvent::Added(item)));
    }

    // Streamed replies

    /// Queues a whole reply: think, stream the text in chunks, fold the tools, end the turn.
    fn schedule_reply(&mut self, agent: AgentId, answering_user: bool) {
        if !self.replying.insert(agent.clone()) {
            return;
        }
        // Reading mode's Ask answers with one canned, cited reply about the seeded report.
        let ask = self.agent(&agent).map(|a| a.kind) == Some(AgentKind::Ask);
        // A tangent answers with one canned reply, filed as its answer (ADR 0017).
        let tangent = (self.agent(&agent).map(|a| a.kind) == Some(AgentKind::Tangent))
            .then(|| tangent_task(&agent))
            .flatten();
        let text = if ask {
            world::ASK_REPLY
        } else if tangent.is_some() {
            tangents::REPLY
        } else {
            world::REPLIES[(self.reply_count % world::REPLIES.len() as u64) as usize]
        };

        self.reply_count += 1;
        let entry = self.entry_id();

        let think = self.rng.range(400, 1_500);
        // Slices sometimes hand part of the turn to a background subagent; any session may run
        // a foreground one inside its turn.
        let is_slice = self.agent(&agent).map(|a| a.kind) == Some(AgentKind::Slice);
        let delegate = if ask {
            None
        } else if is_slice && self.rng.chance(40) {
            Some(true)
        } else if self.rng.chance(25) {
            Some(false)
        } else {
            None
        };
        let id = agent.clone();
        self.reply_step(&agent, think, move |core| {
            core.update_agent(&id, |a| {
                if a.status != AgentStatus::NeedsYou {
                    a.status = AgentStatus::Working;
                }
            });
            if let Some(background) = delegate {
                core.spawn_subagent(&id, background);
            }
            core.emit(Event::Conversation(ConversationEvent::Appended {
                agent: id,
                entry: ConversationEntry {
                    id: entry,
                    at_ms: core.state.now_ms,
                    kind: EntryKind::Assistant,
                    text: String::new(),
                    attachments: Vec::new(),
                    effort: None,
                },
            }));
        });

        let chars: Vec<char> = text.chars().collect();
        let mut start = 0;
        while start < chars.len() {
            let len = self.rng.range(2, 10) as usize;
            let chunk: String = chars[start..(start + len).min(chars.len())]
                .iter()
                .collect();
            start += len;
            let delay = self.rng.range(30, 90);
            let id = agent.clone();
            self.reply_step(&agent, delay, move |core| {
                core.emit(Event::Conversation(ConversationEvent::AssistantDelta {
                    agent: id,
                    entry,
                    text: chunk,
                }))
            });
        }

        if ask {
            let id = agent.clone();
            self.reply_step(&agent, 200, move |core| {
                core.append(&id, EntryKind::ToolSummary, world::ASK_TOOLS.into())
            });
        } else if !answering_user || self.rng.chance(60) {
            let tools = match self.rng.range(0, 2) {
                0 => "Read src/app.rs · Edit src/app.rs",
                1 => "Grep \"Region\" · Read buffers/inbox.rs · Bash cargo test",
                _ => "Edit theme.rs · Bash cargo clippy",
            };
            let id = agent.clone();
            let delay = self.rng.range(200, 600);
            self.reply_step(&agent, delay, move |core| {
                core.append(&id, EntryKind::ToolSummary, tools.into())
            });
        }

        let preview: String = text
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(80)
            .collect();
        let delay = self.rng.range(100, 300);
        let cost = self.rng.range(1, 6) as f64 / 100.0;
        let id = agent.clone();
        self.reply_step(&agent, delay, move |core| core.end_turn(&id, preview, cost));
        // A tangent's answer is filed in Tangents when its turn ends, as the core does.
        if let Some(task) = tangent {
            self.reply_step(&agent, 0, move |core| core.tangent_answered(task, text));
        }
    }

    /// Ends a turn. The previous finished-turn item is replaced (ADR 0001), and an agent with
    /// background subagents still running gets none, since its turn has not really ended.
    fn end_turn(&mut self, agent: &AgentId, preview: String, cost: f64) {
        self.replying.remove(agent);
        self.update_agent(agent, |a| a.cost_usd = round_cents(a.cost_usd + cost));
        // Like Claude Code's `rate_limit_event`: every turn uses a little of the 5-hour window.
        let used = self
            .state
            .usage
            .five_hour
            .as_ref()
            .map_or(0.0, |w| w.utilization);
        let usage = world::usage(self.state.now_ms, ((used + 0.01) * 100.0).round() / 100.0);
        self.emit(Event::Status(StatusEvent::UsageChanged(usage)));
        // Reading mode's Ask answers in its column: no finished-turn item (ADR 0018).
        if !self.running_background_children(agent)
            && self.agent(agent).is_some_and(|a| {
                a.kind.is_session() && !matches!(a.kind, AgentKind::Ask | AgentKind::Home)
            })
        {
            let old: Vec<InboxId> = self
                .state
                .inbox
                .iter()
                .filter(|i| &i.agent == agent && matches!(i.kind, InboxKind::FinishedTurn { .. }))
                .map(|i| i.id)
                .collect();
            for item in old {
                self.emit(Event::Inbox(InboxEvent::Resolved { id: item }));
            }
            self.raise(agent, InboxKind::FinishedTurn { preview });
        } else {
            self.settle(agent);
            self.refresh_totals();
        }
    }

    // Spontaneous activity

    fn sessions_with(&self, kind: AgentKind, statuses: &[AgentStatus]) -> Vec<AgentId> {
        self.state
            .agents
            .iter()
            .filter(|a| a.kind == kind && statuses.contains(&a.status))
            .map(|a| a.id.clone())
            .collect()
    }

    /// Picks the next thing to happen and queues it after a pause.
    fn plan_something(&mut self) {
        let pause = self.rng.range(300, 2_000);
        for _ in 0..8 {
            let choice = self
                .rng
                .weighted(&[30, 12, 6, 15, 8, 8, 6, 10, 9, 1, 8, 3, 6, 3]);
            if self.try_plan(choice, pause) {
                return;
            }
        }
        // Nothing fitted after several tries; let the coordinator report on things instead.
        let line = self
            .rng
            .pick(&["watching 3 slices", "waiting on CI", "planning M2"])
            .copied()
            .unwrap_or_default();
        self.after(pause, move |core| {
            core.update_agent(&agent_id(COORDINATOR), |a| a.status_line = line.into())
        });
    }

    /// Queues `choice` if it fits the current state.
    fn try_plan(&mut self, choice: usize, pause: u64) -> bool {
        let busy = [AgentStatus::Working, AgentStatus::Idle];
        // Blocked agents still report status and chat; only new work needs a free agent.
        let alive = [
            AgentStatus::Working,
            AgentStatus::Idle,
            AgentStatus::NeedsYou,
        ];
        // The standing "new tangents" item does not crowd out the invented ones.
        let full_inbox = self
            .state
            .inbox
            .iter()
            .filter(|i| !matches!(i.kind, InboxKind::NewTangents { .. }))
            .count()
            >= 6;
        match choice {
            0 => {
                let free: Vec<AgentId> = self
                    .sessions_with(AgentKind::Slice, &[AgentStatus::Working, AgentStatus::Idle])
                    .into_iter()
                    .filter(|a| !self.replying.contains(a))
                    .collect();
                if let Some(agent) = self.rng.pick(&free).cloned() {
                    self.after(pause, move |core| core.schedule_reply(agent, false));
                    return true;
                }
            }
            1 if !full_inbox => {
                if let Some(agent) = self
                    .rng
                    .pick(&self.sessions_with(AgentKind::Slice, &busy))
                    .cloned()
                {
                    let (tool, input) = world::permission_input(self.rng.next_u64());
                    self.after(pause, move |core| {
                        core.raise(
                            &agent,
                            InboxKind::Permission {
                                tool: tool.into(),
                                input,
                                reason: None,
                                suggestions: vec![],
                            },
                        )
                    });
                    return true;
                }
            }
            2 if !full_inbox => {
                if let Some(agent) = self
                    .rng
                    .pick(&self.sessions_with(AgentKind::Slice, &busy))
                    .cloned()
                {
                    let text = self.rng.pick(world::QUESTIONS).copied().unwrap_or_default();
                    self.after(pause, move |core| {
                        core.raise(&agent, InboxKind::Question { text: text.into() })
                    });
                    return true;
                }
            }
            3 => {
                if let Some(agent) = self
                    .rng
                    .pick(&self.sessions_with(AgentKind::Slice, &alive))
                    .cloned()
                {
                    let line = self
                        .rng
                        .pick(world::STATUS_LINES)
                        .copied()
                        .unwrap_or_default();
                    self.after(pause, move |core| {
                        core.update_agent(&agent, |a| a.status_line = line.into())
                    });
                    return true;
                }
            }
            4 => {
                let running = self
                    .state
                    .agents
                    .iter()
                    .filter(|a| {
                        a.kind == AgentKind::Subagent { background: true }
                            && a.status == AgentStatus::Working
                    })
                    .count();
                if running < 3
                    && let Some(parent) = self
                        .rng
                        .pick(&self.sessions_with(AgentKind::Slice, &[AgentStatus::Working]))
                        .cloned()
                {
                    self.after(pause, move |core| core.spawn_subagent(&parent, true));
                    return true;
                }
            }
            5 => {
                let slices: Vec<(AgentId, Option<u32>)> = self
                    .state
                    .agents
                    .iter()
                    .filter(|a| a.kind == AgentKind::Slice && a.status != AgentStatus::SettingUp)
                    .map(|a| {
                        (
                            a.id.clone(),
                            a.task.and_then(|t| self.task(t)).and_then(|t| t.pr),
                        )
                    })
                    .collect();
                if let Some((agent, pr)) = self.rng.pick(&slices).cloned() {
                    let pr = pr.unwrap_or(1232);
                    let (kind, text) = match self.rng.range(0, 2) {
                        0 => (ActivityKind::Pr, format!("pushed to #{pr}")),
                        1 => (ActivityKind::Ci, format!("#{pr} CI passed")),
                        _ => (ActivityKind::Ci, format!("#{pr} CI failed: clippy")),
                    };
                    self.after(pause, move |core| core.activity(Some(agent), kind, text));
                    return true;
                }
            }
            6 => {
                let slices = self.sessions_with(AgentKind::Slice, &alive);
                if let Some(slice) = self.rng.pick(&slices).cloned() {
                    let text = self.rng.pick(world::MESSAGES).copied().unwrap_or_default();
                    let (from, to) = if self.rng.chance(50) {
                        (agent_id(COORDINATOR), slice)
                    } else {
                        (slice, agent_id(COORDINATOR))
                    };
                    self.after(pause, move |core| core.message(from, to, text.into()));
                    return true;
                }
            }
            7 => {
                let sessions: Vec<AgentId> = self
                    .state
                    .agents
                    .iter()
                    .filter(|a| a.kind.is_session() && a.status != AgentStatus::SettingUp)
                    .map(|a| a.id.clone())
                    .collect();
                if let Some(agent) = self.rng.pick(&sessions).cloned() {
                    // One API call's worth of new context; near full, Claude Code compacts. One
                    // draw only: more would shift the seeded stream the tests rely on.
                    let call = self.rng.range(8_000, 40_000);
                    let compacted = 60_000 + call * 3;
                    let memory = self.rng.range(0, 30) as u32;
                    self.after(pause, move |core| {
                        let pct = core.grow_context(&agent, call, compacted);
                        core.update_agent(&agent, |a| {
                            a.context_pct = pct;
                            a.memory_mb = a
                                .memory_mb
                                .map(|m| (m + memory).saturating_sub(12).max(180));
                        });
                        core.refresh_totals();
                    });
                    return true;
                }
            }
            8 => {
                if let Some(agent) = self
                    .state
                    .todos
                    .iter()
                    .find(|t| t.status != TodoStatus::Completed)
                    .and_then(|t| t.created_by.clone())
                {
                    self.after(pause, move |core| core.advance_todos(&agent));
                    return true;
                }
            }
            9 if !full_inbox => {
                if let Some(agent) = self
                    .rng
                    .pick(&self.sessions_with(AgentKind::Slice, &busy))
                    .cloned()
                {
                    self.after(pause, move |core| {
                        core.raise(
                            &agent,
                            InboxKind::Error {
                                text: "cargo test was killed: memory cap reached (2048 MB)".into(),
                            },
                        )
                    });
                    return true;
                }
            }
            // The coordinator files a follow-up it spotted; it lands in Unsorted, marked.
            10 => {
                let unseen = self
                    .state
                    .tasks
                    .iter()
                    .filter(|t| t.coordinator_created)
                    .count();
                let parent = self
                    .rng
                    .pick(&self.state.tasks.iter().map(|t| t.id).collect::<Vec<_>>())
                    .copied();
                let title = self
                    .rng
                    .pick(world::FOLLOW_UPS)
                    .copied()
                    .unwrap_or_default();
                if unseen < 3 {
                    self.after(pause, move |core| core.file_follow_up(title, parent));
                    return true;
                }
            }
            // Claude Code cancels a held permission request (its turn was interrupted).
            11 => {
                let held = self
                    .state
                    .inbox
                    .iter()
                    .filter(|i| matches!(i.kind, InboxKind::Permission { .. }))
                    .map(|i| i.id)
                    .collect::<Vec<_>>();
                if let Some(item) = self.rng.pick(&held).copied() {
                    self.after(pause * 3, move |core| core.withdraw(item));
                    return true;
                }
            }
            // The coordinator logs a decision on a live task.
            13 => {
                let tasks: Vec<TaskId> = self
                    .state
                    .tasks
                    .iter()
                    .filter(|t| t.status == TaskStatus::InProgress)
                    .map(|t| t.id)
                    .collect();
                let pick = self.rng.pick(world::DECISIONS).copied();
                if let (Some(task), Some((text, why, alternative))) =
                    (self.rng.pick(&tasks).copied(), pick)
                {
                    self.after(pause, move |core| {
                        core.log_decision(
                            DecisionAuthor::Agent(agent_id(COORDINATOR)),
                            NewDecision {
                                task,
                                text: text.into(),
                                why: Some(why.into()),
                                alternatives: vec![Alternative {
                                    option: alternative.into(),
                                    why_not: None,
                                }],
                                supersedes: None,
                            },
                        )
                    });
                    return true;
                }
            }
            // A startup-style warning comes and goes (messaging blockers, plan section 7).
            12 => {
                let id = WarningId("messaging".into());
                if self.state.warnings.iter().any(|w| w.id == id) {
                    self.after(pause * 4, move |core| {
                        core.emit(Event::Status(StatusEvent::WarningCleared(id)))
                    });
                } else {
                    self.after(pause, move |core| {
                        core.emit(Event::Status(StatusEvent::WarningSet(Warning {
                            id,
                            text: "DISABLE_TELEMETRY is set: messaging may not work".into(),
                        })))
                    });
                }
                return true;
            }
            _ => {}
        }
        false
    }

    /// Relates two tasks both ways, or removes the relation.
    fn relate(&mut self, a: TaskId, b: TaskId, on: bool) {
        if a == b || self.task(b).is_none() {
            return;
        }
        for (this, that) in [(a, b), (b, a)] {
            if let Some(mut task) = self.task(this) {
                let had = task.related.contains(&that);
                if on && !had {
                    task.related.push(that);
                } else if !on && had {
                    task.related.retain(|t| *t != that);
                } else {
                    continue;
                }
                self.emit(Event::Task(TaskEvent::Upserted(task)));
            }
        }
    }

    fn log_decision(&mut self, by: DecisionAuthor, new: NewDecision) {
        let id = DecisionId(
            self.state
                .decisions
                .iter()
                .map(|d| d.id.0)
                .max()
                .unwrap_or(0)
                + 1,
        );
        self.emit(Event::Decision(DecisionEvent::Added(Decision {
            id,
            task: new.task,
            at_ms: self.state.now_ms,
            by,
            text: new.text,
            why: new.why,
            alternatives: new.alternatives,
            supersedes: new.supersedes,
            evidence: Vec::new(),
        })));
    }

    fn file_follow_up(&mut self, title: &str, follow_up_of: Option<TaskId>) {
        let task = Task {
            id: TaskId(self.next_task),
            title: title.into(),
            status: TaskStatus::Todo,
            p_level: None,
            bucket: None,
            order: self.next_order(None),
            deps: vec![],
            notes: String::new(),
            pr: None,
            follow_up_of,
            coordinator_created: true,
            related: vec![],
            effort: Default::default(),
            criterion: None,
        };
        self.next_task += 1;
        self.emit(Event::Task(TaskEvent::Upserted(task)));
        self.activity(
            Some(agent_id(COORDINATOR)),
            ActivityKind::Lifecycle,
            format!("filed “{title}”"),
        );
    }

    /// A permission request disappears because Claude Code withdrew it.
    fn withdraw(&mut self, item: InboxId) {
        let Some(found) = self.inbox_item(item) else {
            return;
        };
        self.resolve(item);
        self.append(
            &found.agent,
            EntryKind::Notice,
            "Permission request withdrawn".into(),
        );
    }

    fn message(&mut self, from: AgentId, to: AgentId, text: String) {
        let message = AgentMessage {
            id: self.next_message,
            at_ms: self.state.now_ms,
            from: from.clone(),
            to: to.clone(),
            text,
        };
        self.next_message += 1;
        self.emit(Event::Activity(ActivityEvent::MessageAdded(message)));
        self.activity(
            Some(from.clone()),
            ActivityKind::Message,
            format!("{} → {}", from.0, to.0),
        );
    }

    fn advance_todos(&mut self, agent: &AgentId) {
        let mut lists: BTreeMap<TodoListId, Vec<TodoItem>> = BTreeMap::new();
        for item in self
            .state
            .todos
            .iter()
            .filter(|t| t.created_by.as_ref() == Some(agent))
        {
            lists
                .entry(item.list.clone())
                .or_default()
                .push(item.clone());
        }
        let Some((list, mut items)) = lists.into_iter().next() else {
            return;
        };
        if let Some(current) = items
            .iter_mut()
            .find(|t| t.status == TodoStatus::InProgress)
        {
            current.status = TodoStatus::Completed;
        }
        if let Some(next) = items.iter_mut().find(|t| t.status == TodoStatus::Pending) {
            next.status = TodoStatus::InProgress;
        }
        self.emit(Event::Agent(AgentEvent::TodosReplaced { list, items }));
    }

    // Subagents

    /// Starts a subagent under `parent`: a background one with progress and a summary, or a
    /// foreground one that works inside the parent's turn.
    fn spawn_subagent(&mut self, parent: &AgentId, background: bool) {
        let Some(parent_agent) = self.agent(parent) else {
            return;
        };
        let id = format!(
            "{}-{}",
            if background { "bg" } else { "fg" },
            self.next_subagent
        );
        self.next_subagent += 1;
        let description = self
            .rng
            .pick(world::SUBAGENT_TASKS)
            .copied()
            .unwrap_or_default();
        let mut sub = world::subagent(&id, &parent_agent, background, self.state.now_ms);
        sub.status_line = description.into();
        if background {
            sub.progress = Some(SubagentProgress {
                description: description.into(),
                last_tool: None,
                tool_uses: 0,
                summary: None,
                ..SubagentProgress::default()
            });
        }
        self.emit(Event::Agent(AgentEvent::Upserted(sub)));
        self.prune_finished_subagents(parent);

        let sub_id = agent_id(&id);
        let parent = parent.clone();
        let ticks = self.rng.range(2, 5);
        for _ in 0..ticks {
            let tool = self.rng.pick(world::TOOLS).copied().unwrap_or_default();
            let delay = self.rng.range(800, 2_000);
            let target = sub_id.clone();
            self.after(delay, move |core| {
                core.update_agent(&target, |a| {
                    if let Some(p) = a.progress.as_mut() {
                        p.tool_uses += 1;
                        p.last_tool = Some(tool.into());
                    }
                    a.cost_usd = round_cents(a.cost_usd + 0.01);
                })
            });
        }
        let delay = self.rng.range(800, 2_000);
        self.after(delay, move |core| {
            core.update_agent(&sub_id, |a| {
                a.status = AgentStatus::Done;
                if let Some(p) = a.progress.as_mut() {
                    p.summary = Some(format!(
                        "Finished: {}. Three matches, all in the tree buffer.",
                        p.description
                    ));
                }
            });
            core.activity(
                Some(sub_id.clone()),
                ActivityKind::Lifecycle,
                format!("{} finished", sub_id.0),
            );
            core.refresh_totals();
            // The parent's turn only really ends once its background work has reported.
            if background
                && !core.replying.contains(&parent)
                && !core.running_background_children(&parent)
            {
                core.end_turn(
                    &parent,
                    "Background work finished; results are in.".into(),
                    0.0,
                );
            }
        });
    }

    /// Keeps at most one finished subagent per parent.
    fn prune_finished_subagents(&mut self, parent: &AgentId) {
        let finished: Vec<AgentId> = self
            .state
            .agents
            .iter()
            .filter(|a| a.parent.as_ref() == Some(parent) && a.status == AgentStatus::Done)
            .map(|a| a.id.clone())
            .collect();
        if finished.len() > 1 {
            for old in &finished[..finished.len() - 1] {
                self.remove_agent(old);
            }
        }
    }
}

/// Runs a mock core on its own thread, pacing messages in real time.
///
/// `speed` scales the virtual delays: 1.0 is real time, 2.0 twice as fast. The thread ends on
/// [`AppCommand::Quit`] or when the UI drops its end of the link.
pub fn spawn(config: MockConfig, speed: f64) -> CoreLink {
    let (command_tx, command_rx) = mpsc::channel::<Command>();
    let (message_tx, message_rx) = mpsc::channel::<ServerMsg>();
    thread::spawn(move || {
        let mut core = MockCore::new(config);
        // Someone trying a screen needs something to answer; the first snapshot holds it.
        core.ask_sample_round();
        core.ready.clear();
        for msg in core.connect() {
            if message_tx.send(msg).is_err() {
                return;
            }
        }
        while !core.has_quit() {
            let delay =
                Duration::from_secs_f64(core.peek_delay() as f64 / 1_000.0 / speed.max(0.01));
            let started = Instant::now();
            match command_rx.recv_timeout(delay) {
                Ok(command) => {
                    let passed = started.elapsed().as_secs_f64() * 1_000.0 * speed;
                    core.advance(passed as u64);
                    core.handle(command);
                    // Deliver the command's effects at once.
                    while core.peek_delay() == 0 && !core.has_quit() {
                        if message_tx.send(core.pop()).is_err() {
                            return;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if message_tx.send(core.pop()).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    CoreLink {
        commands: command_tx,
        messages: message_rx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sessions_fill_grows_by_tokens_and_drops_when_it_compacts() {
        let mut core = MockCore::new(MockConfig::default());
        let coordinator = agent_id(COORDINATOR);
        let start = core
            .state
            .agents
            .iter()
            .find(|a| a.id == coordinator)
            .and_then(|a| a.context_pct)
            .expect("the coordinator has a fill");
        let grown = core.grow_context(&coordinator, 40_000, 100_000);
        assert_eq!(grown, Some(start + 4));
        // Past 95 % the session compacts to the given size.
        let mut pct = grown;
        while pct.is_some_and(|p| p >= 20) {
            pct = core.grow_context(&coordinator, 40_000, 100_000);
        }
        assert_eq!(pct, Some(10));
        // A subagent has no fill and gets none.
        let sub = core.state.agents.iter().find(|a| !a.kind.is_session());
        if let Some(sub) = sub.map(|a| a.id.clone()) {
            assert_eq!(core.grow_context(&sub, 40_000, 100_000), None);
        }
    }
}
