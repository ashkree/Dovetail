//! Opening again after a quit, a kill or a crash (M10, decisions of 2026-11-06).
//!
//! - **Cut-off turns.** An agent stored as working, needing you or setting up was cut off. It
//!   gets one Needs-you item with its last prompt; it is never continued automatically.
//! - **In-flight items.** A pending permission request died with its session: it leaves Needs
//!   you and becomes an Activity note. A pending `core_ask_user` question stays; answering it sends the
//!   agent a normal message. Finished turns and errors stay as they were.
//! - **Restore.** The coordinator's session resumes at once (if it has run before); slices resume
//!   when first touched (`ensure_live`).
//!
//! - **Sweep.** A slice whose worktree directory is gone is archived, with an Activity note. A
//!   worktree under Dovetail's worktrees directory that no agent owns raises one "Remove
//!   worktree" item; `y` removes it, `d` keeps it and records that, so it is not asked again.
//!   Nothing is deleted without `y`.
//!
//! The state at quit is kept as it was: statuses are not recomputed while quitting, so a turn
//! running at quit reads as cut off next time.

use dovetail_api::Event;
use dovetail_api::activity::{
    ActivityKind,
    inbox::{
        CLOSE_EFFORT_PERMISSION, CONFIG_CHANGE_PERMISSION, InboxEvent, InboxItem, InboxKind,
        PLAN_PERMISSION, RELEASE_TAKEOVER_PERMISSION, REMOVE_WORKTREE_PERMISSION,
        REOPEN_EFFORT_PERMISSION, START_JOB_PERMISSION, TASK_DONE_PERMISSION,
        UPGRADE_READY_PERMISSION,
    },
};
use dovetail_api::agents::{
    agent::{AgentId, AgentKind, AgentStatus},
    conversation::EntryKind,
};

use crate::engine::{COORDINATOR, Core, InboxEntry, Input};
use crate::inbox::Waiter;
use crate::worktree;
use serde_json::json;

/// The `tool` names of the go-back items older builds raised for a fresh coordinator. No build
/// raises them now (task #38); they are matched here only to expire ones stored in an existing
/// `state.db`.
const LEGACY_KEEP_COORDINATOR: &str = "Keep yesterday's coordinator";
const LEGACY_FRESH_COORDINATOR: &str = "Fresh coordinator started";

/// A directory under the worktrees directory that no agent owns, as the sweep found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Orphan {
    pub(crate) name: String,
    pub(crate) path: std::path::PathBuf,
    /// Device, inode and change time when inspected; `y` removes it only if the path still
    /// names that same directory (an inode alone can be reused by a new one).
    pub(crate) identity: (u64, u64, i64, i64),
    /// For a folder with no `.git`: how many files it holds (shown, since `y` deletes them).
    pub(crate) files: Option<usize>,
}

/// Most files counted in a folder that is not a worktree.
const FILES_COUNTED: usize = 100_000;

impl Orphan {
    /// Looks at a directory (blocking).
    fn look(name: String, path: std::path::PathBuf) -> Orphan {
        let files = (!path.join(".git").exists()).then(|| count_files(&path));
        Orphan {
            identity: Self::identity(&path).unwrap_or_default(),
            name,
            path,
            files,
        }
    }

    fn identity(path: &std::path::Path) -> Option<(u64, u64, i64, i64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path)
            .ok()
            .map(|m| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
    }
}

/// Files under `dir`, not following symlinks, up to [`FILES_COUNTED`].
fn count_files(dir: &std::path::Path) -> usize {
    let mut count = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(entry.path()),
                Ok(_) => count += 1,
                Err(_) => {}
            }
            if count >= FILES_COUNTED {
                return count;
            }
        }
    }
    count
}

/// What `load` found that needs acting on once the UI has its snapshot.
#[derive(Debug, Default)]
pub(crate) struct Restored {
    /// Agents whose turn (or setup) was running when the app stopped, with the status stored.
    pub(crate) cut_off: Vec<(AgentId, AgentStatus)>,
    /// Inbox items never resolved.
    pub(crate) inbox: Vec<InboxItem>,
}

/// `Write a.txt`, `Bash cargo test`: the tool and the one thing it acts on.
fn request_summary(tool: &str, input: &serde_json::Value) -> String {
    let field = |k: &str| input.get(k).and_then(|v| v.as_str());
    let target = field("command")
        .map(one_line)
        .or_else(|| {
            field("file_path").map(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map_or_else(|| p.to_owned(), |n| n.to_string_lossy().into_owned())
            })
        })
        .or_else(|| field("name").map(str::to_owned));
    match target {
        Some(t) => format!("{tool} {t}"),
        None => tool.to_owned(),
    }
}

/// Why a missing worktree could not be confirmed gone.
#[derive(Debug, thiserror::Error)]
enum GoneCheck {
    #[error("the path has no parent directory")]
    NoParent,
    #[error("{0}: {1}")]
    Unreadable(std::path::PathBuf, #[source] std::io::Error),
    #[error(transparent)]
    Git(#[from] crate::worktree::WorktreeError),
}

/// Whether a slice's worktree is really gone: its parent directory reads fine, it is not
/// there, and `git worktree list` in the main checkout does not name it.
fn worktree_gone(repo: &std::path::Path, path: &std::path::Path) -> Result<bool, GoneCheck> {
    let parent = path.parent().ok_or(GoneCheck::NoParent)?;
    std::fs::read_dir(parent).map_err(|e| GoneCheck::Unreadable(parent.to_owned(), e))?;
    if path.exists() {
        return Ok(false);
    }
    let listed = crate::worktree::listed_worktrees(repo)?;
    Ok(!listed.iter().any(|p| p == path))
}

/// Longest command shown in an Activity note.
const COMMAND_MAX: usize = 60;

/// A command's first line, cut to [`COMMAND_MAX`] characters with an ellipsis when it is longer
/// or has more lines.
fn one_line(command: &str) -> String {
    let mut lines = command.trim().lines();
    let first = lines.next().unwrap_or("").trim_end();
    let more = lines.next().is_some();
    if first.chars().count() > COMMAND_MAX {
        let cut: String = first.chars().take(COMMAND_MAX - 1).collect();
        format!("{}…", cut.trim_end())
    } else if more {
        format!("{first} …")
    } else {
        first.to_owned()
    }
}

impl Core {
    /// Acts on what [`Restored`] holds. Runs after the first snapshot, so every change goes out
    /// as an event.
    pub(crate) async fn reconcile(&mut self, restored: Restored) {
        let coordinator_id = AgentId(COORDINATOR.into());
        // Read before anything below adds to its conversation.
        let last_used = self.coordinator_last_used_date();
        if restored
            .cut_off
            .iter()
            .any(|(a, s)| a == &coordinator_id && *s != AgentStatus::SettingUp)
        {
            self.agents.notes_wait_for_user = true;
        }
        for item in restored.inbox {
            match &item.kind {
                InboxKind::Permission { tool, input, .. } => {
                    self.persist(
                        "an expired request",
                        self.db
                            .resolve_inbox(item.id, Some("expired at restart".into())),
                    );
                    // Dovetail's own items: an approval the coordinator was told is `pending`
                    // gets an answer; a worktree question is simply asked again (by the sweep,
                    // or by archiving the slice again).
                    if tool == "start_slice" {
                        let name = input.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                        self.tell_coordinator(format!(
                            "the start of slice {name}, which waited for the user's yes, expired. \
                             There are no new slices any more: call `areas_start_job` without \
                             `area`, and a helper does it, if it is still needed"
                        ));
                        continue;
                    }
                    if tool == START_JOB_PERMISSION {
                        let name = input.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                        self.tell_coordinator(format!(
                            "areas_start_job {name} expired at restart; call it again if still needed"
                        ));
                        continue;
                    }
                    // A hand edit of config.toml that was held: the restart read the file as it
                    // is, so there is nothing left to ask.
                    if tool == CONFIG_CHANGE_PERMISSION
                        && input.get("held").and_then(|h| h.as_bool()) == Some(true)
                    {
                        continue;
                    }
                    // A status proposal's proposer was told `pending`: it gets an answer.
                    if [
                        CLOSE_EFFORT_PERMISSION,
                        REOPEN_EFFORT_PERMISSION,
                        TASK_DONE_PERMISSION,
                        CONFIG_CHANGE_PERMISSION,
                    ]
                    .contains(&tool.as_str())
                    {
                        self.tell_agent(
                            &item.agent,
                            format!("{tool} expired at restart; propose it again if still needed"),
                        );
                        continue;
                    }
                    if tool == REMOVE_WORKTREE_PERMISSION && self.ask_about_copy_again(&item.agent)
                    {
                        continue;
                    }
                    // The lock is checked afresh below, and asked about again if still unclear.
                    if tool == REMOVE_WORKTREE_PERMISSION || tool == RELEASE_TAKEOVER_PERMISSION {
                        continue;
                    }
                    // `settle_builds` asks for the go again.
                    if tool == PLAN_PERMISSION {
                        continue;
                    }
                    // A staged build is offered again by `resume_upgrade` (ADR 0014).
                    if tool == UPGRADE_READY_PERMISSION {
                        continue;
                    }
                    // Legacy go-back items from before task #38 expire quietly.
                    if tool == LEGACY_KEEP_COORDINATOR || tool == LEGACY_FRESH_COORDINATOR {
                        let kept = match input.get("transcript_path").and_then(|v| v.as_str()) {
                            Some(path) => format!("its transcript is kept at {path}"),
                            None => "its transcript is kept".to_owned(),
                        };
                        self.activity(
                            ActivityKind::Lifecycle,
                            Some(&item.agent),
                            format!(
                                "an old 'go back to the previous coordinator' offer was \
                                 cleared; {kept}"
                            ),
                        );
                        continue;
                    }
                    let name = self.name_of(&item.agent);
                    self.activity(
                        ActivityKind::Lifecycle,
                        Some(&item.agent),
                        format!(
                            "{name}: {}: request expired at restart",
                            request_summary(tool, input)
                        ),
                    );
                }
                InboxKind::Question { text } => {
                    let question = text.clone();
                    self.restore_item(item, Waiter::RestoredQuestion { question });
                }
                // The count is brought up to date below: tangents may have been triaged from
                // another project since.
                InboxKind::FinishedTurn { .. }
                | InboxKind::Error { .. }
                | InboxKind::NewTangents { .. } => {
                    self.restore_item(item, Waiter::None);
                }
                // The finding is in `state.db`; the question of where it goes is still open.
                InboxKind::UnfiledFinding { finding, .. } => {
                    let finding = *finding;
                    self.restore_item(item, Waiter::UnfiledFinding { finding });
                }
                // The call returned `pending` and nothing was written: say so, so it is
                // proposed again if still wanted.
                InboxKind::Proposal { kind, text, .. } => {
                    self.persist(
                        "an expired proposal",
                        self.db
                            .resolve_inbox(item.id, Some("expired at restart".into())),
                    );
                    let first = text.lines().next().unwrap_or("");
                    self.tell_coordinator(format!(
                        "research_propose expired at restart: your {} \"{first}\" was not \
                         written; propose it again if still needed",
                        kind.as_str()
                    ));
                }
            }
        }
        for (agent, status) in restored.cut_off {
            if !self.agents.rows.contains_key(&agent) {
                continue;
            }
            // Store the reset status, so the next open does not report it again.
            self.save_agent(&agent);
            // `restore_jobs` goes on with its job, or stops it and says so.
            if self
                .agents
                .rows
                .get(&agent)
                .is_some_and(|r| matches!(r.agent.kind, AgentKind::Area | AgentKind::Reviewer))
            {
                continue;
            }
            let name = self.name_of(&agent);
            let text = if status == AgentStatus::SettingUp {
                format!(
                    "{name}'s setup was cut off by a restart; close it, and start a helper on its work"
                )
            } else {
                let prompt = self.last_prompt(&agent);
                match prompt {
                    Some(p) => {
                        format!("{name}'s turn was cut off by a restart\n\nLast prompt: {p}")
                    }
                    None => format!("{name}'s turn was cut off by a restart"),
                }
            };
            self.raise(&agent, InboxKind::Error { text }, Waiter::None);
        }
        // Tangents waiting for triage, on the first open of a day (ADR 0017, ADR 0012).
        self.refresh_new_tangents().await;
        self.morning_tangents(last_used).await;
        // Locks left by a crash, before anything can start a session (M14).
        self.reconcile_locks();
        self.sweep().await;
        self.restore_jobs();
        self.settle_builds().await;
        self.profile_notices();
        let ids: Vec<AgentId> = self.agents.rows.keys().cloned().collect();
        for id in &ids {
            self.refresh_status(id);
        }
        // The coordinator comes back at once; its turn is not continued (no input is sent).
        let coordinator = AgentId(COORDINATOR.into());
        let has_run = self
            .agents
            .rows
            .get(&coordinator)
            .is_some_and(|r| r.transcript_path.is_some());
        let coord_driver = self
            .agents
            .rows
            .get(&coordinator)
            .map_or(dovetail_api::agents::model::DriverKind::Claude, |r| {
                r.agent.driver
            });
        // One still taken over waits: Needs you says why.
        if has_run
            && (coord_driver == dovetail_api::agents::model::DriverKind::Agy
                || self.sessions.claude.is_ok())
            && !self.locked(&coordinator)
        {
            self.start_coordinator().await;
        }
    }

    /// Says in Needs you when the project's Claude profile cannot be used, or when it changed
    /// since sessions were recorded (ADR 0009). The change is told once: the coordinator, which
    /// comes back at open, is one of those sessions, and its relaunch records the new profile.
    fn profile_notices(&mut self) {
        let coordinator = AgentId(COORDINATOR.into());
        let home = match &self.sessions.claude {
            Ok(home) => home.clone(),
            Err(_) => {
                self.profile_error_notice();
                return;
            }
        };
        let moved = |r: &crate::storage::AgentRow| {
            r.agent.driver == dovetail_api::agents::model::DriverKind::Claude
                && r.agent.kind.is_session()
                && r.transcript_path.is_some()
                && !crate::profile::same_dir(
                    &r.claude_home
                        .clone()
                        .unwrap_or_else(crate::profile::default_dir),
                    &home.dir,
                )
        };
        if !self.agents.rows.get(&coordinator).is_some_and(moved) {
            return;
        }
        let count = self.agents.rows.values().filter(|r| moved(r)).count();
        let sessions = if count == 1 {
            "1 session was".to_owned()
        } else {
            format!("{count} sessions were")
        };
        let text = format!(
            "This project now runs under Claude profile {}. {sessions} recorded under another \
             profile and will start fresh, not resume. Tasks, decisions and worktrees are kept.",
            home.label()
        );
        self.raise(&coordinator, InboxKind::Error { text }, Waiter::None);
    }

    /// The one Needs-you error for a profile that cannot be used, unless it is already open (from
    /// an earlier open, or raised at `:project add`).
    pub(crate) fn profile_error_notice(&mut self) {
        let Err(e) = &self.sessions.claude else {
            return;
        };
        let text = format!("Sessions cannot start: {e}");
        let open = self
            .activity
            .inbox
            .values()
            .any(|p| matches!(&p.item.kind, InboxKind::Error { text: t } if *t == text));
        if !open {
            let coordinator = AgentId(COORDINATOR.into());
            self.raise(&coordinator, InboxKind::Error { text }, Waiter::None);
        }
    }

    /// The stale-state sweep (decision 4 of 2026-11-06).
    async fn sweep(&mut self) {
        // Only worktrees are swept, and a research project has none: no git calls.
        if self.tracking.project.is_research() {
            return;
        }
        let missing: Vec<(AgentId, String, std::path::PathBuf)> = self
            .agents
            .rows
            .values()
            // A code copy that is gone is made again for its job (`agents::area`).
            .filter(|r| r.agent.kind == AgentKind::Slice)
            .filter_map(|r| {
                let w = r.agent.worktree.as_ref()?;
                (!w.path.exists())
                    .then(|| (r.agent.id.clone(), r.agent.name.clone(), w.path.clone()))
            })
            .collect();
        for (agent, name, path) in missing {
            let Some(repo) = self.repo_of(&agent).map(|r| r.path) else {
                tracing::warn!(slice = %name, "its repo is no longer in the project; kept");
                continue;
            };
            // One failed `exists()` is not proof: archive only when the parent directory reads
            // fine and git no longer lists the worktree either.
            match worktree_gone(&repo, &path) {
                Ok(true) => {
                    self.closed(&agent);
                    self.activity(
                        ActivityKind::Lifecycle,
                        None,
                        format!("slice {name} archived: its worktree is gone"),
                    );
                }
                Ok(false) => {
                    tracing::warn!(slice = %name, "worktree missing on disk but listed by git; kept")
                }
                Err(why) => {
                    tracing::warn!(slice = %name, "could not check its worktree ({why}); kept")
                }
            }
        }

        let key = self.tracking.project.key().to_owned();
        // Where worktrees live: each repo's `.worktrees/` (ADR 0034), and the data folder for
        // those made before it (`false`: everything there is Dovetail's).
        let mut dirs: Vec<(std::path::PathBuf, bool)> = self
            .tracking
            .project
            .repos()
            .into_iter()
            .filter(|r| !r.git_common_dir.as_os_str().is_empty())
            .map(|r| (r.path.join(worktree::WORKTREES_DIR), true))
            .collect();
        dirs.push((self.paths.worktrees(&key), false));
        let entries: Vec<(std::fs::DirEntry, bool)> = dirs
            .iter()
            .filter_map(|(dir, in_repo)| Some((std::fs::read_dir(dir).ok()?, *in_repo)))
            .flat_map(|(entries, in_repo)| entries.flatten().map(move |e| (e, in_repo)))
            .collect();
        if entries.is_empty() {
            return; // no worktrees yet
        }
        let owned: Vec<std::path::PathBuf> = self
            .agents
            .rows
            .values()
            .filter_map(|r| r.agent.worktree.as_ref().map(|w| w.path.clone()))
            .collect();
        let kept = match self.db.kept_worktrees().await {
            Ok(kept) => kept,
            Err(e) => {
                tracing::warn!("reading kept worktrees: {e}");
                return;
            }
        };
        // An orphan belongs to the repo its `.git` file points at; a plain folder to the first.
        let fallback = self.tracking.project.first_repo_path().unwrap_or_default();
        for (entry, in_repo) in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            // The project's code copies stay between jobs, with no agent on them.
            if in_repo && crate::code::copies::is_copy(&name) {
                continue;
            }
            if !path.is_dir() || owned.contains(&path) || kept.contains(&path) {
                continue;
            }
            let paths = self.paths.clone();
            let key = key.clone();
            let fallback = fallback.clone();
            let inputs = self.inputs.clone();
            tokio::task::spawn_blocking(move || {
                let repo = worktree::main_checkout(&path).unwrap_or(fallback);
                let found = Orphan::look(name, path);
                let result = worktree::inspect(&paths, &key, &found.name, &found.path, &repo);
                // In a repo's `.worktrees/` only Dovetail's own count: a git worktree whose
                // `dovetail/<name>` branch exists. Anything else there is the user's.
                let ours = found.files.is_none() && matches!(&result, Ok(r) if r.branch_exists);
                if in_repo && !ours {
                    return;
                }
                let _ = inputs.send(Input::OrphanInspected { found, result });
            });
        }
    }

    /// The agent id an unowned worktree's item is filed under (no agent owns it).
    fn orphan_agent(name: &str) -> AgentId {
        AgentId(format!("worktree:{name}"))
    }

    pub(crate) fn on_orphan(
        &mut self,
        found: Orphan,
        result: Result<worktree::Inspection, worktree::WorktreeError>,
    ) {
        match result {
            Ok(report) => {
                let mut input = json!({
                    "worktree": found.path,
                    "branch": worktree::branch_name(&found.name),
                    "uncommitted": report.uncommitted,
                    "unpushed_commits": report.unpushed_commits,
                });
                if let Some(files) = found.files {
                    input["files"] = json!(files);
                }
                let reason = if found.files.is_some() {
                    "no agent owns this folder, and it is not a git worktree"
                } else {
                    "no agent owns this worktree"
                };
                self.raise(
                    &Self::orphan_agent(&found.name),
                    InboxKind::Permission {
                        tool: REMOVE_WORKTREE_PERMISSION.into(),
                        input,
                        reason: Some(reason.into()),
                        suggestions: Vec::new(),
                    },
                    Waiter::RemoveOrphan { found },
                );
            }
            Err(e) => self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "worktree {}: owned by no agent, and could not be inspected: {e}",
                    found.name
                ),
            ),
        }
    }

    /// `y` on an unowned worktree's item. Checked again first: still no owner, and still the
    /// same directory that was inspected.
    pub(crate) fn remove_orphan(&mut self, found: Orphan) {
        let owned = self.agents.rows.values().any(|r| {
            r.agent
                .worktree
                .as_ref()
                .is_some_and(|w| w.path == found.path)
        });
        let same = Orphan::identity(&found.path) == Some(found.identity);
        if owned || !same {
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "worktree {}: changed since Dovetail asked, so it was not removed",
                    found.name
                ),
            );
            return;
        }
        let paths = self.paths.clone();
        let key = self.tracking.project.key().to_owned();
        // Removed through the repo its `.git` file names; a plain folder (no git) through the
        // first repo. With neither, it fails loudly rather than run git somewhere unknown.
        let fallback = self.tracking.project.first_repo_path();
        let inputs = self.inputs.clone();
        let name = found.name;
        tokio::task::spawn_blocking(move || {
            let repo = match (worktree::main_checkout(&found.path), fallback) {
                (Ok(repo), _) => Ok(repo),
                (Err(_), Some(first)) if found.files.is_some() => Ok(first),
                (Err(e), _) => Err(e),
            };
            let result = repo
                .and_then(|repo| worktree::remove(&paths, &key, &name, &found.path, &repo, true));
            let _ = inputs.send(Input::OrphanRemoved { name, result });
        });
    }

    pub(crate) fn on_orphan_removed(
        &mut self,
        name: String,
        result: Result<(), worktree::WorktreeError>,
    ) {
        let text = match result {
            Ok(()) => format!("worktree {name} removed"),
            Err(e) => format!("worktree {name}: removing it failed: {e}"),
        };
        self.activity(ActivityKind::Lifecycle, None, text);
    }

    /// `d` on an unowned worktree's item: keep it, and never ask again.
    pub(crate) fn keep_orphan(&mut self, found: Orphan) {
        self.persist("a kept worktree", self.db.keep_worktree(found.path.clone()));
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!(
                "worktree {} kept; Dovetail will not ask about it again",
                found.name
            ),
        );
    }

    /// Puts an item read from storage back in Needs you, as it was.
    fn restore_item(&mut self, item: InboxItem, waiter: Waiter) {
        self.emit(Event::Inbox(InboxEvent::Upserted(item.clone())));
        let agent = item.agent.clone();
        self.activity
            .inbox
            .insert(item.id, InboxEntry { item, waiter });
        self.refresh_status(&agent);
    }

    /// The agent's most recent prompt from the user, as shown in its conversation.
    fn last_prompt(&self, agent: &AgentId) -> Option<String> {
        self.agents
            .tails
            .get(agent)?
            .entries
            .iter()
            .rev()
            .find(|e| e.kind == EntryKind::User)
            .map(|e| e.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_requests_name_the_tool_and_its_target() {
        assert_eq!(
            request_summary("Write", &json!({"file_path": "/w/a.txt", "content": "x"})),
            "Write a.txt"
        );
        assert_eq!(
            request_summary("Bash", &json!({"command": "cargo test"})),
            "Bash cargo test"
        );
        assert_eq!(
            request_summary("Bash", &json!({"command": "cd x &&\n  cargo test"})),
            "Bash cd x && …"
        );
        let long = request_summary("Bash", &json!({"command": "x".repeat(200)}));
        assert_eq!(long.chars().count(), "Bash ".len() + COMMAND_MAX);
        assert!(long.ends_with('…'));
    }
}
