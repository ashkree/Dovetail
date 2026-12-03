//! What "this agent" and "this task" mean right now, and the actions that act on them.

use dovetail_api::{
    Command,
    activity::inbox::InboxId,
    agents::agent::{AgentCommand, AgentId, AgentKind, AgentStatus, PermissionMode, SessionLock},
    agents::mcp::{McpCommand, McpOutcome, McpRequest},
    agents::model::DriverKind,
    app::AppCommand,
    research::ResearchCommand,
    tracking::effort::{
        EffortChange, EffortCommand, EffortId, EffortStatus, UNSORTED_EFFORT, effort_name,
    },
    tracking::task::TaskId,
};

use super::{App, ChatSite, Confirm, Then};
use crate::buffers::InputTarget;
use crate::buffers::mcp::McpStep;
use crate::keymap::action::Action;
use crate::keymap::command::{self, RoundArg};
use crate::keymap::mode::Mode;
use crate::layout::region::{BufferKind, RegionId, Regions};

/// The next mode in the cycle auto, acceptEdits, manual (Decision 15, permission mode).
fn next_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Auto => PermissionMode::AcceptEdits,
        PermissionMode::AcceptEdits => PermissionMode::Manual,
        PermissionMode::Manual => PermissionMode::Auto,
    }
}

fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Auto => "auto",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Manual => "manual",
    }
}

impl App {
    /// Focuses the side region showing the inbox (the top one by default, ADR 0008).
    /// Focuses the inbox; when no region shows it, it goes back where the default layout has it.
    pub(super) fn focus_inbox(&mut self) {
        let region = match self.regions.side_showing(BufferKind::Inbox) {
            Some(region) => region,
            None => {
                let Some(region) = Regions::default_side_of(BufferKind::Inbox) else {
                    return;
                };
                self.regions.show(region, BufferKind::Inbox);
                region
            }
        };
        self.regions.set_focus(region);
    }

    pub(super) fn coordinator(&self) -> Option<AgentId> {
        self.snap
            .agents
            .iter()
            .find(|a| a.kind == AgentKind::Coordinator)
            .map(|a| a.id.clone())
    }

    /// Who `i` talks to (plan A11): the agent in the main region when it has focus, the agent
    /// selected in a tree (the side column's or the efforts tree) when it has focus, the side chat
    /// shown when the side panel has focus, otherwise the coordinator.
    pub(super) fn chat_target(&self) -> Option<AgentId> {
        if self.regions.focused_buffer() == BufferKind::SidePanel
            && let Some(agent) = self.buffers.panel.agent()
        {
            return Some(agent.clone());
        }
        let from_tree = match self.regions.focused_buffer() {
            BufferKind::Tree => self.buffers.tree.selected_agent(&cx!(self)),
            BufferKind::Efforts => self.buffers.efforts.selected_agent(&cx!(self)),
            _ => None,
        };
        let from_main = (self.regions.focus() == RegionId::Main
            && self.regions.buffer(RegionId::Main) == BufferKind::Conversation)
            .then(|| self.buffers.conversation.agent().cloned())
            .flatten();
        from_main.or(from_tree).or_else(|| self.coordinator())
    }

    /// The agent `<leader>sm` and `<leader>sx` act on: like [`chat_target`](Self::chat_target),
    /// except that with the inbox focused it is the selected item's agent.
    pub(super) fn focused_agent(&self) -> Option<AgentId> {
        let item = match self.regions.focused_buffer() {
            BufferKind::Inbox => self.buffers.inbox.selected(&self.snap),
            BufferKind::InboxDetail => self.buffers.inbox_detail.current(&self.snap),
            _ => None,
        };
        if let Some(item) = item {
            return Some(item.agent.clone());
        }
        self.chat_target()
    }

    /// The worktree path of the slice in focus ([`focused_agent`](Self::focused_agent): the tree
    /// row, the open conversation or the selected inbox item); `None` for anything that is not a
    /// slice with a worktree.
    pub(super) fn focused_slice_worktree(&self) -> Option<std::path::PathBuf> {
        let id = self.focused_agent()?;
        let agent = self.snap.agents.iter().find(|a| a.id == id)?;
        (agent.kind == AgentKind::Slice)
            .then(|| agent.worktree.as_ref().map(|w| w.path.clone()))
            .flatten()
    }

    pub(super) fn start_chat(&mut self, agent: AgentId) {
        // In the side panel, the panel's own chat bar: the main region stays as it is.
        if self.chats_in_panel(&agent) {
            if self.chat_site != ChatSite::Panel {
                self.chat_view_mut().park_chat();
            }
            self.chat_site = ChatSite::Panel;
            self.clear_finished_turn(&agent);
            self.buffers.panel.conversation_mut().begin_chat(agent);
            self.input = None;
            self.mode = Mode::Insert;
            return;
        }
        if self.chat_site != ChatSite::Main {
            self.chat_view_mut().park_chat();
            self.chat_site = ChatSite::Main;
        }
        // The main region's chat bar is in Layout B.
        if self.reading_mode() {
            self.leave_reading_mode();
        }
        self.show_agent(agent.clone());
        self.buffers.conversation.begin_chat(agent);
        self.input = None;
        // The input lives in the main pane, so focus goes with it.
        self.regions.set_focus(RegionId::Main);
        self.mode = Mode::Insert;
    }

    /// The task in focus: the one under the tree cursor, the selected inbox item's, the open
    /// conversation's agent's, or the open task detail.
    pub(super) fn focused_task(&self) -> Option<TaskId> {
        let task_of = |agent: &AgentId| self.snap.agents.iter().find(|a| &a.id == agent)?.task;
        match self.regions.focused_buffer() {
            BufferKind::Tree => self.buffers.tree.selected_task(&cx!(self)),
            BufferKind::Inbox => self
                .buffers
                .inbox
                .selected(&self.snap)
                .and_then(|item| task_of(&item.agent)),
            BufferKind::Conversation => self.buffers.conversation.agent().and_then(task_of),
            BufferKind::TaskDetail => self.buffers.task_detail.task(),
            BufferKind::InboxDetail => self
                .buffers
                .inbox_detail
                .current(&self.snap)
                .and_then(|item| task_of(&item.agent)),
            BufferKind::Efforts => self.buffers.efforts.selected_task(&cx!(self)),
            BufferKind::EffortDetail => self.buffers.effort_detail.selected_task(&cx!(self)),
            BufferKind::Library => self.buffers.library.selected_task(),
            BufferKind::Reader | BufferKind::Ask => self.buffers.reader.task(),
            // Side chats have no task.
            BufferKind::Activity
            | BufferKind::Messages
            | BufferKind::SidePanel
            | BufferKind::Tangents
            | BufferKind::Home
            | BufferKind::Mcp => None,
        }
    }

    /// The effort currently selected in the focused tree, or the focused task's effort,
    /// falling back to the app's [`focused_effort`](Self::focused_effort).
    pub fn selected_effort(&self) -> Option<EffortId> {
        let from_focus = match self.regions.focused_buffer() {
            BufferKind::Tree => self.buffers.tree.selected_effort(&cx!(self)),
            BufferKind::Efforts => self.buffers.efforts.selected_effort(&cx!(self)),
            BufferKind::EffortDetail => self.buffers.effort_detail.effort(),
            _ => self
                .focused_task()
                .and_then(|id| self.snap.tasks.iter().find(|t| t.id == id))
                .map(|t| crate::buffers::tasks::efforts::resolve_effort(&self.snap, t.effort)),
        };
        from_focus.or(self.focused_effort)
    }

    /// Shows a task's detail in the main region.
    /// `return_to`: where `Esc` returns (`Efforts`, `EffortDetail`, or `Conversation`).
    pub(super) fn open_task(&mut self, id: TaskId, return_to: BufferKind) {
        if self.reading_mode() {
            self.leave_reading_mode();
        }
        if let Some(task) = self.snap.tasks.iter().find(|t| t.id == id) {
            let effort = crate::buffers::tasks::efforts::resolve_effort(&self.snap, task.effort);
            self.set_focused_effort(effort);
        }
        self.task_detail_return = return_to;
        self.buffers.task_detail.show(id);
        self.regions.show(RegionId::Main, BufferKind::TaskDetail);
        self.regions.set_focus(RegionId::Main);
        self.request_research_listing(id);
    }

    /// Shows an effort's detail in the main region.
    /// `from_efforts`: opened from the efforts tree, so `Esc` goes back to it; otherwise back to
    /// the conversation.
    pub(super) fn open_effort(&mut self, id: EffortId, from_efforts: bool) {
        if self.reading_mode() {
            self.leave_reading_mode();
        }
        self.set_focused_effort(id);
        self.effort_detail_return = if from_efforts {
            BufferKind::Efforts
        } else {
            BufferKind::Conversation
        };
        self.buffers.effort_detail.show(id);
        self.regions.show(RegionId::Main, BufferKind::EffortDetail);
        self.regions.set_focus(RegionId::Main);
    }

    /// Toggles the compact effort-switch strip above the conversation.
    pub(super) fn toggle_effort_strip(&mut self) {
        if self.show_effort_strip {
            self.show_effort_strip = false;
            return;
        }
        let has_effort = self
            .focused_effort
            .filter(|id| *id != UNSORTED_EFFORT)
            .is_some_and(|id| self.snap.efforts.iter().any(|e| e.id == id));
        if has_effort {
            self.show_effort_strip = true;
        } else {
            self.note = Some("no effort in focus".into());
        }
    }

    /// Asks the core for a task's findings and sources, if the task has research.
    pub(super) fn request_research_listing(&mut self, task: TaskId) {
        if self.snap.research.iter().any(|r| r.task == task) {
            self.outbox.push(Command::Research(ResearchCommand::Load {
                task,
                what: dovetail_api::research::ResearchWhat::Listing,
            }));
        }
    }

    /// Shows an inbox item in full in the main region; the inbox keeps it selected.
    pub(super) fn open_inbox_item(&mut self, id: InboxId) {
        if self.reading_mode() {
            self.leave_reading_mode();
        }
        self.buffers.inbox.select_item(&self.snap, id);
        self.buffers.inbox_detail.show(id);
        self.regions.show(RegionId::Main, BufferKind::InboxDetail);
        self.regions.set_focus(RegionId::Main);
    }

    /// Shows a buffer in the main region, or goes back to the conversation if it is already
    /// there ("Esc or the same key goes back").
    pub(super) fn toggle_main(&mut self, kind: BufferKind) {
        if self.regions.buffer(RegionId::Main) == kind {
            self.regions.show(RegionId::Main, BufferKind::Conversation);
        } else {
            self.regions.show(RegionId::Main, kind);
            self.regions.set_focus(RegionId::Main);
        }
    }

    /// `:mcp`, `/mcp`, `<leader>M`: opens the dedicated MCP servers buffer for `agent`'s session
    /// (`None`: the focused one, toggling back to the conversation if already open).
    pub(super) fn open_mcp(&mut self, agent: Option<AgentId>) {
        if agent.is_none() && self.regions.buffer(RegionId::Main) == BufferKind::Mcp {
            self.buffers.mcp.cancel_paste();
            self.mode = Mode::Normal;
            self.regions.show(RegionId::Main, BufferKind::Conversation);
            return;
        }
        let Some(agent) = agent.or_else(|| self.focused_agent()) else {
            self.note = Some("no session to show MCP servers for".into());
            return;
        };
        let Some((session, _)) = self.session_of(&agent) else {
            self.note = Some("no session to show MCP servers for".into());
            return;
        };
        let (name, driver) = self
            .snap
            .agents
            .iter()
            .find(|a| a.id == session)
            .map_or_else(
                || (session.0.clone(), DriverKind::Claude),
                |a| (a.name.clone(), a.driver),
            );
        if self.reading_mode() {
            self.leave_reading_mode();
        }
        self.buffers.mcp.open(session.clone(), name, driver);
        if driver == DriverKind::Claude {
            self.outbox.push(Command::Mcp(McpCommand::Request {
                agent: session,
                request: McpRequest::Status,
            }));
        }
        self.mode = Mode::Normal;
        self.regions.show(RegionId::Main, BufferKind::Mcp);
        self.regions.set_focus(RegionId::Main);
    }

    /// Applies an MCP reply from the core to the MCP buffer when it matches the displayed session.
    pub(super) fn mcp_reply(&mut self, agent: &AgentId, request: &McpRequest, outcome: McpOutcome) {
        if self.buffers.mcp.session() != Some(agent) {
            return;
        }
        let steps = self.buffers.mcp.reply(request, outcome);
        if self.buffers.mcp.is_pasting() && self.regions.focused_buffer() == BufferKind::Mcp {
            self.mode = Mode::Insert;
        }
        self.mcp_steps(steps);
    }

    /// Executes follow-up steps from the MCP buffer (requests or opening an auth URL).
    pub(super) fn mcp_steps(&mut self, steps: Vec<McpStep>) {
        for step in steps {
            match step {
                McpStep::Ask(request) => {
                    let Some(agent) = self.buffers.mcp.session().cloned() else {
                        continue;
                    };
                    self.outbox
                        .push(Command::Mcp(McpCommand::Request { agent, request }));
                }
                McpStep::Open(url) => self.open_external(url),
            }
        }
    }

    /// The session a command about "this agent" applies to. A subagent has no session of its
    /// own, so it is its parent's (plan B20); the flag says it was redirected.
    pub(super) fn session_of(&self, id: &AgentId) -> Option<(AgentId, bool)> {
        let agent = self.snap.agents.iter().find(|a| &a.id == id)?;
        match (&agent.kind, &agent.parent) {
            (AgentKind::Subagent { .. }, Some(parent)) => Some((parent.clone(), true)),
            _ => Some((agent.id.clone(), false)),
        }
    }

    /// Runs an action that may take text after it (`:spawn name brief`, `:interrupt name`).
    pub(super) fn run_with_arg(&mut self, action: Action, arg: &str) {
        let arg = arg.trim();
        match action {
            Action::NewSlice if arg.is_empty() => self.start_input(InputTarget::SliceName, ""),
            Action::NewSideChat if arg.is_empty() => {
                self.start_input(InputTarget::SideChatQuestion, "")
            }
            Action::NewSideChat => self.new_side_chat(arg.to_string()),
            Action::NewTangent if arg.is_empty() => {
                self.start_input(InputTarget::TangentQuestion, "")
            }
            Action::NewTangent => self.new_tangent(arg.to_string()),
            Action::Upgrade => match command::parse_upgrade(arg) {
                Some(local) => {
                    self.outbox
                        .push(Command::App(AppCommand::StartUpgrade { local }));
                    self.note = Some(if !local {
                        "building the upgrade from origin/main; \"Upgrade ready\" appears in Needs you"
                            .into()
                    } else {
                        "building the upgrade from this checkout; \"Upgrade ready\" appears in Needs you".into()
                    });
                }
                None => self.note = Some("usage: :upgrade [--local]".into()),
            },
            Action::StartRound => self.round(arg),
            Action::PickModel => self.open_model_selector((!arg.is_empty()).then_some(arg)),
            Action::NewProject => self.new_project(arg),
            Action::SetWorkingDir => self.project_dir(arg),
            Action::MoveRepo => self.move_repo(arg),
            Action::ListResearch => match command::parse_research_kind(arg) {
                Some(kind) => self.research_kind(kind),
                None => self.run(Action::ListResearch),
            },
            Action::NewSlice => {
                let (name, brief) = command::parse_spawn(arg);
                self.new_slice(name.to_string(), brief.to_string());
            }
            Action::Interrupt => {
                let target = if arg.is_empty() {
                    self.focused_agent()
                } else {
                    self.snap
                        .agents
                        .iter()
                        .find(|a| a.name == arg)
                        .map(|a| a.id.clone())
                };
                let Some(target) = target else {
                    self.note = Some(format!("no agent named {arg}"));
                    return;
                };
                match self.session_of(&target) {
                    // A subagent cannot be stopped alone: ask before stopping its whole session
                    // (decided 2026-11-03).
                    Some((agent, true)) => {
                        let prompt = self.interrupt_prompt(&target, &agent);
                        self.confirm = Some(Confirm {
                            prompt,
                            then: Then::Commands(vec![Command::Agent(AgentCommand::Interrupt {
                                agent,
                            })]),
                            otherwise: None,
                        });
                    }
                    Some((agent, false)) => self
                        .outbox
                        .push(Command::Agent(AgentCommand::Interrupt { agent })),
                    None => self.note = Some(format!("no agent named {arg}")),
                }
            }
            Action::TaskAddDecision => match self.focused_task() {
                Some(task) if arg.is_empty() => {
                    self.start_input(InputTarget::Decision(task), "");
                }
                Some(task) => self.log_decision(task, arg.to_string()),
                None => self.note = Some("no task in focus to decide on".into()),
            },
            Action::EffortNew => match command::parse_effort_new(arg) {
                Ok(new) => {
                    self.outbox
                        .push(Command::Effort(EffortCommand::Create(new)));
                }
                Err(msg) => self.note = Some(msg.into()),
            },
            Action::EffortRename => self.effort_rename(arg),
            Action::EffortGoal => self.effort_goal(arg),
            Action::EffortClose => self.effort_set_status(EffortStatus::Closed),
            Action::EffortReopen => self.effort_set_status(EffortStatus::Open),
            Action::EffortMoveTask => self.effort_move_task(),
            Action::EffortFocus => self.effort_focus(arg),
            Action::StartEffortLead => {
                let brief = (!arg.trim().is_empty()).then(|| arg.trim().to_string());
                self.effort_start_lead(brief);
            }
            other => self.run(other),
        }
    }

    fn effort_rename(&mut self, arg: &str) {
        if arg.is_empty() {
            self.note = Some("usage: :effort rename <name>".into());
            return;
        }
        let Some(id) = self.selected_effort() else {
            self.note = Some("no effort selected".into());
            return;
        };
        if id == UNSORTED_EFFORT {
            self.note = Some("Unsorted cannot be renamed".into());
            return;
        }
        self.outbox.push(Command::Effort(EffortCommand::Rename {
            id,
            name: arg.to_string(),
        }));
    }

    fn effort_goal(&mut self, arg: &str) {
        if arg.is_empty() {
            self.note = Some("usage: :effort goal <text>".into());
            return;
        }
        let Some(id) = self.selected_effort() else {
            self.note = Some("no effort selected".into());
            return;
        };
        if id == UNSORTED_EFFORT {
            self.note = Some("Unsorted has no editable goal".into());
            return;
        }
        self.outbox.push(Command::Effort(EffortCommand::Update {
            id,
            patch: vec![EffortChange::QuestionOrGoal(arg.to_string())],
        }));
    }

    pub(super) fn effort_set_status(&mut self, status: EffortStatus) {
        let Some(id) = self.selected_effort() else {
            self.note = Some("no effort selected".into());
            return;
        };
        if id == UNSORTED_EFFORT {
            self.note = Some(match status {
                EffortStatus::Closed => "Unsorted cannot be closed".into(),
                EffortStatus::Open => "Unsorted is always open".into(),
            });
            return;
        }
        self.outbox.push(Command::Effort(EffortCommand::Update {
            id,
            patch: vec![EffortChange::Status(status)],
        }));
    }

    pub(super) fn effort_move_task(&mut self) {
        let Some(task) = self.focused_task() else {
            self.note = Some("select a task first".into());
            return;
        };
        self.open_move_effort_picker(task);
    }

    pub(super) fn effort_start_lead(&mut self, brief: Option<String>) {
        let Some(id) = self.selected_effort() else {
            self.note = Some("no effort selected".into());
            return;
        };
        if id == UNSORTED_EFFORT {
            self.note = Some("Unsorted cannot have an effort lead".into());
            return;
        }
        if self
            .snapshot()
            .efforts
            .iter()
            .find(|e| e.id == id)
            .is_some_and(|e| e.status == EffortStatus::Closed)
        {
            self.note = Some("cannot start an effort lead on a closed effort".into());
            return;
        }
        self.outbox
            .push(Command::Agent(AgentCommand::StartEffortLead {
                effort: id,
                brief,
            }));
    }

    pub(super) fn effort_focus(&mut self, arg: &str) {
        if arg.is_empty() {
            match self.selected_effort() {
                Some(id) => self.set_focused_effort(id),
                None => self.note = Some("no effort to focus".into()),
            }
            return;
        }
        let slug = effort_name(arg);
        let found = self
            .snap
            .efforts
            .iter()
            .find(|e| e.name == arg || (!slug.is_empty() && e.name == slug))
            .map(|e| e.id);
        match found {
            Some(id) => self.set_focused_effort(id),
            None => self.note = Some(format!("no effort named {arg}")),
        }
    }

    /// `:research kind <decision|question>` sets what the task in focus (or selected) is for;
    /// a decision is held to the decision template when its report is written.
    fn research_kind(&mut self, kind: Option<dovetail_api::research::ResearchKind>) {
        match (kind, self.focused_task()) {
            (Some(kind), Some(task)) => {
                self.outbox
                    .push(Command::Research(ResearchCommand::SetKind { task, kind }));
                self.note = Some(format!("#{} is research for a {}", task.0, kind.as_str()));
            }
            (None, _) => self.note = Some("usage: :research kind <decision|question>".into()),
            (_, None) => self.note = Some("select or open a task first".into()),
        }
    }

    /// `:round <task> <brief>` opens a research round (queued behind the open one);
    /// `:round close` closes the open one; `:round drop <task> [n]` drops a queued one.
    fn round(&mut self, arg: &str) {
        const USAGE: &str =
            "usage: :round <task> <brief>, :round close, or :round drop <task> [round]";
        match command::parse_round(arg) {
            Some(RoundArg::Drop { task, round }) => self.drop_round(task, round),
            Some(RoundArg::Close) => {
                let open = self
                    .snap
                    .research
                    .iter()
                    .find(|r| r.open_round().is_some())
                    .map(|r| r.task);
                match open {
                    Some(task) => {
                        self.outbox
                            .push(Command::Research(ResearchCommand::CloseRound { task }));
                        self.note = Some(format!("closing the research round on #{}", task.0));
                    }
                    None => self.note = Some("no research round is open".into()),
                }
            }
            Some(RoundArg::Start { task, brief }) => {
                let busy = self.snap.research.iter().any(|r| r.open_round().is_some());
                self.outbox
                    .push(Command::Research(ResearchCommand::StartRound {
                        task,
                        brief,
                    }));
                self.note = Some(if busy {
                    format!(
                        "research round on #{} queued behind the open round; it opens when that \
                         closes",
                        task.0
                    )
                } else {
                    format!(
                        "research round on #{}: the coordinator's subagents are filed as findings",
                        task.0
                    )
                });
            }
            None => self.note = Some(USAGE.into()),
        }
    }

    fn drop_round(&mut self, task: dovetail_api::tracking::task::TaskId, round: Option<u32>) {
        let queued = self
            .snap
            .research
            .iter()
            .find(|r| r.task == task)
            .is_some_and(|r| r.queued_rounds().any(|q| round.is_none_or(|n| q.n == n)));
        if queued {
            self.outbox
                .push(Command::Research(ResearchCommand::DropRound {
                    task,
                    round,
                }));
            self.note = Some(format!("dropping the queued round on #{}", task.0));
        } else {
            self.note = Some(format!("task #{} has no such queued round", task.0));
        }
    }

    /// "Interrupting rebase stops slice-4's turn and its 2 other subagents."
    fn interrupt_prompt(&self, sub: &AgentId, session: &AgentId) -> String {
        let name = |id: &AgentId| {
            self.snap
                .agents
                .iter()
                .find(|a| &a.id == id)
                .map_or_else(|| id.0.clone(), |a| a.name.clone())
        };
        let others = self
            .snap
            .agents
            .iter()
            .filter(|a| {
                a.parent.as_ref() == Some(session)
                    && &a.id != sub
                    && a.status == dovetail_api::agents::agent::AgentStatus::Working
            })
            .count();
        let rest = match others {
            0 => String::new(),
            1 => " and its 1 other running subagent".into(),
            n => format!(" and its {n} other running subagents"),
        };
        format!(
            "Interrupting {} stops {}'s turn{rest}. Go ahead?",
            name(sub),
            name(session)
        )
    }

    pub(super) fn cycle_permission_mode(&mut self) {
        let Some((session, redirected)) = self.focused_agent().and_then(|id| self.session_of(&id))
        else {
            self.note = Some("no agent to change".into());
            return;
        };
        let Some(agent) = self.snap.agents.iter().find(|a| a.id == session) else {
            return;
        };
        if matches!(agent.kind, AgentKind::SideChat | AgentKind::Tangent) {
            let what = if agent.kind == AgentKind::Tangent {
                "a tangent"
            } else {
                "a side chat"
            };
            self.note = Some(format!(
                "{} is {what}: it stays read-only, so its mode does not change",
                agent.name
            ));
            return;
        }
        let next = next_mode(agent.permission_mode);
        let mut note = format!("{}: permission mode → {}", agent.name, mode_name(next));
        if redirected {
            note.push_str(" (subagents share their session's)");
        }
        self.note = Some(note);
        self.outbox
            .push(Command::Agent(AgentCommand::CyclePermissionMode {
                agent: session,
            }));
    }

    /// `<leader>st`: lends the terminal to native `claude` on the focused session (a
    /// subagent's: its session's). Asks first when a turn runs, as it is cut off.
    pub(super) fn take_over(&mut self) {
        let Some((session, redirected)) = self.focused_agent().and_then(|id| self.session_of(&id))
        else {
            self.note = Some("no session to take over".into());
            return;
        };
        let Some(agent) = self.snap.agents.iter().find(|a| a.id == session) else {
            return;
        };
        let name = agent.name.clone();
        if agent.lock == SessionLock::TakenOver {
            self.note = Some(format!("{name} is already taken over in a native terminal"));
            return;
        }
        if agent.status == AgentStatus::SettingUp {
            self.note = Some(format!("{name} is still setting up"));
            return;
        }
        let command = Command::App(AppCommand::TakeOver { agent: session });
        if agent.status == AgentStatus::Working {
            let whose = if redirected {
                format!("{name} (the session this subagent runs in)")
            } else {
                name
            };
            self.confirm = Some(Confirm {
                prompt: format!("{whose} is mid-turn. Take it over anyway? The turn is cut off."),
                then: Then::Handoff(command),
                otherwise: None,
            });
            return;
        }
        self.pending.handoff = Some(command);
    }
}
