//! Queries on a project's `state.db`: agents, conversation entries, inbox items, activity and
//! messages.

use std::path::PathBuf;

use dovetail_api::activity::{
    ActivityItem, AgentMessage,
    inbox::{InboxId, InboxItem, InboxKind, QuestionOption},
};
use dovetail_api::agents::{
    agent::{Agent, AgentId, AgentKind, SessionLock, SubagentProgress, WorktreeRef},
    conversation::{Attachment, ConversationEntry, EntryId},
    model::{DriverKind, ReasoningEffort},
};
use dovetail_api::tracking::effort::EffortId;
use dovetail_api::tracking::task::TaskId;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::DbError;

/// One stored agent: what the UI sees, plus what only the core needs.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    /// The agent as the UI sees it.
    pub agent: Agent,
    /// The Claude Code session id Dovetail chose for it.
    pub session_id: Option<String>,
    /// Where Claude Code files its transcript; set once the session has started, so its
    /// presence also means "resume, don't create".
    pub transcript_path: Option<PathBuf>,
    /// `CLAUDE_CODE_TASK_LIST_ID`.
    pub task_list_id: Option<String>,
    /// When it was created, in Unix milliseconds.
    pub created_ms: i64,
    /// Subagents only: the `Agent` tool use that launched it. Its events carry this as
    /// `parent_tool_use_id`.
    pub tool_use_id: Option<String>,
    /// The Claude Code config directory (profile) its session runs under, set at each launch;
    /// `None` for the default home of before profiles (ADR 0009). Subagents copy their parent's.
    pub claude_home: Option<PathBuf>,
    /// Its take-over lock while the user works in native `claude` (M14); `agent.lock` says
    /// `TakenOver` exactly when this is set.
    pub takeover: Option<crate::takeover::TakeoverLock>,
    /// The model and effort picked in the model selector (task #39), used from the next start;
    /// `None` until the user picks: `config.toml`'s default applies.
    pub model_choice: Option<ModelChoice>,
    /// A slice's repo (ADR 0021), by registry id; `None` for other agents and for slices from
    /// before the migration, which work in the project's first repo.
    pub repo: Option<dovetail_api::tracking::project::RepoId>,
}

/// A model and effort the user picked for a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    /// `--model`: an alias or a full model name.
    pub model: String,
    /// `--effort`; `None` leaves Claude Code's default.
    pub effort: Option<ReasoningEffort>,
}

pub(super) fn kind_to_text(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Coordinator => "coordinator",
        AgentKind::EffortLead => "effort_lead",
        AgentKind::Slice => "slice",
        AgentKind::Area => "area",
        AgentKind::Reviewer => "reviewer",
        AgentKind::SideChat => "side_chat",
        AgentKind::Ideate => "ideate",
        AgentKind::Ask => "ask",
        AgentKind::Tangent => "tangent",
        AgentKind::Home => "home",
        AgentKind::Subagent { background: false } => "subagent",
        AgentKind::Subagent { background: true } => "background_subagent",
    }
}

pub(super) fn kind_from_text(text: &str) -> Result<AgentKind, DbError> {
    Ok(match text {
        "coordinator" => AgentKind::Coordinator,
        "effort_lead" => AgentKind::EffortLead,
        "slice" => AgentKind::Slice,
        "area" => AgentKind::Area,
        "reviewer" => AgentKind::Reviewer,
        "side_chat" => AgentKind::SideChat,
        "ideate" => AgentKind::Ideate,
        "ask" => AgentKind::Ask,
        "tangent" => AgentKind::Tangent,
        "home" => AgentKind::Home,
        "subagent" => AgentKind::Subagent { background: false },
        "background_subagent" => AgentKind::Subagent { background: true },
        other => return Err(DbError::Corrupt(format!("agent kind {other:?}"))),
    })
}

/// A unit enum's text in the database: its serde name in the API (`setting_up`,
/// `accept_edits`, `tool_summary`, ...), so the API is the one source of these names.
pub(crate) fn to_text<T: serde::Serialize>(value: &T) -> Result<String, DbError> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        _ => Err(DbError::Corrupt("a value with no text form".into())),
    }
}

pub(crate) fn from_text<T: serde::de::DeserializeOwned>(
    what: &str,
    text: &str,
) -> Result<T, DbError> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|_| DbError::Corrupt(format!("{what} {text:?}")))
}

/// An entry's attachments as stored: a JSON array, or NULL when there are none.
fn attachments_text(attachments: &[Attachment]) -> Result<Option<String>, DbError> {
    if attachments.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(attachments)
        .map(Some)
        .map_err(|e| DbError::Corrupt(format!("attachments that do not serialise: {e}")))
}

/// A subagent's progress as stored: JSON, or NULL for sessions.
fn progress_text(progress: &Option<SubagentProgress>) -> Result<Option<String>, DbError> {
    progress
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| DbError::Corrupt(format!("progress that does not serialise: {e}")))
}

/// A take-over lock as stored: JSON, or NULL when the session runs headless.
fn takeover_text(lock: &Option<crate::takeover::TakeoverLock>) -> Result<Option<String>, DbError> {
    lock.as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| DbError::Corrupt(format!("a take-over lock that does not serialise: {e}")))
}

fn path_text(path: &Option<PathBuf>) -> Option<String> {
    path.as_ref().map(|p| p.to_string_lossy().into_owned())
}

pub(super) fn upsert_agent(conn: &mut Connection, row: &AgentRow) -> Result<(), DbError> {
    let a = &row.agent;
    conn.execute(
        "INSERT INTO agents (id, kind, name, parent_id, task_id, session_id, transcript_path, \
         task_list_id, worktree_path, branch, status, status_line, permission_mode, cost_usd, \
         created_ms, last_activity_ms, tool_use_id, output_file, progress, subagent_tokens, \
         claude_home, takeover, chosen_model, chosen_effort, repo_id, driver, effort_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
         ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27) \
         ON CONFLICT(id) DO UPDATE SET kind = ?2, name = ?3, parent_id = ?4, task_id = ?5, \
         session_id = ?6, transcript_path = ?7, task_list_id = ?8, worktree_path = ?9, \
         branch = ?10, status = ?11, status_line = ?12, permission_mode = ?13, cost_usd = ?14, \
         last_activity_ms = ?16, tool_use_id = ?17, output_file = ?18, progress = ?19, \
         subagent_tokens = ?20, claude_home = ?21, takeover = ?22, chosen_model = ?23, \
         chosen_effort = ?24, repo_id = ?25, driver = ?26, effort_id = ?27, closed_ms = NULL",
        params![
            a.id.0,
            kind_to_text(a.kind),
            a.name,
            a.parent.as_ref().map(|p| p.0.clone()),
            a.task.map(|t| t.0),
            row.session_id,
            path_text(&row.transcript_path),
            row.task_list_id,
            a.worktree
                .as_ref()
                .map(|w| w.path.to_string_lossy().into_owned()),
            a.worktree.as_ref().map(|w| w.branch.clone()),
            to_text(&a.status)?,
            a.status_line,
            to_text(&a.permission_mode)?,
            a.cost_usd,
            row.created_ms,
            a.last_activity_ms,
            row.tool_use_id,
            a.progress
                .as_ref()
                .and_then(|p| p.output_file.as_ref())
                .map(|f| f.to_string_lossy().into_owned()),
            progress_text(&a.progress)?,
            i64::try_from(a.subagent_tokens).unwrap_or(i64::MAX),
            path_text(&row.claude_home),
            takeover_text(&row.takeover)?,
            row.model_choice.as_ref().map(|c| c.model.clone()),
            row.model_choice
                .as_ref()
                .and_then(|c| c.effort)
                .map(ReasoningEffort::as_str),
            row.repo.map(|r| r.0),
            a.driver.as_str(),
            a.effort_id.map(|e| e.0),
        ],
    )?;
    Ok(())
}

pub(super) fn load_agents(conn: &mut Connection) -> Result<Vec<AgentRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, name, parent_id, task_id, session_id, transcript_path, task_list_id, \
         worktree_path, branch, status, status_line, permission_mode, cost_usd, created_ms, \
         last_activity_ms, tool_use_id, progress, subagent_tokens, claude_home, takeover, \
         chosen_model, chosen_effort, repo_id, driver, effort_id FROM agents \
         WHERE closed_ms IS NULL \
         ORDER BY created_ms, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            (
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
            ),
            r.get::<_, String>(10)?,
            r.get::<_, String>(11)?,
            r.get::<_, String>(12)?,
            r.get::<_, f64>(13)?,
            r.get::<_, Option<i64>>(14)?,
            r.get::<_, Option<i64>>(15)?,
            (
                r.get::<_, Option<String>>(16)?,
                r.get::<_, Option<String>>(17)?,
                r.get::<_, i64>(18)?,
                r.get::<_, Option<String>>(19)?,
                r.get::<_, Option<String>>(20)?,
            ),
            (
                r.get::<_, Option<String>>(21)?,
                r.get::<_, Option<String>>(22)?,
                r.get::<_, Option<i64>>(23)?,
                r.get::<_, String>(24)?,
                r.get::<_, Option<i64>>(25)?,
            ),
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            kind,
            name,
            parent,
            task,
            session_id,
            transcript,
            list,
            (wt_path, branch),
            status,
            status_line,
            mode,
            cost,
            created,
            last,
            (tool_use_id, progress, subagent_tokens, claude_home, takeover),
            (chosen_model, chosen_effort, repo, driver, effort_id),
        ) = row?;
        let driver = DriverKind::parse(&driver)
            .ok_or_else(|| DbError::Corrupt(format!("driver {driver:?}")))?;
        let chosen_effort = chosen_effort
            .map(|e| {
                ReasoningEffort::parse(&e).ok_or_else(|| DbError::Corrupt(format!("effort {e:?}")))
            })
            .transpose()?;
        let model_choice = chosen_model.map(|model| ModelChoice {
            model,
            effort: chosen_effort,
        });
        let takeover = takeover
            .map(|t| {
                serde_json::from_str::<crate::takeover::TakeoverLock>(&t)
                    .map_err(|e| DbError::Corrupt(format!("take-over lock: {e}")))
            })
            .transpose()?;
        let progress = progress
            .map(|p| {
                serde_json::from_str::<SubagentProgress>(&p)
                    .map_err(|e| DbError::Corrupt(format!("subagent progress: {e}")))
            })
            .transpose()?;
        let worktree = match (wt_path, branch) {
            (Some(path), Some(branch)) => Some(WorktreeRef {
                path: PathBuf::from(path),
                branch,
            }),
            _ => None,
        };
        out.push(AgentRow {
            agent: Agent {
                id: AgentId(id),
                name,
                kind: kind_from_text(&kind)?,
                parent: parent.map(AgentId),
                task: task.map(TaskId),
                effort_id: effort_id.map(EffortId),
                worktree,
                status: from_text("agent status", &status)?,
                status_line,
                memory_mb: None,
                cost_usd: cost,
                permission_mode: from_text("permission mode", &mode)?,
                context_pct: None,
                progress,
                last_activity_ms: last.unwrap_or(0),
                lock: if takeover.is_some() {
                    SessionLock::TakenOver
                } else {
                    SessionLock::Headless
                },
                model: None,
                effort: None,
                subagent_tokens: u64::try_from(subagent_tokens).unwrap_or(0),
                tool: None,
                driver,
            },
            session_id,
            transcript_path: transcript.map(PathBuf::from),
            task_list_id: list,
            created_ms: created.unwrap_or(0),
            tool_use_id,
            claude_home: claude_home.map(PathBuf::from),
            takeover,
            model_choice,
            repo: repo.map(dovetail_api::tracking::project::RepoId),
        });
    }
    Ok(out)
}

pub(super) fn close_agent(conn: &mut Connection, id: &AgentId, now: i64) -> Result<(), DbError> {
    conn.execute(
        "UPDATE agents SET closed_ms = ?2 WHERE id = ?1",
        params![id.0, now],
    )?;
    Ok(())
}

/// Image files named by an agent's conversation entries.
pub(super) fn agent_attachments(
    conn: &Connection,
    agent: &AgentId,
) -> Result<Vec<PathBuf>, DbError> {
    attachment_paths(
        conn,
        "SELECT attachments FROM conversation_entries \
         WHERE agent_id = ?1 AND attachments IS NOT NULL",
        params![agent.0],
    )
}

/// Image files named by the conversations of agents that are not archived.
pub(super) fn live_attachments(conn: &Connection) -> Result<Vec<PathBuf>, DbError> {
    attachment_paths(
        conn,
        "SELECT e.attachments FROM conversation_entries e \
         JOIN agents a ON a.id = e.agent_id \
         WHERE a.closed_ms IS NULL AND e.attachments IS NOT NULL",
        [],
    )
}

fn attachment_paths(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PathBuf>, DbError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params, |r| r.get::<_, String>(0))?;
    let mut paths = Vec::new();
    for json in rows {
        // A row that does not parse names nothing we could delete; load_entries reports it.
        if let Ok(list) = serde_json::from_str::<Vec<Attachment>>(&json?) {
            paths.extend(list.into_iter().map(|a| a.path));
        }
    }
    Ok(paths)
}

pub(super) fn upsert_entry(
    conn: &mut Connection,
    agent: &AgentId,
    entry: &ConversationEntry,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text, attachments, \
         effort_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(id) DO UPDATE SET text = ?5",
        params![
            entry.id.0 as i64,
            agent.0,
            entry.at_ms,
            to_text(&entry.kind)?,
            entry.text,
            attachments_text(&entry.attachments)?,
            entry.effort.map(|e| e.0)
        ],
    )?;
    Ok(())
}

pub(super) fn load_entries(
    conn: &mut Connection,
    agent: &AgentId,
    before: Option<EntryId>,
    limit: usize,
) -> Result<(Vec<ConversationEntry>, bool), DbError> {
    let before = before.map_or(i64::MAX, |b| b.0 as i64);
    let mut stmt = conn.prepare(
        "SELECT id, at_ms, kind, text, attachments, effort_id FROM conversation_entries \
         WHERE agent_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![agent.0, before, limit as i64 + 1], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<i64>>(5)?,
        ))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, at_ms, kind, text, attachments, effort) = row?;
        let attachments = match attachments {
            Some(json) => serde_json::from_str(&json)
                .map_err(|_| DbError::Corrupt(format!("attachments {json:?}")))?,
            None => Vec::new(),
        };
        entries.push(ConversationEntry {
            id: EntryId(id as u64),
            at_ms,
            kind: from_text("entry kind", &kind)?,
            text,
            attachments,
            effort: effort.map(dovetail_api::tracking::effort::EffortId),
        });
    }
    let has_more = entries.len() > limit;
    entries.truncate(limit);
    entries.reverse();
    Ok((entries, has_more))
}

/// The highest ids in use, so the core's counters continue after them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MaxIds {
    /// Conversation entries.
    pub entry: u64,
    /// Inbox items.
    pub inbox: u64,
    /// Activity items.
    pub activity: u64,
    /// Agent messages.
    pub message: u64,
}

pub(super) fn max_ids(conn: &mut Connection) -> Result<MaxIds, DbError> {
    let max = |table: &str| -> Result<u64, DbError> {
        let n: Option<i64> = conn
            .query_row(&format!("SELECT MAX(id) FROM {table}"), [], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(n.unwrap_or(0).max(0) as u64)
    };
    Ok(MaxIds {
        entry: max("conversation_entries")?,
        inbox: max("inbox_items")?,
        activity: max("activity")?,
        message: max("messages")?,
    })
}

pub(super) fn insert_inbox(conn: &mut Connection, item: &InboxItem) -> Result<(), DbError> {
    let (kind, blocking) = match &item.kind {
        InboxKind::Permission { .. } => ("permission", false),
        // `core_ask_user` never blocks (ADR 0007); the column stays for old rows.
        InboxKind::Question { .. } => ("question", false),
        InboxKind::FinishedTurn { .. } => ("finished_turn", false),
        InboxKind::Error { .. } => ("error", false),
        InboxKind::Proposal { .. } => ("proposal", false),
        InboxKind::UnfiledFinding { .. } => ("unfiled_finding", false),
        InboxKind::NewTangents { .. } => ("new_tangents", false),
    };
    let payload = inbox_payload(item)?;
    conn.execute(
        "INSERT OR REPLACE INTO inbox_items \
         (id, agent_id, kind, payload, blocking, created_ms, title) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            item.id.0 as i64,
            item.agent.0,
            kind,
            payload,
            blocking,
            item.at_ms,
            item.title
        ],
    )?;
    Ok(())
}

/// What a question keeps beside its kind, inside the same JSON object: no migration is needed,
/// and an older `dovetail` still reads the question (it skips fields it does not know).
#[derive(Default, Serialize, Deserialize)]
struct QuestionExtras {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    options: Vec<QuestionOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    round: Option<InboxId>,
}

/// The `payload` column of an inbox item.
fn inbox_payload(item: &InboxItem) -> Result<String, DbError> {
    let corrupt = |e: serde_json::Error| DbError::Corrupt(e.to_string());
    let mut payload = serde_json::to_value(&item.kind).map_err(corrupt)?;
    if let Some(question) = payload.get_mut("question").and_then(Value::as_object_mut) {
        let extras = QuestionExtras {
            options: item.options.clone(),
            round: item.round,
        };
        if let Value::Object(extras) = serde_json::to_value(extras).map_err(corrupt)? {
            question.extend(extras);
        }
    }
    serde_json::to_string(&payload).map_err(corrupt)
}

pub(super) fn resolve_inbox(
    conn: &mut Connection,
    id: InboxId,
    answer: Option<&str>,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE inbox_items SET resolved_ms = ?2, answer = ?3 WHERE id = ?1",
        params![id.0 as i64, now, answer],
    )?;
    Ok(())
}

pub(super) fn add_activity(conn: &mut Connection, item: &ActivityItem) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO activity (id, at_ms, kind, agent_id, text) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            item.id as i64,
            item.at_ms,
            to_text(&item.kind)?,
            item.agent.as_ref().map(|a| a.0.clone()),
            item.text
        ],
    )?;
    Ok(())
}

pub(super) fn add_message(
    conn: &mut Connection,
    message: &AgentMessage,
    msg_id: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO messages (id, at_ms, from_agent, to_agent, text, msg_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            message.id as i64,
            message.at_ms,
            message.from.0,
            message.to.0,
            message.text,
            msg_id
        ],
    )?;
    Ok(())
}

/// A slice start waiting for room under `max_slices` (ADR 0004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedSlice {
    /// Row id; the queue runs in id order.
    pub id: i64,
    /// The task it works on.
    pub task: Option<TaskId>,
    /// Slice name.
    pub name: String,
    /// First prompt.
    pub brief: String,
    /// Started by the coordinator's `project_start_slice` (it is told if the start fails).
    pub by_coordinator: bool,
    /// The repo asked for, by name (ADR 0021); `None` for the project's only repo.
    pub repo: Option<String>,
    /// The model and effort the coordinator asked for (task #42); `None` for the default.
    pub model_choice: Option<ModelChoice>,
    /// The CLI driver the slice runs on (task #46).
    pub driver: DriverKind,
}

pub(super) fn enqueue_slice(
    conn: &mut Connection,
    slice: &QueuedSlice,
    now: i64,
) -> Result<i64, DbError> {
    let model_choice = slice.model_choice.as_ref();
    conn.execute(
        "INSERT INTO slice_queue (task_id, name, brief, by_coordinator, created_ms, repo, model, effort, driver) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            slice.task.map(|t| t.0),
            slice.name,
            slice.brief,
            slice.by_coordinator,
            now,
            slice.repo,
            model_choice.map(|c| c.model.as_str()),
            model_choice.and_then(|c| c.effort).map(ReasoningEffort::as_str),
            slice.driver.as_str(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(super) fn dequeue_slice(conn: &mut Connection, id: i64) -> Result<(), DbError> {
    conn.execute("DELETE FROM slice_queue WHERE id = ?1", [id])?;
    Ok(())
}

pub(super) fn load_queue(conn: &mut Connection) -> Result<Vec<QueuedSlice>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, name, brief, by_coordinator, repo, model, effort, driver \
         FROM slice_queue ORDER BY id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            QueuedSlice {
                id: r.get(0)?,
                task: r.get::<_, Option<i64>>(1)?.map(TaskId),
                name: r.get(2)?,
                brief: r.get(3)?,
                by_coordinator: r.get(4)?,
                repo: r.get(5)?,
                model_choice: None,
                driver: DriverKind::Claude,
            },
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    rows.map(|row| {
        let (mut slice, model, effort, driver) = row?;
        let effort = effort
            .map(|e| {
                ReasoningEffort::parse(&e).ok_or_else(|| DbError::Corrupt(format!("effort {e:?}")))
            })
            .transpose()?;
        slice.model_choice = model.map(|model| ModelChoice { model, effort });
        slice.driver = DriverKind::parse(&driver)
            .ok_or_else(|| DbError::Corrupt(format!("driver {driver:?}")))?;
        Ok(slice)
    })
    .collect()
}

pub(super) fn load_open_inbox(conn: &mut Connection) -> Result<Vec<InboxItem>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, agent_id, payload, created_ms, title FROM inbox_items \
         WHERE resolved_ms IS NULL ORDER BY id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut items = Vec::new();
    for row in rows {
        let (id, agent, payload, at_ms, title) = row?;
        let corrupt = |e: serde_json::Error| DbError::Corrupt(format!("inbox item {id}: {e}"));
        let payload: Value = serde_json::from_str(&payload).map_err(corrupt)?;
        let extras = match payload.get("question") {
            Some(question) => QuestionExtras::deserialize(question).map_err(corrupt)?,
            None => QuestionExtras::default(),
        };
        let kind: InboxKind = serde_json::from_value(payload).map_err(corrupt)?;
        items.push(InboxItem {
            options: extras.options,
            round: extras.round,
            id: InboxId(id as u64),
            agent: AgentId(agent),
            at_ms,
            kind,
            title,
        });
    }
    Ok(items)
}

pub(super) fn add_note(conn: &mut Connection, text: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO coordinator_notes (text, created_ms) VALUES (?1, ?2)",
        params![text, now],
    )?;
    Ok(())
}

pub(super) fn load_notes(conn: &mut Connection) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare("SELECT text FROM coordinator_notes ORDER BY id")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn clear_notes(conn: &mut Connection) -> Result<(), DbError> {
    conn.execute("DELETE FROM coordinator_notes", [])?;
    Ok(())
}

pub(super) fn keep_worktree(
    conn: &mut Connection,
    path: &std::path::Path,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO kept_worktrees (path, kept_ms) VALUES (?1, ?2)",
        params![path.to_string_lossy(), now],
    )?;
    Ok(())
}

pub(super) fn kept_worktrees(conn: &mut Connection) -> Result<Vec<PathBuf>, DbError> {
    let mut stmt = conn.prepare("SELECT path FROM kept_worktrees")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(PathBuf::from)
        .collect())
}

// --- native to-do attribution (M11) ---

pub(super) fn set_todo_owner(
    conn: &mut Connection,
    list: &str,
    item: &str,
    agent: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO todo_items (list_id, item_id, agent_id) VALUES (?1, ?2, ?3)",
        params![list, item, agent],
    )?;
    Ok(())
}

pub(super) fn load_todo_owners(
    conn: &mut Connection,
) -> Result<Vec<(String, String, AgentId)>, DbError> {
    let mut stmt = conn.prepare("SELECT list_id, item_id, agent_id FROM todo_items")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            AgentId(r.get::<_, String>(2)?),
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn forget_todo_list(conn: &mut Connection, list: &str) -> Result<(), DbError> {
    conn.execute("DELETE FROM todo_items WHERE list_id = ?1", params![list])?;
    Ok(())
}

/// Where one agent's state lives on disk, archived agents included: what a project id rename
/// carries (ADR 0033 point 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFolder {
    /// The agent's id.
    pub id: String,
    /// Its kind.
    pub kind: AgentKind,
    /// The CLI it ran on.
    pub driver: dovetail_api::model::DriverKind,
    /// Its worktree, if it had one.
    pub worktree: Option<PathBuf>,
    /// Its Claude home; `None`: the default one.
    pub claude_home: Option<PathBuf>,
    /// Its recorded transcript.
    pub transcript: Option<PathBuf>,
    /// Its native task list.
    pub task_list: Option<String>,
}

pub(super) fn agent_folders(conn: &mut Connection) -> Result<Vec<AgentFolder>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, driver, worktree_path, claude_home, transcript_path, task_list_id \
         FROM agents ORDER BY created_ms, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, kind, driver, worktree, home, transcript, task_list) = row?;
        let driver = dovetail_api::model::DriverKind::parse(&driver)
            .ok_or_else(|| DbError::Corrupt(format!("driver {driver:?}")))?;
        out.push(AgentFolder {
            id,
            kind: kind_from_text(&kind)?,
            driver,
            worktree: worktree.map(PathBuf::from),
            claude_home: home.map(PathBuf::from),
            transcript: transcript.map(PathBuf::from),
            task_list,
        });
    }
    Ok(out)
}

/// Points queued slice starts for repo `old` at `new`; how many rows changed.
pub(super) fn rename_queued_repo(
    conn: &Connection,
    old: &str,
    new: &str,
) -> Result<usize, DbError> {
    Ok(conn.execute(
        "UPDATE slice_queue SET repo = ?2 WHERE repo = ?1",
        params![old, new],
    )?)
}

/// Every task-list id stored with prefix `old` (`agents.task_list_id`, `todo_items.list_id`)
/// gets `new` in its place, in one transaction. Returns how many rows changed.
pub(super) fn rename_task_lists(
    conn: &mut Connection,
    old: &str,
    new: &str,
) -> Result<usize, DbError> {
    let tx = conn.transaction()?;
    // `substr` from the byte after the prefix: ids are ASCII (`task_list_safe`).
    let start = old.len() as i64 + 1;
    let agents = tx.execute(
        "UPDATE agents SET task_list_id = ?2 || substr(task_list_id, ?3) \
         WHERE substr(task_list_id, 1, ?4) = ?1",
        params![old, new, start, old.len() as i64],
    )?;
    let items = tx.execute(
        "UPDATE todo_items SET list_id = ?2 || substr(list_id, ?3) \
         WHERE substr(list_id, 1, ?4) = ?1",
        params![old, new, start, old.len() as i64],
    )?;
    tx.commit()?;
    Ok(agents + items)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Questions stored before options existed must load, and an older `dovetail` must read a
    /// plain one: it is written the same way.
    #[test]
    fn a_question_without_options_is_stored_as_before_they_existed() {
        let item = InboxItem {
            id: InboxId(1),
            agent: AgentId("coordinator".into()),
            at_ms: 0,
            kind: InboxKind::Question {
                text: "Which port?".into(),
            },
            title: None,
            options: Vec::new(),
            round: None,
        };
        let payload = inbox_payload(&item).expect("payload");
        assert_eq!(payload, r#"{"question":{"text":"Which port?"}}"#);
    }
}
