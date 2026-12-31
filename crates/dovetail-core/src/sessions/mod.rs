//! Sessions: launching and resuming them, sending to them, and turning their stream into the
//! API's events (plan §4's table). Each session runs through its [`DriverKind`] entry in
//! [`crate::Drivers`] (`ClaudeDriver` or `AgyDriver`), while the stream rules of digest §3
//! remain law here:
//!
//! - a subagent's events carry `parent_tool_use_id` and are routed by it to its tree node
//!   ([`subagent`]), never into the parent's conversation;
//! - a `result` ends a turn, not the session: a finished-turn item is raised only when no
//!   background tasks remain;
//! - permission requests become inbox items at once and are answered in any order;
//! - session ids and transcript paths are recorded by Dovetail itself (Claude Code confirms the
//!   id Dovetail picked on each per-turn `Init`; `agy` picks its own conversation id on its single
//!   open-time `Init`, which `on_init` stores without marking a turn running).

pub mod carry;
pub(crate) mod context;
pub mod drivers;
pub mod error;
pub(crate) mod foreground;
pub(crate) mod greeter;
pub mod launch;
pub mod memory;
pub(crate) mod model;
pub(crate) mod oom;
pub(crate) mod restore;
pub mod state;
pub(crate) mod subagent;
pub mod takeover;
pub(crate) mod turn_share;

pub use error::SessionError;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use dovetail_api::Event;
use dovetail_api::activity::{
    ActivityKind,
    inbox::InboxKind,
    status::{LOGIN_WARNING, Warning, WarningId},
};
use dovetail_api::agents::{
    agent::{AgentEvent, AgentId, AgentKind, AgentStatus, RunningTool},
    conversation::{Attachment, EntryKind, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS},
    mcp::{McpCommand, McpEvent},
    model::DriverKind,
};
use dovetail_api::tracking::task::TaskId;
use dovetail_driver::{
    ContentBlock, DriverEvent, ExitInfo, ImageInput, InitInfo, PeerMessage, Session, TaskPhase,
    TurnResult, UserInput,
};
use dovetail_tools::Role;

use crate::activity::usage::DEFAULT_ACCOUNT;
use crate::engine::screens::ScreenId;
use crate::engine::{COORDINATOR, Core, Input};
use crate::recipe::Recipe;
use crate::storage::ProblemKind;
use dovetail_api::agent::HOME_AGENT;
use state::{Streaming, Turn};

/// State owned by the sessions infrastructure: live processes, takeover, caps, OOM, and context
/// windows.
pub(crate) struct SessionState {
    /// The prefix of every session name this process launches (ADR 0022): the project key at
    /// start. It stays when an unregistered project is added, so sessions launched as
    /// `new-<pid>.<name>` keep being found and stripped until the next start.
    pub(crate) session_prefix: String,
    pub(crate) live: HashMap<AgentId, Live>,
    pub(crate) generation: u64,
    /// A take-over this app runs: the terminal is lent to native `claude` (M14, `takeover`).
    pub(crate) takeover: Option<takeover::Active>,
    /// Dovetail's notes for sessions taken over, sent once headless is back.
    pub(crate) held_for_takeover: HashMap<AgentId, Vec<String>>,
    /// Context windows by model id, as `result`s report them (decision #22, `context`).
    pub(crate) context_windows: BTreeMap<String, u64>,
    /// The Claude home (profile) this project's sessions run under, or why it cannot be used.
    pub(crate) claude: Result<crate::profile::ClaudeHome, crate::profile::ProfileError>,
    /// Whether sessions run under capped scopes (M13, `memory`).
    pub(crate) scopes: memory::Scopes,
    /// OOM kills: the `memory.events` watcher and automatic restarts (M13b, `oom`).
    pub(crate) oom: oom::Oom,
}

impl SessionState {
    pub(crate) fn new(
        session_prefix: String,
        claude: Result<crate::profile::ClaudeHome, crate::profile::ProfileError>,
    ) -> Self {
        Self {
            session_prefix,
            live: HashMap::new(),
            generation: 0,
            takeover: None,
            held_for_takeover: HashMap::new(),
            context_windows: BTreeMap::new(),
            claude,
            scopes: memory::Scopes::Off,
            oom: Default::default(),
        }
    }
}

impl Core {
    pub(crate) fn handle_mcp_command(&mut self, command: McpCommand) {
        match command {
            McpCommand::Request { agent, request } => self.mcp_request(&agent, request),
        }
    }

    /// The name a session is given in Claude Code (`--name`), which its own messaging finds
    /// sessions by across the whole machine: `<project>.<agent name>`, so two open projects
    /// never share one (ADR 0022). The prefix is fixed for this process
    /// ([`SessionState::session_prefix`]).
    pub(crate) fn session_name(&self, agent_name: &str) -> String {
        format!("{}.{agent_name}", self.sessions.session_prefix)
    }

    /// An agent's own name, from a session name as the stream gives it back: without this
    /// project's prefix. A name with no prefix (a session started before ADR 0022, or a
    /// subagent) is returned as it is.
    pub(crate) fn bare_name<'a>(&self, session_name: &'a str) -> &'a str {
        session_name
            .strip_prefix(self.sessions.session_prefix.as_str())
            .and_then(|rest| rest.strip_prefix('.'))
            .unwrap_or(session_name)
    }

    /// `dovetail-<project>-coordinator`, `dovetail-<project>-task-<id>` (A12), or
    /// `dovetail-<project>-slice-<name>` for a slice without a task.
    pub(crate) fn task_list_id(&self, task: Option<TaskId>, name: &str) -> String {
        let prefix = task_list_prefix(self.tracking.project.key());
        let id = match task {
            Some(t) => format!("{prefix}task-{}", t.0),
            None if name == COORDINATOR => format!("{prefix}coordinator"),
            None => format!("{prefix}slice-{name}"),
        };
        task_list_safe(&id)
    }

    /// Memory is read from the process table (decision #47): the probe found caps unavailable, or
    /// the system has no scopes, so sessions have none to read.
    fn table_fallback(&self) -> bool {
        matches!(
            self.sessions.scopes,
            memory::Scopes::Unavailable(_) | memory::Scopes::Sampled
        )
    }

    /// Whether a running session's memory can be read: from its scope, or from the
    /// process table.
    pub(crate) fn sampled(&self) -> bool {
        let fallback = self.table_fallback();
        self.sessions
            .live
            .values()
            .any(|l| l.cgroup.is_some() || (fallback && l.pid.is_some()))
    }

    /// Reads each session's memory, from its scope or (uncapped) from the process table, and
    /// tells the UI about figures that changed as shown (see [`memory::shown_mb`]). Capped scopes'
    /// OOM counts are read too, in case the watcher missed a change. Where the system has no
    /// scopes, this is also what holds sessions to their caps ([`memory::enforce`]).
    pub(crate) fn sample_memory(&mut self) {
        self.next_sample = tokio::time::Instant::now() + memory::SAMPLE_INTERVAL;
        self.look_at_recipe();
        let fallback = self.table_fallback();
        let processes = if fallback && self.sessions.live.values().any(|l| l.pid.is_some()) {
            dovetail_platform::proc::table().unwrap_or_else(|e| {
                tracing::warn!("reading sessions' memory: {e}");
                Vec::new()
            })
        } else {
            Vec::new()
        };
        let mut readings = Vec::new();
        let mut ooms = Vec::new();
        for (id, live) in &self.sessions.live {
            if let Some(cgroup) = live.cgroup.as_deref() {
                readings.push((id.clone(), memory::read_current(cgroup)));
                if let Some(count) = memory::read_oom_kills(cgroup) {
                    ooms.push((id.clone(), count));
                }
            } else if let Some(pid) = live.pid.filter(|_| fallback) {
                readings.push((id.clone(), memory::tree_bytes(pid, &processes)));
                let cap = memory::cap_bytes(self.cap_gb(id));
                if self.sessions.scopes == memory::Scopes::Sampled
                    && memory::enforce(pid, &processes, cap).is_some()
                {
                    ooms.push((id.clone(), live.oom_kills + 1));
                }
            }
        }
        for (id, bytes) in readings {
            self.set_memory(&id, bytes.map(memory::shown_mb));
            self.watch_oom(&id);
        }
        for (id, count) in ooms {
            self.oom_count(&id, count);
        }
        self.refresh_totals();
    }

    /// Sets an agent's shown memory. Memory is not stored, so only the UI hears of it.
    pub(crate) fn set_memory(&mut self, id: &AgentId, mb: Option<u32>) {
        let Some(row) = self.agents.rows.get_mut(id) else {
            return;
        };
        if row.agent.memory_mb == mb {
            return;
        }
        row.agent.memory_mb = mb;
        let agent = row.agent.clone();
        self.emit(Event::Agent(AgentEvent::Upserted(agent)));
    }
}

/// The role prompt a tangent reads (`config/roles/tangent.md`, ADR 0017).
pub(crate) const TANGENT_PROMPT: &str = "tangent";

/// The agent id of the subagent that `parent`'s tool use `tool_use_id` launched: the
/// `parent_tool_use_id` its events carry. Its tree node ([`subagent`]) and its to-do items
/// share it.
pub fn subagent_id(parent: &AgentId, tool_use_id: &str) -> AgentId {
    AgentId(format!("{}:{tool_use_id}", parent.0))
}

/// A `SendMessage` call waiting for its result, which carries the `msg_id` (spike S2).
pub(crate) struct PendingSend {
    /// The recipient's name, as the sender wrote it.
    pub(crate) to: String,
    /// The message.
    pub(crate) text: String,
}

/// A running session process and what Dovetail tracks about it.
pub(crate) struct Live {
    pub(crate) session: Box<dyn Session>,
    /// Tells this process's events from an earlier one's.
    pub(crate) generation: u64,
    pub(crate) turn: Turn,
    /// The totals this process has reported, for a Claude Code that does not say what each turn
    /// used. They carry on from before a resume, so they are not this process's own.
    pub(crate) totals: turn_share::Totals,
    /// The account it runs under, as usage is saved: the profile's name, or `default`.
    pub(crate) account: String,
    /// Dovetail asked it to stop, so its exit is no error.
    pub(crate) stopping: bool,
    /// A slice waiting for its worktree hook; its brief is sent when the hook succeeds.
    pub(crate) setting_up: bool,
    /// The first prompt, held until setup succeeds.
    pub(crate) brief: Option<String>,
    /// The model and effort the session was launched with (the row's `model_choice`), until
    /// Claude Code's start-up read confirms them or reports what it applied instead (task #42).
    pub(crate) launch_choice: Option<crate::storage::ModelChoice>,
    /// The first `system/init` has arrived.
    pub(crate) inited: bool,
    /// Pending `SendMessage` calls, by tool use id.
    pub(crate) sends: HashMap<String, PendingSend>,
    /// Archive the slice once the process has exited; `Some(true)` if the user already
    /// confirmed losing unsaved work.
    pub(crate) close_after: Option<bool>,
    /// Dropped to stop the setup watcher.
    pub(crate) setup_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    /// Subagent task ids to the tool use that launched them (`task_updated` has only the id).
    pub(crate) subagent_tasks: HashMap<String, String>,
    /// Subagent tool use ids to Claude Code's agent id, which names its worktree `agent-<id>`.
    pub(crate) subagent_keys: HashMap<String, String>,
    /// The cgroup of the session's capped scope (`None`: it runs uncapped). Its `memory.current`
    /// is the session's memory, and its `memory.events` counts OOM kills (M13).
    pub(crate) cgroup: Option<PathBuf>,
    /// The session process; when it runs uncapped, its memory is read from the process
    /// table.
    pub(crate) pid: Option<u32>,
    /// The scope's `oom_kill` count as last seen (a new scope starts at 0), or the kills
    /// [`memory::enforce`] made.
    pub(crate) oom_kills: u64,
    /// When a rise in `oom_kills` was seen that has no verdict yet (`oom`).
    pub(crate) oom_seen: Option<std::time::Instant>,
    /// The scope's `memory.events` is watched.
    pub(crate) oom_watched: bool,
    /// Tokens the context held after the latest main-thread API call (decision #22).
    pub(crate) context_tokens: Option<u64>,
    /// A model switch sent and not yet confirmed or refused (task #39).
    pub(crate) switching: Option<model::PendingSwitch>,
    /// MCP menu requests not answered yet, with the screen each came from.
    pub(crate) mcp_askers: Vec<(dovetail_api::mcp::McpRequest, Option<ScreenId>)>,
    /// The latest switch sent; only answers to it count (task #39).
    pub(crate) last_switch: Option<dovetail_driver::SwitchId>,
}

impl Core {
    /// The tools an agent gets.
    pub(crate) fn role_of(&self, id: &AgentId) -> Option<Role> {
        self.agents.rows.get(id).map(|r| match r.agent.kind {
            AgentKind::Coordinator => Role::Coordinator,
            AgentKind::EffortLead => Role::EffortLead,
            // A tangent is read-only like a side chat, with the same tools (ADR 0017).
            AgentKind::SideChat | AgentKind::Tangent => Role::SideChat,
            AgentKind::Ask => Role::Ask,
            AgentKind::Home => Role::Home,
            AgentKind::Area => Role::Area,
            AgentKind::Reviewer => Role::Reviewer,
            AgentKind::Ideate => Role::Ideate,
            _ => Role::Slice,
        })
    }

    /// The Claude home (profile) for agent `id`: `[home].profile` for Home, else the project's.
    pub(crate) fn claude_home_for(
        &self,
        id: &AgentId,
    ) -> Result<crate::profile::ClaudeHome, crate::profile::ProfileError> {
        if id.0 == HOME_AGENT {
            self.config.claude_home(self.config.home.profile.as_deref())
        } else {
            self.sessions.claude.clone()
        }
    }

    /// Keeps the warning for Claude Code not being logged in, one per Claude home: raised when a
    /// session says it could not log in, cleared by the first answer a session of that home gets.
    fn on_login(&mut self, agent: &AgentId, works: bool) {
        // Every answer comes through here: nothing to look up while there is nothing to clear.
        if works && !self.activity.warnings.iter().any(Warning::is_login) {
            return;
        }
        if self
            .agents
            .rows
            .get(agent)
            .is_none_or(|r| r.agent.driver != DriverKind::Claude)
        {
            return;
        }
        let Ok(home) = self.claude_home_for(agent) else {
            return;
        };
        let id = match &home.name {
            Some(profile) => format!("{LOGIN_WARNING}:{profile}"),
            None => LOGIN_WARNING.to_owned(),
        };
        if works {
            self.clear_warning(&id);
            return;
        }
        let text = match &home.name {
            Some(profile) => format!(
                "Claude Code is not logged in for profile {profile}. In a terminal, run \
                 `dovetail login {profile}`, type /login, then send your message again."
            ),
            None => "Claude Code is not logged in. In a terminal, run `claude`, type /login, \
                     then send your message again."
                .to_owned(),
        };
        self.set_warning(Warning {
            id: WarningId(id),
            text,
        });
    }

    /// The agent a session calls `name`: its session name (`--name`, see
    /// [`Core::session_name`]) or its bare name.
    pub(crate) fn agent_by_name(&self, name: &str) -> AgentId {
        let name = self.bare_name(name);
        self.agents
            .rows
            .values()
            .find(|r| r.agent.name == name)
            .map_or_else(|| AgentId(name.to_owned()), |r| r.agent.id.clone())
    }

    /// The launch spec of agent `id`'s session in `cwd`: settings, MCP config, role prompt,
    /// tools, recipe and profile environment, and its capped scope. Headless starts and native
    /// take-over (M14) both use it, so native gets exactly what headless gets.
    pub(crate) fn session_spec(
        &mut self,
        id: &AgentId,
        cwd: PathBuf,
        worktree: Option<String>,
        session_id: String,
        resume: bool,
    ) -> Result<dovetail_driver::SessionSpec, SessionError> {
        let role = self
            .role_of(id)
            .ok_or_else(|| SessionError::NoAgent(id.0.clone()))?;
        let row = self
            .agents
            .rows
            .get(id)
            .ok_or_else(|| SessionError::NoAgent(id.0.clone()))?;
        let driver = row.agent.driver;
        let is_home = row.agent.kind == AgentKind::Home;
        let claude_config_dir = if driver == DriverKind::Claude {
            let home = self.claude_home_for(id)?;
            home.explicit.then_some(home.dir)
        } else {
            None
        };
        let recipe = if is_home {
            Recipe::default()
        } else {
            Recipe::load(&self.paths.recipe(self.tracking.project.key())).unwrap_or_default()
        };
        let repo = row
            .agent
            .kind
            .works_in_repo()
            .then(|| self.repo_of(id))
            .flatten();
        let recipe = match &repo {
            Some(repo) => recipe.for_repo(&repo.name),
            None => recipe,
        };
        let place = if row.agent.kind.works_in_repo() {
            self.session_cwd(&row.agent)
        } else {
            cwd.clone()
        };
        let mut env = if row.agent.kind.works_in_repo() {
            let mut env: Vec<(String, String)> = recipe.env_for(&place).into_iter().collect();
            // The worktree hook applies the same repo's overrides.
            if let Some(repo) = repo {
                env.push((dovetail_tools::env::REPO.into(), repo.name));
            }
            env
        } else {
            Vec::new()
        };
        let extra_system_prompt = if is_home {
            self.options.launch_cwd.as_ref().map(|launch_cwd| {
                env.push((
                    dovetail_tools::env::LAUNCH_CWD.into(),
                    launch_cwd.to_string_lossy().into_owned(),
                ));
                format!(
                    "Launch working directory ($PWD): {}\n",
                    launch_cwd.display()
                )
            })
        } else if role == Role::Coordinator {
            let shape = crate::agents::area::shape(self.prompts());
            let ideas = self.about_ideas();
            Some(
                [shape]
                    .into_iter()
                    .chain(ideas)
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            )
        } else if role == Role::Ideate {
            let ideate = crate::agents::area::ideate(self.prompts());
            let about = self.about_idea(id);
            Some(
                [ideate]
                    .into_iter()
                    .chain(about)
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            )
        } else {
            self.about_area(id)
        };
        let portable =
            crate::portable::resolve_portable(role, &self.config, &recipe, &self.paths, &place);
        // DontAsk read-only roles (SideChat / Ask / Reviewer / Ideate) deny user MCP tool calls anyway.
        let mcps = if matches!(
            role,
            Role::SideChat | Role::Ask | Role::Reviewer | Role::Ideate
        ) {
            Vec::new()
        } else {
            portable.mcps
        };
        let (skills, mut warnings) = (portable.skills, portable.warnings);
        // A session in the coordinator's folder sees every repo not equal to or inside it (ADR 0031).
        let add_dirs = if !is_home && cwd == self.tracking.project.coordinator_folder(&self.paths) {
            self.tracking.project.attached(&self.paths)
        } else {
            Vec::new()
        };
        let (model, effort) = self.launch_model(row);
        let launch = launch::Launch {
            project_key: self.tracking.project.key().to_owned(),
            agent_id: id.0.clone(),
            name: self.session_name(&row.agent.name),
            role,
            prompt: (row.agent.kind == AgentKind::Tangent).then_some(TANGENT_PROMPT),
            suites: self.config.suites.for_role(role).to_vec(),
            session_id,
            resume,
            cwd,
            worktree,
            add_dirs,
            mode: state::to_cli(row.agent.permission_mode),
            task_list_id: row
                .task_list_id
                .clone()
                .unwrap_or_else(|| self.task_list_id(row.agent.task, &row.agent.name)),
            socket: self.mcp.socket.clone(),
            exe: self.options.exe.clone(),
            model,
            effort,
            env,
            claude_config_dir,
            mcps,
            skills,
            extra_system_prompt,
            rules: self.notes_rules(id),
        };
        let (mut spec, launch_warnings) =
            launch::spec(&self.paths, &launch, driver).map_err(SessionError::LaunchFiles)?;
        warnings.extend(launch_warnings);
        let unit = crate::memory::unit_name(self.tracking.project.key(), &id.0);
        spec.systemd_scope = self
            .sessions
            .scopes
            .scope(&unit, crate::memory::cap_bytes(self.cap_gb(id)));
        for warning in warnings {
            self.notice(id, warning);
        }
        Ok(spec)
    }

    /// Whether agent `id`'s recorded transcript was filed under another working folder than
    /// `cwd` (or its canonical form, which Claude Code may report instead), so it cannot be
    /// resumed from `cwd`. `false` when nothing is recorded.
    pub(crate) fn filed_elsewhere(&self, id: &AgentId, cwd: &std::path::Path) -> bool {
        let Some(row) = self.agents.rows.get(id) else {
            return false;
        };
        if row.agent.driver != DriverKind::Claude {
            return false;
        }
        let (Some(recorded), Some(session)) = (&row.transcript_path, &row.session_id) else {
            return false;
        };
        let home = row
            .claude_home
            .clone()
            .unwrap_or_else(crate::profile::default_dir);
        let folder = |cwd: &std::path::Path| {
            launch::transcript_path(&home, cwd, session)
                .parent()
                .map(std::path::Path::to_path_buf)
        };
        let here = recorded.parent().map(std::path::Path::to_path_buf);
        let canonical = cwd.canonicalize().ok();
        here != folder(cwd) && canonical.as_deref().is_none_or(|c| here != folder(c))
    }

    /// A session whose folder moved while it ran (a repo move keeps idle agents running, ADR
    /// 0033): before it starts again, its transcript moves from the old folder's Claude Code
    /// project folder to the one for `cwd`, so it resumes there. Only that session's files move
    /// ([`carry::carry_session`]); other sessions of the old folder may still be running. Only
    /// under the Claude home `home` it was recorded with; never for the coordinator's folder,
    /// whose transcript filed elsewhere means a fresh start (ADR 0021). A failure is a notice,
    /// and the start goes on.
    pub(crate) fn carry_on_start(
        &mut self,
        id: &AgentId,
        cwd: &std::path::Path,
        home: &std::path::Path,
    ) {
        if !self.filed_elsewhere(id, cwd) {
            return;
        }
        let Some(row) = self.agents.rows.get(id) else {
            return;
        };
        let recorded = row
            .claude_home
            .clone()
            .unwrap_or_else(crate::profile::default_dir);
        let (Some(transcript), Some(session)) = (&row.transcript_path, &row.session_id) else {
            return;
        };
        if !crate::profile::same_dir(&recorded, home) || !transcript.exists() {
            return;
        }
        let (Some(from), Some(to)) = (
            transcript.parent(),
            launch::transcript_path(home, cwd, session)
                .parent()
                .map(std::path::Path::to_path_buf),
        ) else {
            return;
        };
        let report = match carry::carry_session(from, &to, session) {
            Ok(report) => report,
            Err(e) => {
                return self.notice(
                    id,
                    format!(
                        "Could not move this session's Claude Code files to its new folder: {e}"
                    ),
                );
            }
        };
        let ids: Vec<AgentId> = self.agents.rows.keys().cloned().collect();
        for other in ids {
            self.update_agent(&other, |row| {
                if let Some(new) = row
                    .transcript_path
                    .as_deref()
                    .and_then(|t| report.carried(t))
                {
                    row.transcript_path = Some(new);
                }
            });
        }
    }

    /// What to start for `id` on `driver`: its row, the session id, and whether the session
    /// resumes. Claude Code sessions start fresh when their transcript is filed elsewhere or
    /// recorded under another profile; other drivers keep their id and resume when a transcript
    /// exists.
    fn resume_plan(
        &mut self,
        driver: DriverKind,
        id: &AgentId,
        cwd: &std::path::Path,
    ) -> Result<(crate::storage::AgentRow, String, bool), SessionError> {
        if driver == DriverKind::Claude {
            let home = self.claude_home_for(id)?;
            // Only sessions in the coordinator's folder moved (ADR 0021); a slice's never does,
            // and is never started fresh on a guess about its path.
            let coordinator_folder = cwd == self.tracking.project.coordinator_folder(&self.paths);
            if !coordinator_folder {
                self.carry_on_start(id, cwd, &home.dir);
            }
            let elsewhere = coordinator_folder && self.filed_elsewhere(id, cwd);
            let Some(row) = self.agents.rows.get_mut(id) else {
                return Err(SessionError::NoAgent(id.0.clone()));
            };
            // A session is resumed only under the Claude home it was recorded with: its transcript
            // lives there, and another account must not take it over (ADR 0009). Recorded under
            // another profile, it starts fresh.
            let recorded = row
                .claude_home
                .clone()
                .unwrap_or_else(crate::profile::default_dir);
            let moved =
                row.transcript_path.is_some() && !crate::profile::same_dir(&recorded, &home.dir);
            // Claude Code files a transcript by working folder and resumes it only from there: a
            // session recorded in another folder (a coordinator from before ADR 0021) starts fresh.
            let elsewhere = elsewhere && !moved;
            if moved || elsewhere {
                row.session_id = Some(uuid::Uuid::new_v4().to_string());
                row.transcript_path = None;
            }
            row.claude_home = Some(home.dir.clone());
            let session_id = row
                .session_id
                .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                .clone();
            let resume = row.transcript_path.is_some();
            let row = row.clone();
            if elsewhere {
                self.notice(
                    id,
                    format!(
                        "Started a fresh session in {}: the last one ran in another folder, and \
                         Claude Code resumes a session only from its own folder",
                        cwd.display()
                    ),
                );
            }
            if moved {
                self.notice(
                    id,
                    format!(
                        "Started a fresh session under Claude profile {}: the last one was \
                         recorded under another profile and is not resumed",
                        home.label()
                    ),
                );
            }
            Ok((row, session_id, resume))
        } else {
            let Some(row) = self.agents.rows.get_mut(id) else {
                return Err(SessionError::NoAgent(id.0.clone()));
            };
            let session_id = row
                .session_id
                .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                .clone();
            let resume = row.transcript_path.is_some();
            Ok((row.clone(), session_id, resume))
        }
    }

    /// Starts (or resumes, if it has run before) the session of agent `id` in `cwd`. Every
    /// headless start comes through here, so a session taken over (M14) never starts, and a
    /// start that fails is recorded once.
    pub(crate) fn launch(
        &mut self,
        id: &AgentId,
        cwd: PathBuf,
        worktree: Option<String>,
    ) -> Result<(), SessionError> {
        self.check_lock(id)?;
        if id.0 == HOME_AGENT {
            self.take_greeter()?;
        }
        let started = self.start_process(id, cwd, worktree);
        if started.is_err() {
            self.record_problem(Some(id), ProblemKind::FailedToStart, None);
        }
        started
    }

    fn start_process(
        &mut self,
        id: &AgentId,
        cwd: PathBuf,
        worktree: Option<String>,
    ) -> Result<(), SessionError> {
        let driver = self
            .agents
            .rows
            .get(id)
            .ok_or_else(|| SessionError::NoAgent(id.0.clone()))?
            .agent
            .driver;
        let driver_impl = self
            .options
            .drivers
            .get(driver)
            .cloned()
            .ok_or(SessionError::NoDriver(driver))?;
        // The coordinator's own internal folder exists before its first start (ADR 0021 point 3).
        // A custom working_dir (ADR 0031 §5) must already exist and is never silently recreated.
        let custom = self
            .tracking
            .project
            .registered()
            .filter(|p| p.working_dir.is_some());
        if cwd == self.tracking.project.coordinator_folder(&self.paths) {
            if let Some(project) = custom {
                crate::projects::check_working_dir(project)?;
            } else if let Err(e) = std::fs::create_dir_all(&cwd) {
                tracing::warn!("creating {}: {e}", cwd.display());
            }
        }
        let (row, session_id, resume) = self.resume_plan(driver, id, &cwd)?;
        let spec = self.session_spec(id, cwd, worktree, session_id, resume)?;
        let account = match driver {
            DriverKind::Claude => self.claude_home_for(id)?.label().to_owned(),
            DriverKind::Agy => DEFAULT_ACCOUNT.to_owned(),
        };
        let unit = crate::memory::unit_name(self.tracking.project.key(), &id.0);
        let cgroup = self.sessions.scopes.cgroup(&unit);
        if let Some(cgroup) = &cgroup
            && !self.sessions.live.contains_key(id)
        {
            crate::memory::clear_stale_scope(cgroup, &unit);
        }
        tracing::info!(agent = %id.0, driver = driver.as_str(), resume, capped = cgroup.is_some(), "starting session");
        let mut session = driver_impl
            .start(spec)
            .map_err(|source| SessionError::Driver {
                name: row.agent.name.clone(),
                source,
            })?;
        let mut events = session.take_events();
        let pid = session.pid();
        self.sessions.generation += 1;
        let generation = self.sessions.generation;
        let inputs = self.inputs.clone();
        let agent = id.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let input = Input::Driver {
                    agent: agent.clone(),
                    generation,
                    event,
                };
                if inputs.send(input).is_err() {
                    break;
                }
            }
        });
        self.sessions.live.insert(
            id.clone(),
            Live {
                session,
                generation,
                turn: Turn::default(),
                totals: turn_share::Totals::default(),
                account,
                stopping: false,
                setting_up: false,
                brief: None,
                // Checked against the start-up read, on every start until it has run once.
                launch_choice: row.model_choice.clone(),
                inited: false,
                sends: HashMap::new(),
                close_after: None,
                setup_cancel: None,
                subagent_tasks: HashMap::new(),
                subagent_keys: HashMap::new(),
                cgroup,
                pid,
                oom_kills: 0,
                oom_seen: None,
                oom_watched: false,
                context_tokens: None,
                switching: None,
                mcp_askers: Vec::new(),
                last_switch: None,
            },
        );
        self.save_agent(id);
        if id.0 == COORDINATOR {
            let how = if resume { "resumed" } else { "started" };
            self.activity(
                ActivityKind::Lifecycle,
                Some(id),
                format!("coordinator {how}"),
            );
        }
        self.watch_todos(id);
        // Dovetail's notes held while it was taken over (M14), now that it runs.
        self.send_held(id);
        Ok(())
    }

    /// The memory cap of agent `id`'s session in GB (B8: the coordinator gets the higher cap).
    pub(crate) fn cap_gb(&self, id: &AgentId) -> u32 {
        let coordinator = self
            .agents
            .rows
            .get(id)
            .is_some_and(|r| r.agent.kind == AgentKind::Coordinator);
        if coordinator {
            self.config.memory.coordinator_gb
        } else {
            self.config.memory.slice_gb
        }
    }

    /// Makes sure agent `id` has a running session, resuming it if needed.
    pub(crate) fn ensure_live(&mut self, id: &AgentId) -> Result<(), SessionError> {
        if self.sessions.live.contains_key(id) {
            return Ok(());
        }
        let row = self
            .agents
            .rows
            .get(id)
            .cloned()
            .ok_or_else(|| SessionError::NoAgent(id.0.clone()))?;
        match row.agent.kind {
            AgentKind::Coordinator => {
                let cwd = self.tracking.project.coordinator_folder(&self.paths);
                self.launch(id, cwd, None)?;
                // Signals held while it could not be woken, unless its last turn was cut off:
                // then they wait for the user's next message (decision 1: never continue).
                if !self.agents.notes_wait_for_user {
                    self.deliver_notes();
                }
                Ok(())
            }
            // It works only on its job, and starts fresh for each.
            AgentKind::Area if self.area_may_run(id) => {
                let cwd = self.session_cwd(&row.agent);
                self.launch(id, cwd, None)
            }
            AgentKind::Area => Err(SessionError::AreaOff(row.agent.name)),
            AgentKind::Reviewer => {
                let cwd = self.session_cwd(&row.agent);
                self.launch(id, cwd, None)
            }
            // Its page has what a chat that never got far would have.
            AgentKind::Ideate => {
                let cwd = self.session_cwd(&row.agent);
                if let Err(e) = std::fs::create_dir_all(&cwd) {
                    tracing::warn!("creating {}: {e}", cwd.display());
                }
                self.launch(id, cwd, None)
            }
            AgentKind::Slice | AgentKind::SideChat | AgentKind::Tangent | AgentKind::EffortLead => {
                if row.transcript_path.is_none() {
                    return Err(SessionError::NeverStarted(row.agent.name));
                }
                // Resume where it ran: its worktree, or the shared folder (ADR 0005).
                let cwd = self.session_cwd(&row.agent);
                self.launch(id, cwd, None)
            }
            AgentKind::Home => {
                let cwd = self.paths.home_dir();
                if let Err(e) = std::fs::create_dir_all(&cwd) {
                    tracing::warn!("creating {}: {e}", cwd.display());
                }
                self.launch(id, cwd, None)
            }
            // Only a question starts it, in its task's research folder (`ask`).
            AgentKind::Ask => Err(SessionError::AskNotStarted(row.agent.name)),
            AgentKind::Subagent { .. } => Err(SessionError::Subagent),
        }
    }

    /// Sends text to an agent's session and records `shown` in its conversation. Starts a turn.
    pub(crate) fn send_text(
        &mut self,
        id: &AgentId,
        text: &str,
        shown: EntryKind,
        shown_text: String,
    ) -> Result<(), SessionError> {
        self.send_input(id, UserInput::text(text), shown, shown_text, Vec::new())
    }

    /// Sends a message, with any images, and records `shown` (with `attachments`) in the
    /// agent's conversation. Starts a turn.
    pub(crate) fn send_input(
        &mut self,
        id: &AgentId,
        input: UserInput,
        shown: EntryKind,
        shown_text: String,
        attachments: Vec<Attachment>,
    ) -> Result<(), SessionError> {
        self.send_input_tagged(
            id,
            input,
            shown,
            shown_text,
            attachments,
            crate::engine::EntryTag::ByKind,
        )
    }

    /// [`send_input`](Self::send_input), saying how the shown entry gets its effort tag.
    pub(crate) fn send_input_tagged(
        &mut self,
        id: &AgentId,
        input: UserInput,
        shown: EntryKind,
        shown_text: String,
        attachments: Vec<Attachment>,
        tag: crate::engine::EntryTag,
    ) -> Result<(), SessionError> {
        self.ensure_live(id)?;
        let name = self.name_of(id);
        let Some(live) = self.sessions.live.get_mut(id) else {
            return Err(SessionError::NotRunning(id.0.clone()));
        };
        live.session
            .send(input)
            .map_err(|source| SessionError::Driver { name, source })?;
        live.turn.input_sent(tokio::time::Instant::now());
        self.add_entry_tagged(id, shown, shown_text, attachments, tag);
        self.refresh_status(id);
        self.job_spoken_to(id);
        Ok(())
    }

    /// The user's prompt.
    pub(crate) async fn prompt(
        &mut self,
        id: &AgentId,
        text: String,
        attachments: Vec<Attachment>,
        effort: Option<dovetail_api::tracking::effort::EffortId>,
    ) {
        if self.sessions.live.get(id).is_some_and(|l| l.setting_up) {
            self.fail("this slice is still setting up");
            return;
        }
        // The effort tag for this message and the replies to it.
        if !self.tag_prompt(id, effort) {
            return;
        }
        if self
            .agents
            .rows
            .get(id)
            .is_some_and(|r| r.agent.kind == AgentKind::Ask)
        {
            self.ask(id, text, attachments).await;
            return;
        }
        if self.prompt_area(id, &text, &attachments).await {
            return;
        }
        // It goes through at once. Questions the agent left open stay open (ADR 0007).
        if let Err(message) = self.say(id, text.clone(), text, attachments) {
            self.fail(message);
        }
    }

    /// Sends the user's words to agent `id`: `sent` goes to its session, `shown` into its chat.
    pub(crate) fn say(
        &mut self,
        id: &AgentId,
        sent: String,
        shown: String,
        attachments: Vec<Attachment>,
    ) -> Result<(), SessionError> {
        let (sent, shown, attachments) = match self.hold_for_idea(id, (sent, shown, attachments)) {
            Ok(()) => return Ok(()),
            Err(back) => back,
        };
        if attachments.is_empty() {
            if self.say_later(id, &sent) {
                self.add_entry(id, EntryKind::User, shown);
                return Ok(());
            }
        } else if self.area_lacks_copy(id) {
            return Err(SessionError::NoPicture(self.name_of(id)));
        }
        let images = read_attachments(&attachments)?;
        // A failed session gets another go when the user writes to it.
        self.update_agent(id, |row| {
            if row.agent.status == AgentStatus::Error {
                row.agent.status = AgentStatus::Idle;
            }
        });
        // The user writes to a coordinator whose turn was cut off: the notes held since then go
        // with this message (decision 1 of 2026-11-06).
        if id.0 == COORDINATOR && self.agents.notes_wait_for_user {
            self.agents.notes_wait_for_user = false;
            self.ensure_live(id)?;
            self.deliver_notes();
        }
        let text = match self.agents.pending_shell.get(id) {
            Some(results) if !results.is_empty() => {
                crate::agents::shell::prepend_to_prompt(results, &sent)
            }
            _ => sent,
        };
        let input = UserInput { text, images };
        self.send_input(id, input, EntryKind::User, shown, attachments)?;
        self.agents.pending_shell.remove(id);
        Ok(())
    }

    /// Sends the held coordinator notes to its running session. They leave storage only once
    /// every one was sent.
    pub(crate) fn deliver_notes(&mut self) {
        let id = AgentId(COORDINATOR.into());
        let notes = std::mem::take(&mut self.agents.coordinator_notes);
        if notes.is_empty() {
            return;
        }
        let Some(live) = self.sessions.live.get_mut(&id) else {
            self.agents.coordinator_notes = notes;
            return;
        };
        let mut sent = 0;
        for note in &notes {
            if live.session.send(UserInput::text(note.as_str())).is_err() {
                break;
            }
            live.turn.input_sent(tokio::time::Instant::now());
            sent += 1;
        }
        for note in &notes[..sent] {
            self.add_entry(&id, EntryKind::ToAgent, format!("Dovetail: {note}"));
        }
        if sent == notes.len() {
            self.persist("delivered coordinator notes", self.db.clear_notes());
        } else {
            // Keep them all on record; the next start tries again.
            self.agents.coordinator_notes = notes;
        }
        self.refresh_status(&id);
    }

    /// A message from Dovetail itself (a slice's ready signal, an answer that arrives later),
    /// shown as [`EntryKind::ToAgent`].
    pub(crate) fn send_note(&mut self, id: &AgentId, text: &str) {
        // A session taken over gets it once headless is back (M14).
        if self.locked(id) {
            self.hold_for_takeover(id, text);
            return;
        }
        if let Err(message) =
            self.send_text(id, text, EntryKind::ToAgent, format!("Dovetail: {text}"))
        {
            tracing::warn!(agent = %id.0, "could not send a note: {message}");
        }
    }

    /// Tells the coordinator something at once (ADR 0004's signals: slice ready, setup
    /// failed, start approved or denied). A coordinator that is idle, or not running, starts a
    /// turn for it (decided 2026-11-06).
    ///
    /// Only a coordinator that is running, or idle, is woken. One that crashed is not resumed
    /// for a signal, and nothing is woken while the app quits: the note is held and sent when
    /// its session next starts.
    pub(crate) fn tell_coordinator(&mut self, text: String) {
        let id = AgentId(COORDINATOR.into());
        if self.coordinator_wakeable() {
            self.send_note(&id, &text);
        } else {
            self.hold_for_coordinator(text);
        }
    }

    /// Whether a signal may go to the coordinator's session now, starting a turn if it is idle.
    /// A coordinator taken over (M14) is not woken: the note is held like any other and goes
    /// when headless resumes.
    pub(crate) fn coordinator_wakeable(&self) -> bool {
        let id = AgentId(COORDINATOR.into());
        let wakeable = !self.locked(&id)
            && (self.sessions.live.contains_key(&id)
                || self
                    .agents
                    .rows
                    .get(&id)
                    .is_some_and(|r| r.agent.status == AgentStatus::Idle));
        self.quitting.is_none() && wakeable && !self.agents.notes_wait_for_user
    }

    /// Holds a signal for a coordinator that cannot be woken now; it goes when its session next
    /// starts.
    pub(crate) fn hold_for_coordinator(&mut self, text: String) {
        self.persist("a coordinator note", self.db.add_note(text.clone()));
        self.agents.coordinator_notes.push(text);
    }

    pub(crate) fn interrupt(&mut self, id: &AgentId) {
        let Some(live) = self.sessions.live.get_mut(id) else {
            self.fail(format!("{} is not running", id.0));
            return;
        };
        // Busy is what the tree shows as working: a turn, or background tasks after its result.
        if !live.turn.busy() {
            self.fail(format!("{} is idle: nothing to interrupt", id.0));
            return;
        }
        match live.session.interrupt() {
            Ok(()) => live.turn.interrupting = Some(tokio::time::Instant::now()),
            Err(e) => self.fail(e.to_string()),
        }
    }

    /// `McpCommand::Request`: one request of the MCP menu, sent to `id`'s session (a subagent's parent,
    /// since subagents share it). The answer arrives as `DriverEvent::McpReply`.
    pub(crate) fn mcp_request(
        &mut self,
        id: &AgentId,
        request: dovetail_api::agents::mcp::McpRequest,
    ) {
        let target = match self.agents.rows.get(id) {
            Some(row) => match (&row.agent.kind, &row.agent.parent) {
                (AgentKind::Subagent { .. }, Some(parent)) => parent.clone(),
                _ => id.clone(),
            },
            None => {
                self.fail(format!("no agent {}", id.0));
                return;
            }
        };
        // The menu waits for an answer, so a request that cannot go gets a failure reply too.
        let refused = match self.sessions.live.get_mut(&target) {
            None => Some(format!("{} is not running", target.0)),
            Some(live) => match live.session.mcp(request.clone()) {
                Ok(()) => {
                    live.mcp_askers.push((request.clone(), self.screens.asker));
                    None
                }
                Err(e) => Some(e.to_string()),
            },
        };
        if let Some(why) = refused {
            self.emit(Event::Mcp(McpEvent::Reply {
                agent: target,
                request,
                outcome: dovetail_api::agents::mcp::McpOutcome::Failed(why),
            }));
        }
    }

    /// Puts a session in `to`, or in its next mode (`<leader>sm`), switched on the live process with no restart. A session not
    /// running starts in it next time.
    pub(crate) fn change_mode(
        &mut self,
        id: &AgentId,
        to: Option<dovetail_api::agents::agent::PermissionMode>,
    ) {
        let Some(row) = self.agents.rows.get(id) else {
            self.fail(format!("no agent {}", id.0));
            return;
        };
        // Subagents share their parent's session (B20).
        let target = match (&row.agent.kind, &row.agent.parent) {
            (AgentKind::Subagent { .. }, Some(parent)) => parent.clone(),
            _ => id.clone(),
        };
        let Some(target_row) = self.agents.rows.get(&target) else {
            return;
        };
        // A side chat always runs in `dontAsk` with its read-only allow-list; auto mode would
        // let the classifier approve other commands.
        if matches!(
            target_row.agent.kind,
            AgentKind::SideChat
                | AgentKind::Ask
                | AgentKind::Tangent
                | AgentKind::Home
                | AgentKind::Reviewer
                | AgentKind::Ideate
        ) {
            self.fail(format!(
                "{} is read-only, so its mode does not change",
                target_row.agent.name
            ));
            return;
        }
        let current = target_row.agent.permission_mode;
        let next = to.unwrap_or_else(|| state::next_mode(current));
        if next == current {
            return;
        }
        if let Some(live) = self.sessions.live.get(&target)
            && let Err(e) = live.session.set_permission_mode(state::to_cli(next))
        {
            self.fail(e.to_string());
            return;
        }
        // The badge follows at once; `system/status` confirms it.
        self.update_agent(&target, |row| row.agent.permission_mode = next);
    }

    /// One event from a session.
    pub(crate) async fn on_driver(&mut self, agent: AgentId, generation: u64, event: DriverEvent) {
        match self.sessions.live.get_mut(&agent) {
            Some(live) if live.generation == generation => {
                live.turn.heard(tokio::time::Instant::now());
            }
            _ => return, // an earlier process of this agent
        }
        // Research capture watches every origin and sends nothing to any session (R1).
        self.research_event(&agent, &event).await;
        // To-do items are attributed from any origin, foreground subagents included.
        self.track_todos(&agent, &event);
        // Rule 1: a subagent's events are its own: routed to its node, never into the parent's
        // conversation.
        if let Some(origin) = event.origin().filter(|o| !o.is_main()).cloned() {
            self.on_subagent_event(&agent, &origin, &event);
            return;
        }
        log_stream_event(&agent, &event);
        // A line of the session's own turn: it takes up any input waiting, and shows a turn
        // given up on still runs (task #62).
        if matches!(
            event,
            DriverEvent::Init(_)
                | DriverEvent::UserMessage {
                    is_replay: true,
                    message_origin: None,
                    ..
                }
                | DriverEvent::TextDelta { .. }
                | DriverEvent::Assistant(_)
                | DriverEvent::ToolResult(_)
        ) {
            let mut revived = false;
            if let Some(live) = self.sessions.live.get_mut(&agent) {
                revived = live.turn.active();
            }
            if revived {
                self.refresh_status(&agent);
            }
        }
        match event {
            DriverEvent::Init(init) => self.on_init(&agent, init),
            DriverEvent::LoginFailed => self.on_login(&agent, false),
            DriverEvent::Commands(list) => {
                let commands: Vec<_> = list
                    .into_iter()
                    .map(|c| dovetail_api::agents::agent::SlashCommand {
                        name: c.name,
                        description: c.description,
                        argument_hint: c.argument_hint,
                    })
                    .collect();
                if self.agents.commands.get(&agent) != Some(&commands) {
                    self.agents.commands.insert(agent.clone(), commands.clone());
                    self.emit(dovetail_api::Event::Agent(AgentEvent::CommandsChanged {
                        agent,
                        commands,
                    }));
                }
            }
            DriverEvent::Status {
                permission_mode: Some(mode),
                ..
            } => {
                if let Some(mode) = state::from_cli(&mode) {
                    self.update_agent(&agent, |row| row.agent.permission_mode = mode);
                }
            }
            DriverEvent::TextDelta {
                message_id, text, ..
            } => {
                let entry = self.streaming_entry(&agent, message_id);
                self.queue_delta(&agent, entry, &text);
            }
            DriverEvent::Assistant(message) => self.on_assistant(&agent, message),
            DriverEvent::ToolResult(result) => {
                self.subagent_tool_result(&agent, &result);
                if self
                    .sessions
                    .live
                    .get_mut(&agent)
                    .is_some_and(|l| l.turn.tool_id.as_deref() == Some(result.tool_use_id.as_str()))
                {
                    self.set_running_tool(&agent, None);
                }
                let send = self
                    .sessions
                    .live
                    .get_mut(&agent)
                    .and_then(|l| l.sends.remove(&result.tool_use_id));
                if let Some(PendingSend { to, text }) = send
                    && !result.is_error
                {
                    let msg_id = result
                        .meta
                        .as_ref()
                        .and_then(|m| m.get("msg_id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                    let to_id = self.agent_by_name(&to);
                    let from = self.agents.rows.get(&agent).map(|r| r.agent.name.clone());
                    let to = self.bare_name(&to).to_owned();
                    self.activity(
                        ActivityKind::Message,
                        Some(&agent),
                        format!("{} → {to}", from.unwrap_or_default()),
                    );
                    self.message(agent.clone(), to_id, text, msg_id);
                }
            }
            // The echo of one of Dovetail's own inputs (a peer message carries an origin).
            DriverEvent::UserMessage {
                is_replay: true,
                message_origin: None,
                ..
            } => {
                if let Some(live) = self.sessions.live.get_mut(&agent) {
                    live.turn.input_replayed();
                }
            }
            DriverEvent::UserMessage {
                message_origin: Some(origin),
                ..
            } => {
                if let Some(peer) = PeerMessage::from_origin(&origin) {
                    let from = self.agent_by_name(&peer.name);
                    let subagent = self
                        .agents
                        .rows
                        .get(&from)
                        .is_some_and(|r| matches!(r.agent.kind, AgentKind::Subagent { .. }));
                    let sender = self.bare_name(&peer.name).to_owned();
                    let text = dovetail_api::agents::conversation::agent_message_text(
                        &sender, subagent, &peer.body,
                    );
                    self.add_entry(&agent, EntryKind::AgentMessage, text);
                    self.message(from, agent.clone(), peer.body, peer.msg_id);
                }
            }
            DriverEvent::BackgroundTasksChanged(tasks) => {
                if let Some(live) = self.sessions.live.get_mut(&agent) {
                    live.turn.background_changed(
                        tasks.into_iter().map(|t| t.task_id).collect(),
                        tokio::time::Instant::now(),
                    );
                }
                self.refresh_status(&agent);
            }
            DriverEvent::Task(task) => {
                // A killed task (an OOM kill inside the scope, say) still ends here; the list
                // after it is not relied on to clear it.
                if task.phase == TaskPhase::Notification
                    && task
                        .status
                        .as_deref()
                        .is_some_and(state::task_status_terminal)
                    && let Some(live) = self.sessions.live.get_mut(&agent)
                {
                    live.turn
                        .task_ended(&task.task_id, tokio::time::Instant::now());
                    self.refresh_status(&agent);
                }
                self.on_task_event(&agent, task);
            }
            DriverEvent::SessionState(session_state) => {
                self.on_session_state(&agent, session_state);
            }
            DriverEvent::TurnResult(result) => self.on_result(&agent, result),
            DriverEvent::PermissionRequest(request) => self.permission_request(&agent, request),
            DriverEvent::PermissionCancelled(control) => {
                self.permission_cancelled(&agent, &control);
            }
            DriverEvent::PermissionDenied {
                tool_name, message, ..
            } => {
                let tool = tool_name.unwrap_or_else(|| "a tool".into());
                let why = message.map(|m| format!(": {m}")).unwrap_or_default();
                // Recorded with the turn's `result`, which lists every refused call.
                self.notice(&agent, format!("{tool} was denied automatically{why}"));
            }
            DriverEvent::ControlResponse {
                success: false,
                response,
                ..
            } => {
                self.fail(format!("{} refused a request: {response}", agent.0));
            }
            DriverEvent::ControlRequest { raw, .. } => {
                tracing::warn!(agent = %agent.0, "unhandled control request: {raw}");
            }
            DriverEvent::ModelSettings {
                switch,
                model,
                effort,
            } => self.on_model_settings(&agent, switch, model, effort),
            DriverEvent::ModelSwitchFailed { switch, error } => {
                self.on_model_switch_failed(&agent, switch, &error);
            }
            DriverEvent::Models(models) => self.on_models_listed(&agent, models),
            DriverEvent::McpReply { request, outcome } => {
                let asker = self.sessions.live.get_mut(&agent).and_then(|live| {
                    let at = live.mcp_askers.iter().position(|(r, _)| *r == request)?;
                    live.mcp_askers.remove(at).1
                });
                let reply = McpEvent::Reply {
                    agent,
                    request,
                    outcome,
                };
                self.emit_for(asker, Event::Mcp(reply));
            }
            DriverEvent::RateLimit(info) => self.on_rate_limit(&agent, &info),
            DriverEvent::Exited(info) => self.on_exit(&agent, info),
            _ => {}
        }
    }

    /// The session id to store (agy picks its own, stream rule 4) and the transcript path for
    /// an agent's first `Init`.
    fn init_ids(
        &self,
        agent: &AgentId,
        driver: DriverKind,
        init: &InitInfo,
        cwd: &std::path::Path,
    ) -> (Option<String>, PathBuf) {
        match driver {
            DriverKind::Claude => {
                let session_id = self
                    .agents
                    .rows
                    .get(agent)
                    .and_then(|r| r.session_id.clone())
                    .unwrap_or_else(|| init.session_id.clone());
                if session_id != init.session_id {
                    tracing::warn!(
                        agent = %agent.0,
                        ours = %session_id,
                        theirs = %init.session_id,
                        "session id differs"
                    );
                }
                let transcript = launch::transcript_path(&self.home_of(agent), cwd, &session_id);
                (None, transcript)
            }
            DriverKind::Agy => {
                // Stream rule 4: agy picks its own conversation id; store it from Init.
                let id = (!init.session_id.is_empty()).then(|| init.session_id.clone());
                let transcript = launch::agy_transcript_path(&init.session_id);
                (id, transcript)
            }
        }
    }

    fn on_init(&mut self, agent: &AgentId, init: InitInfo) {
        let driver = self
            .agents
            .rows
            .get(agent)
            .map_or(DriverKind::Claude, |r| r.agent.driver);
        let Some(live) = self.sessions.live.get_mut(agent) else {
            return;
        };
        // Claude Code sends an init at the start of every turn, including one it starts itself.
        // agy sends Init once when the session opens, before any prompt.
        if driver == DriverKind::Claude {
            live.turn.started();
        }
        let first = !live.inited;
        live.inited = true;
        let setting_up = live.setting_up;
        self.set_model(agent, init.model.as_deref());
        if driver == DriverKind::Agy {
            self.refresh_agy_usage();
        }
        if first {
            // The process runs, so its scope exists.
            self.watch_oom(agent);
            let cwd = init.cwd.as_deref().map(PathBuf::from).unwrap_or_else(|| {
                self.agents.rows.get(agent).map_or_else(
                    || self.tracking.project.coordinator_folder(&self.paths),
                    |r| self.session_cwd(&r.agent),
                )
            });
            let (new_session_id, transcript) = self.init_ids(agent, driver, &init, &cwd);
            let mode = init.permission_mode.as_deref().and_then(state::from_cli);
            let mut warn = None;
            self.update_agent(agent, |row| {
                if let Some(id) = new_session_id {
                    row.session_id = Some(id);
                }
                row.transcript_path = Some(transcript);
                // Decision 15: if init reports anything but auto when auto was asked, run as
                // manual and say so.
                // A side chat runs in `dontAsk` on purpose (launch): manual, with no warning.
                // agy opens in `default` before `session/set_mode` switches it to `auto`, so skip
                // the downgrade check for agy.
                if matches!(
                    row.agent.kind,
                    AgentKind::SideChat
                        | AgentKind::Ask
                        | AgentKind::Tangent
                        | AgentKind::Reviewer
                        | AgentKind::Ideate
                ) {
                    row.agent.permission_mode = dovetail_api::agents::agent::PermissionMode::Manual;
                } else if driver == DriverKind::Claude
                    && row.agent.permission_mode
                        == dovetail_api::agents::agent::PermissionMode::Auto
                    && mode != Some(dovetail_api::agents::agent::PermissionMode::Auto)
                {
                    warn = Some(format!(
                        "{} started in {} mode, not auto: running as manual",
                        row.agent.name,
                        init.permission_mode.as_deref().unwrap_or("an unknown")
                    ));
                    row.agent.permission_mode = dovetail_api::agents::agent::PermissionMode::Manual;
                }
            });
            if let Some(text) = warn {
                let warning = Warning {
                    id: WarningId(format!("mode-{}", agent.0)),
                    text,
                };
                self.set_warning(warning);
            }
            // A slice whose init already runs in its worktree is set up.
            if setting_up {
                let expected = self
                    .agents
                    .rows
                    .get(agent)
                    .and_then(|r| r.agent.worktree.as_ref().map(|w| w.path.clone()));
                if expected.is_some_and(|w| {
                    Some(w.as_path()) == init.cwd.as_deref().map(std::path::Path::new)
                }) {
                    self.slice_ready(agent);
                }
            }
        }
        self.refresh_status(agent);
    }

    /// The assistant entry streaming text for `message_id`, created if this is new text.
    fn streaming_entry(
        &mut self,
        agent: &AgentId,
        message_id: Option<String>,
    ) -> dovetail_api::agents::conversation::EntryId {
        if let Some(s) = self
            .sessions
            .live
            .get(agent)
            .and_then(|l| l.turn.streaming.as_ref())
            .filter(|s| s.message_id == message_id)
        {
            return s.entry;
        }
        let entry = self.add_entry(agent, EntryKind::Assistant, String::new());
        if let Some(live) = self.sessions.live.get_mut(agent) {
            live.turn.streaming = Some(Streaming {
                message_id,
                entry,
                confirmed: String::new(),
            });
        }
        entry
    }

    fn on_assistant(&mut self, agent: &AgentId, message: dovetail_driver::AssistantMessage) {
        // Only main-thread messages get here; a subagent's model is not the session's.
        // An answer from the model, not Claude Code's own note: the login works.
        if message.model.as_deref().is_some_and(|m| m != "<synthetic>") {
            self.on_login(agent, true);
        }
        self.set_model(agent, message.model.as_deref());
        if let Some(usage) = message.usage {
            self.on_context_usage(agent, message.model.as_deref(), usage);
        }
        let mut texts = Vec::new();
        let mut tools = Vec::new();
        for block in &message.blocks {
            match block {
                ContentBlock::Text(text) if !text.is_empty() => texts.push(text.clone()),
                ContentBlock::ToolUse { id, name, input } => {
                    tools.push((id.clone(), name.clone(), input.clone()));
                }
                _ => {}
            }
        }
        if !texts.is_empty() {
            let text = texts.join("\n\n");
            let entry = self.streaming_entry(agent, message.message_id.clone());
            let confirmed = match self
                .sessions
                .live
                .get_mut(agent)
                .and_then(|l| l.turn.streaming.as_mut())
            {
                Some(s) => {
                    if !s.confirmed.is_empty() {
                        s.confirmed.push_str("\n\n");
                    }
                    s.confirmed.push_str(&text);
                    s.confirmed.clone()
                }
                None => text,
            };
            // The complete message wins over the deltas; it is also what gets stored.
            self.set_entry_text(agent, entry, confirmed.clone());
            if let Some(live) = self.sessions.live.get_mut(agent) {
                live.turn.last_text = confirmed;
            }
        }
        for (id, name, input) in tools {
            // The working line names the newest tool call until its result comes back.
            self.set_running_tool(
                agent,
                Some(RunningTool {
                    name: name.clone(),
                    arg: tool_arg(&input),
                }),
            );
            if let Some(live) = self.sessions.live.get_mut(agent) {
                live.turn.tool_id = Some(id.clone());
            }
            if subagent::launches_subagent(&name) {
                self.subagent_launched(agent, &id, &input);
            }
            if name == "SendMessage" {
                let field = |k: &str| input.get(k).and_then(|v| v.as_str()).map(str::to_owned);
                if let (Some(to), Some(text)) = (
                    field("to").or_else(|| field("recipient")),
                    field("message").or_else(|| field("content")),
                ) && let Some(live) = self.sessions.live.get_mut(agent)
                {
                    live.sends.insert(id, PendingSend { to, text });
                }
            }
            let (entry, line) = match self.sessions.live.get_mut(agent) {
                Some(live) => {
                    // A tool call ends the text before it: later text is a new entry.
                    live.turn.streaming = None;
                    live.turn.tools.add(&name);
                    (live.turn.tools.entry, live.turn.tools.line())
                }
                None => continue,
            };
            match entry {
                Some(entry) => self.set_entry_text(agent, entry, line),
                None => {
                    let entry = self.add_entry(agent, EntryKind::ToolSummary, line);
                    if let Some(live) = self.sessions.live.get_mut(agent) {
                        live.turn.tools.entry = Some(entry);
                    }
                }
            }
        }
    }

    /// Shows (or clears) the tool the session is running. Shown to the UI only, never stored:
    /// it changes with every tool call.
    fn set_running_tool(&mut self, agent: &AgentId, tool: Option<RunningTool>) {
        let Some(row) = self.agents.rows.get_mut(agent) else {
            return;
        };
        if row.agent.tool == tool {
            return;
        }
        let before = std::mem::replace(&mut row.agent.tool, tool);
        let agent = row.agent.clone();
        let id = agent.id.clone();
        self.emit(Event::Agent(AgentEvent::Upserted(agent)));
        if before.is_some_and(|t| matches!(t.name.as_str(), "Write" | "Edit")) {
            self.idea_worked(&id);
        }
    }

    fn on_result(&mut self, agent: &AgentId, result: TurnResult) {
        self.set_running_tool(agent, None);
        self.idea_worked(agent);
        let driver = self
            .agents
            .rows
            .get(agent)
            .map_or(DriverKind::Claude, |r| r.agent.driver);
        if driver == DriverKind::Agy {
            self.refresh_agy_usage();
            self.parent_turn_ended(agent, !result.is_error);
        }
        let Some(live) = self.sessions.live.get_mut(agent) else {
            return;
        };
        let interrupted =
            live.turn.interrupting.is_some() || result.subtype == "error_during_execution";
        let errored = result.is_error;
        let reply = result.result.clone();
        let share = live.totals.turn(&result);
        let account = live.account.clone();
        live.turn.end();
        let ended = state::Ended {
            interrupted,
            errored,
        };
        // With session states, `idle` says when the work is over (`on_session_state`).
        let states = live.turn.states_seen;
        // A stray `result` while idle ends nothing: no `idle` follows it.
        if states && live.turn.running {
            live.turn.ended = Some(ended);
        }
        if let Some(cost) = share.cost {
            self.update_agent(agent, |row| row.agent.cost_usd += cost);
        }
        self.record_turn(agent, account, share.models, ended);
        self.learn_context_window(agent, &result);
        for denial in &result.permission_denials {
            let what = denial
                .tool_input
                .get("command")
                .or_else(|| denial.tool_input.get("file_path"))
                .and_then(|v| v.as_str())
                .map(|s| format!(" `{s}`"))
                .unwrap_or_default();
            self.notice(agent, format!("Not allowed: {}{what}", denial.tool_name));
            self.record_problem(Some(agent), ProblemKind::ToolRefused, None);
        }
        if interrupted {
            self.notice(agent, "Interrupted");
        } else if errored {
            self.record_failed_turn(agent);
            let detail = result.result.unwrap_or(result.subtype);
            self.notice(agent, format!("The turn ended with an error: {detail}"));
        }
        if !states {
            self.turn_over(agent, reply, ended);
        } else if self.is_closing(agent) {
            // Kept for the `idle` that ends the work.
            self.closing_result(reply, interrupted, errored, false);
        }
        self.refresh_status(agent);
    }

    /// `session_state_changed`: `idle` ends the session's work, whatever the counts say.
    fn on_session_state(&mut self, agent: &AgentId, session_state: dovetail_driver::SessionState) {
        let Some(live) = self.sessions.live.get_mut(agent) else {
            return;
        };
        let stopped = live.turn.state(session_state, tokio::time::Instant::now());
        self.settled(agent, stopped);
    }

    /// The session's turn work was settled (an `idle`, an input never taken up): when that
    /// stopped a running turn, its tool line goes and the turn its `result` ended is finished.
    /// Only a settle after a `result` finishes a turn; one with no turn seen ends nothing.
    fn settled(&mut self, agent: &AgentId, stopped: bool) {
        if stopped {
            // The tool line belongs to a turn that is over.
            self.set_running_tool(agent, None);
            let ended = self
                .sessions
                .live
                .get_mut(agent)
                .and_then(|l| l.turn.ended.take());
            if let Some(ended) = ended {
                self.turn_over(agent, None, ended);
            }
        }
        self.refresh_status(agent);
    }

    /// A turn is over as far as the session's work goes (a `result` without session states, an
    /// `idle`, an interrupt given up on, the last background task with no turn after it). A
    /// closing session is told; with no turn queued and no background task left, the work ends
    /// (rule 2: otherwise the turn after them finishes it; ADR 0001: no item yet).
    fn turn_over(&mut self, agent: &AgentId, reply: Option<String>, ended: state::Ended) {
        let Some(live) = self.sessions.live.get(agent) else {
            return;
        };
        let last = !live.turn.busy();
        let preview: String = live.turn.last_text.chars().take(200).collect();
        if self.is_closing(agent) {
            self.closing_result(reply, ended.interrupted, ended.errored, last);
        }
        if last {
            let clean = !ended.interrupted && !ended.errored;
            self.work_ended(agent, preview, clean);
        }
    }

    fn is_closing(&self, agent: &AgentId) -> bool {
        self.agents
            .closing
            .as_ref()
            .is_some_and(|c| &c.agent == agent)
    }

    /// The session has nothing left to do: its last turn is over and no background task runs.
    /// `clean`: that turn was neither interrupted nor ended by an error.
    fn work_ended(&mut self, agent: &AgentId, preview: String, clean: bool) {
        if agent.0 == COORDINATOR {
            self.reattach_after_turn();
        }
        self.end_stale_idea(agent);
        if !self.job_turn_ended(agent, clean) {
            self.finished_turn(agent, preview);
        }
        // The turn may have committed, pushed or opened a PR (worktree view, M12b): the pull
        // request is looked up too, since it moves the task (ADR 0024).
        self.refresh_worktree_after_turn(agent);
    }

    /// The next time a session's turn is due to be taken as over: an interrupt given up on, or
    /// the grace after its last background task ([`state::TurnTimeouts`]).
    pub(crate) fn turn_deadline(&self) -> Option<tokio::time::Instant> {
        let timeouts = &self.options.turn_timeouts;
        self.sessions
            .live
            .values()
            .flat_map(|l| {
                [
                    l.turn.interrupt_deadline(timeouts),
                    l.turn.background_deadline(timeouts),
                    l.turn.pickup_deadline(timeouts),
                ]
            })
            .flatten()
            .min()
    }

    /// Ends the turns that are due (task #62): an interrupt the session neither answered with a
    /// `result` nor followed with an `idle`, after the stream went quiet; and the work of a
    /// session whose last background task ended with no turn after it. Either would otherwise
    /// show as working, or never raise its finished-turn item.
    pub(crate) fn check_turns(&mut self) {
        let now = tokio::time::Instant::now();
        let timeouts = self.options.turn_timeouts;
        let due = |at: Option<tokio::time::Instant>| at.is_some_and(|at| at <= now);
        let mut interrupts = Vec::new();
        let mut backgrounds = Vec::new();
        let mut pickups = Vec::new();
        for (id, live) in &self.sessions.live {
            if due(live.turn.interrupt_deadline(&timeouts)) {
                interrupts.push(id.clone());
            } else if due(live.turn.background_deadline(&timeouts)) {
                backgrounds.push(id.clone());
            } else if due(live.turn.pickup_deadline(&timeouts)) {
                pickups.push(id.clone());
            }
        }
        for agent in interrupts {
            let Some(live) = self.sessions.live.get_mut(&agent) else {
                continue;
            };
            tracing::warn!(agent = %agent.0, "no result after an interrupt: ending the turn");
            live.turn.abandon();
            self.set_running_tool(&agent, None);
            self.notice(&agent, "Interrupted (the session did not confirm it)");
            let ended = state::Ended {
                interrupted: true,
                errored: false,
            };
            self.turn_over(&agent, None, ended);
            self.refresh_status(&agent);
        }
        for agent in backgrounds {
            let Some(live) = self.sessions.live.get_mut(&agent) else {
                continue;
            };
            live.turn.background_ended_at = None;
            self.turn_over(&agent, None, state::Ended::default());
            self.refresh_status(&agent);
        }
        for agent in pickups {
            let Some(live) = self.sessions.live.get_mut(&agent) else {
                continue;
            };
            tracing::warn!(agent = %agent.0, "an input was never taken up: the session is idle");
            // The turn before it ended at the stale `idle`, unannounced: finished now.
            let stopped = live.turn.pickup_missed();
            self.settled(&agent, stopped);
        }
    }

    fn on_exit(&mut self, agent: &AgentId, info: ExitInfo) {
        let Some(live) = self.sessions.live.remove(agent) else {
            return;
        };
        let driver = self
            .agents
            .rows
            .get(agent)
            .map_or(DriverKind::Claude, |r| r.agent.driver);
        // Before the subagents are marked stopped: an OOM kill lists the ones in flight.
        let oom = self.oom_at_exit(agent, &live, info.signal);
        let in_flight = if oom == Some(crate::memory::OomKill::Session) {
            Some(self.in_flight(agent))
        } else {
            None
        };
        // A capped session killed by SIGKILL with no OOM kill seen yet: the watcher's count may
        // still be on its way, after the scope is gone. Its scope stays watched for it.
        let unexplained = live.cgroup.clone().filter(|_| {
            oom.is_none()
                && !live.stopping
                && !live.setting_up
                && info.signal == Some(crate::memory::SIGKILL)
        });
        let unexplained_work = unexplained.as_ref().map(|_| self.in_flight(agent));
        if let Some(cgroup) = live.cgroup.as_deref()
            && unexplained.is_none()
        {
            self.unwatch_oom(cgroup);
        }
        self.subagents_stopped(agent);
        self.unwatch_todos(agent);
        self.set_memory(agent, None);
        // At quit, held requests stay on record: the next open reports them as expired (M10).
        if self.quitting.is_none() {
            self.drop_session_items(agent);
        }
        if live.setting_up {
            let detail = info
                .stderr_tail
                .last()
                .cloned()
                .unwrap_or_else(|| exit_text(&info));
            let hint = refused_model_hint(&live, driver);
            self.record_problem(Some(agent), ProblemKind::FailedToStart, Some(&info));
            self.setup_failed(
                agent,
                format!("the session exited during setup: {detail}{hint}"),
            );
        } else if let Some(work) = in_flight {
            let restartable = self.quitting.is_none() && live.close_after.is_none();
            self.record_problem(Some(agent), ProblemKind::OutOfMemory, Some(&info));
            self.session_oom(agent, work, restartable);
        } else if !live.stopping && !info.success {
            let mut text = format!("session ended unexpectedly ({})", exit_text(&info));
            if !info.stderr_tail.is_empty() {
                text.push_str(":\n");
                text.push_str(&info.stderr_tail.join("\n"));
            }
            let hint = refused_model_hint(&live, driver);
            text.push_str(&hint);
            if !hint.is_empty() && self.is_slice(agent) {
                let name = self.agent_name(agent);
                self.tell_coordinator(format!("slice {name} ended right after it started.{hint}"));
            }
            let item = self.raise(agent, InboxKind::Error { text }, crate::inbox::Waiter::None);
            // An out-of-memory kill counted later turns this into one (`on_oom_kills`).
            self.record_problem(Some(agent), ProblemKind::Crashed, Some(&info));
            self.update_agent(agent, |row| row.agent.status = AgentStatus::Error);
            self.activity(
                ActivityKind::Lifecycle,
                Some(agent),
                format!("{} crashed", agent.0),
            );
            if let (Some(cgroup), Some(work)) = (unexplained, unexplained_work) {
                let exit = crate::oom::UnexplainedExit {
                    agent: agent.clone(),
                    at: std::time::Instant::now(),
                    kills: live.oom_kills,
                    work,
                    restartable: self.quitting.is_none() && live.close_after.is_none(),
                    item,
                };
                self.remember_exit(cgroup, exit);
            }
        }
        if let Some(confirmed) = live.close_after {
            self.finish_close(agent, confirmed);
        }
        if self
            .agents
            .closing
            .as_ref()
            .is_some_and(|c| &c.agent == agent)
        {
            self.closing_exit();
        }
        if agent.0 == COORDINATOR {
            if self.quitting.is_none() && (live.stopping || info.success) {
                self.activity(
                    ActivityKind::Lifecycle,
                    Some(agent),
                    "coordinator exited".into(),
                );
            }
            self.coordinator_exited();
        } else if self
            .agents
            .pending_fresh
            .as_ref()
            .is_some_and(|p| &p.agent == agent)
        {
            self.fresh_agent_exited();
        }
        // Stopped for a take-over: native starts now (M14).
        self.takeover_headless_exited(agent);
        self.move_session_exited(agent);
        self.idea_session_ended(agent);
        // One killed for its memory may be running again.
        if !self.sessions.live.contains_key(agent) {
            self.job_session_ended(agent, live.stopping);
        }
        self.refresh_status(agent);
    }
}

/// Logs the kind of each event that moves a turn (task #62), never its contents, under the
/// `dovetail::stream` target (on by default in `dovetail.log`).
fn log_stream_event(agent: &AgentId, event: &DriverEvent) {
    let kind = match event {
        DriverEvent::Init(_) => "init".to_owned(),
        DriverEvent::TurnResult(r) => format!("result {}", r.subtype),
        DriverEvent::UserMessage {
            is_replay: true,
            message_origin,
            ..
        } => if message_origin.is_some() {
            "echo (peer)"
        } else {
            "echo"
        }
        .to_owned(),
        DriverEvent::Status { status, .. } => {
            format!("status {}", status.as_deref().unwrap_or("-"))
        }
        DriverEvent::SessionState(s) => format!("state {s:?}"),
        DriverEvent::BackgroundTasksChanged(t) => format!("background {}", t.len()),
        DriverEvent::Task(t) if t.phase == TaskPhase::Notification => {
            format!("task_notification {}", t.status.as_deref().unwrap_or("-"))
        }
        DriverEvent::ControlResponse { success, .. } => format!("control_response ok={success}"),
        DriverEvent::Exited(_) => "exited".to_owned(),
        _ => return,
    };
    tracing::debug!(target: "dovetail::stream", agent = %agent.0, "{kind}");
}

/// What to add to an exit report when the session ended before its start-up read: the CLI
/// refuses an unknown model and exits, so the requested model is the first suspect.
fn refused_model_hint(live: &Live, driver: DriverKind) -> String {
    live.launch_choice.as_ref().map_or_else(String::new, |c| {
        format!(
            " It was started on model `{}`: {} may have refused that model.",
            c.model,
            driver.label()
        )
    })
}

fn exit_text(info: &ExitInfo) -> String {
    match (info.code, info.signal) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => "unknown status".into(),
    }
}

/// Reads the image files the UI saved for a prompt. The UI checked them already; the limits
/// are checked again because the files are read here, not where they were written.
pub(crate) fn read_attachments(
    attachments: &[Attachment],
) -> Result<Vec<ImageInput>, SessionError> {
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(SessionError::TooManyImages(MAX_ATTACHMENTS));
    }
    attachments
        .iter()
        .map(|a| {
            let data = std::fs::read(&a.path).map_err(|source| SessionError::ImageUnreadable {
                path: a.path.clone(),
                source,
            })?;
            if data.len() as u64 > MAX_ATTACHMENT_BYTES {
                return Err(SessionError::ImageTooLarge(a.path.clone()));
            }
            Ok(ImageInput {
                media_type: a.media_type.mime().to_string(),
                data,
            })
        })
        .collect()
}

/// The main argument of a tool call, for the working line: a path, command, pattern, URL or
/// query, the first line of it; empty when the call has none of those.
fn tool_arg(input: &serde_json::Value) -> String {
    const KEYS: [&str; 10] = [
        "file_path",
        "notebook_path",
        "path",
        "command",
        "pattern",
        "url",
        "query",
        "Role",
        "description",
        "Prompt",
    ];
    KEYS.iter()
        .find_map(|k| input.get(k).and_then(|v| v.as_str()))
        .and_then(|s| s.lines().find(|l| !l.trim().is_empty()))
        .map(|s| s.trim().chars().take(200).collect())
        .unwrap_or_default()
}

/// The start every task-list id of project `id` shares: `dovetail-<id>-`.
pub(crate) fn task_list_prefix(id: &str) -> String {
    format!("dovetail-{}-", task_list_safe(id))
}

/// `text` as a task-list id may hold it (`CLAUDE_CODE_TASK_LIST_ID` names a folder): ASCII
/// letters, digits, `-` and `_`, anything else as `-`.
pub(crate) fn task_list_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tool_arg_tests {
    use super::tool_arg;
    use serde_json::json;

    #[test]
    fn the_main_argument_is_the_path_command_or_pattern() {
        assert_eq!(
            tool_arg(&json!({"file_path": "/a/b.rs", "limit": 5})),
            "/a/b.rs"
        );
        assert_eq!(
            tool_arg(&json!({"command": "\ncargo test\nmore"})),
            "cargo test"
        );
        assert_eq!(tool_arg(&json!({"pattern": "fn main"})), "fn main");
        assert_eq!(
            tool_arg(&json!({"Role": "Line Counter", "Prompt": "count lines"})),
            "Line Counter"
        );
        assert_eq!(tool_arg(&json!({"other": 1})), "");
    }
}
