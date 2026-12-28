//! Opt-in effort lead sessions (ADR 0035, D53/D54).
//!
//! Any open effort (other than [`UNSORTED_EFFORT`]) may opt into a dedicated effort lead session
//! running in the project's coordinator folder with every repo attached (`--add-dir`), full
//! coordination tools, and a priming prompt carrying the effort's goal, criteria, `WhereWasI`,
//! open tasks, and recent decisions.

use dovetail_api::activity::ActivityKind;
use dovetail_api::agents::{
    agent::{AgentId, AgentKind, AgentStatus, PermissionMode},
    conversation::EntryKind,
};
use dovetail_api::tracking::{
    decision::Decision,
    effort::{CriterionState, Effort, EffortId, EffortKind, EffortStatus, UNSORTED_EFFORT},
    task::{Task, TaskStatus},
};

use crate::engine::{COORDINATOR, Core, new_agent};
use crate::storage::{AgentRow, now_ms};

/// Maximum number of recent task decisions included in the priming prompt.
const MAX_PRIMED_DECISIONS: usize = 10;

impl Core {
    /// Returns the active (non-`Done`) effort lead for `effort`, if one exists.
    pub(crate) fn active_effort_lead(&self, effort: EffortId) -> Option<AgentId> {
        self.agents
            .rows
            .values()
            .find(|r| {
                r.agent.kind == AgentKind::EffortLead
                    && r.agent.effort_id == Some(effort)
                    && r.agent.status != AgentStatus::Done
            })
            .map(|r| r.agent.id.clone())
    }

    /// Starts an opt-in effort lead session for `effort` and sends it its priming prompt.
    pub(crate) async fn start_effort_lead(&mut self, effort_id: EffortId, brief: Option<String>) {
        if effort_id == UNSORTED_EFFORT {
            self.fail("cannot start an effort lead for Unsorted");
            return;
        }
        let Some(effort) = self.tracking.efforts.get(&effort_id).cloned() else {
            self.fail(format!("no effort {}", effort_id.0));
            return;
        };
        if effort.status != EffortStatus::Open {
            self.fail(format!("effort {} is closed", effort.name));
            return;
        }
        if self.active_effort_lead(effort_id).is_some() {
            self.fail(format!(
                "effort {} already has an active effort lead",
                effort.name
            ));
            return;
        }

        let name = format!("effort-{}", effort.name);
        let id = AgentId(name.clone());
        let mut agent = new_agent(id.clone(), name.clone(), AgentKind::EffortLead, None);
        agent.effort_id = Some(effort_id);
        agent.permission_mode = PermissionMode::Auto;
        let row = AgentRow {
            agent,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            transcript_path: None,
            task_list_id: Some(self.task_list_id(None, &name)),
            created_ms: now_ms(),
            tool_use_id: None,
            claude_home: None,
            takeover: None,
            model_choice: None,
            repo: None,
        };
        self.agents.rows.insert(id.clone(), row);
        self.tracking.effort_tags.insert(id.clone(), effort_id);
        self.save_agent(&id);

        let cwd = self.tracking.project.coordinator_folder(&self.paths);
        if let Err(e) = self.launch(&id, cwd, None) {
            self.tracking.effort_tags.remove(&id);
            self.closed(&id);
            self.fail(e);
            return;
        }
        self.activity(
            ActivityKind::Lifecycle,
            Some(&id),
            format!("effort lead {name} started"),
        );

        let open_tasks: Vec<Task> = self
            .db
            .load_tasks()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|t| {
                t.effort == effort_id
                    && matches!(
                        t.status,
                        TaskStatus::Todo | TaskStatus::InProgress | TaskStatus::Review
                    )
            })
            .collect();

        let mut decisions: Vec<Decision> = Vec::new();
        for task in &open_tasks {
            if let Ok(list) = self.db.task_decisions(task.id).await {
                decisions.extend(list);
            }
        }
        decisions.sort_by_key(|d| d.id.0);
        if decisions.len() > MAX_PRIMED_DECISIONS {
            let start = decisions.len() - MAX_PRIMED_DECISIONS;
            decisions.drain(..start);
        }

        let coordinator_session = self.session_name(COORDINATOR);
        let prompt = priming_prompt(
            &effort,
            &open_tasks,
            &decisions,
            &coordinator_session,
            brief.as_deref(),
        );
        if let Err(e) = self.send_text(
            &id,
            &prompt,
            EntryKind::ToAgent,
            format!("Dovetail: {prompt}"),
        ) {
            self.fail(e);
        }
    }
}

/// Formats the priming prompt sent to a newly started effort lead.
pub(crate) fn priming_prompt(
    effort: &Effort,
    open_tasks: &[Task],
    decisions: &[Decision],
    coordinator_session: &str,
    brief: Option<&str>,
) -> String {
    let kind = effort_kind_word(effort.kind);
    let goal = if effort.question_or_goal.trim().is_empty() {
        "(none set)"
    } else {
        effort.question_or_goal.trim()
    };

    let mut out = format!(
        "You are the effort lead for `{}` ({kind}).\n\
         Project coordinator session: `{coordinator_session}`.\n\n\
         ## Goal\n\n{goal}\n",
        effort.name
    );

    if !effort.criteria.is_empty() {
        out.push_str("\n## Acceptance criteria\n\n");
        for c in &effort.criteria {
            let state = match c.state {
                CriterionState::Open => "open",
                CriterionState::Claimed => "claimed",
                CriterionState::Met => "met",
            };
            let evidence = c
                .evidence
                .as_deref()
                .filter(|e| !e.trim().is_empty())
                .map(|e| format!(" — evidence: {}", e.trim()))
                .unwrap_or_default();
            out.push_str(&format!("- C{} [{state}] {}{evidence}\n", c.id.0, c.text));
        }
    }

    let w = &effort.where_was_i;
    if !w.last_done.trim().is_empty()
        || !w.waits_on_you.trim().is_empty()
        || !w.next_step.trim().is_empty()
    {
        out.push_str("\n## Where was I\n\n");
        if !w.last_done.trim().is_empty() {
            out.push_str(&format!("- Last done: {}\n", w.last_done.trim()));
        }
        if !w.waits_on_you.trim().is_empty() {
            out.push_str(&format!("- Waits on you: {}\n", w.waits_on_you.trim()));
        }
        if !w.next_step.trim().is_empty() {
            out.push_str(&format!("- Next step: {}\n", w.next_step.trim()));
        }
    }

    out.push_str("\n## Open tasks\n\n");
    if open_tasks.is_empty() {
        out.push_str("No open tasks.\n");
    } else {
        for task in open_tasks {
            let status = match task.status {
                TaskStatus::Todo => "todo",
                TaskStatus::InProgress => "in progress",
                TaskStatus::Review => "review",
                TaskStatus::Done => "done",
                TaskStatus::Archived => "archived",
            };
            out.push_str(&format!("- #{} [{status}] {}\n", task.id.0, task.title));
        }
    }

    if !decisions.is_empty() {
        out.push_str("\n## Recent decisions\n\n");
        for d in decisions {
            let why = d
                .why
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!(" ({})", s.trim()))
                .unwrap_or_default();
            out.push_str(&format!(
                "- D{} (task #{}): {}{why}\n",
                d.id.0, d.task.0, d.text
            ));
        }
    }

    if let Some(brief) = brief.map(str::trim).filter(|b| !b.is_empty()) {
        out.push_str(&format!("\n## User brief\n\n{brief}\n"));
    } else {
        out.push_str(
            "\nRead this context, check anything you need to, then tell the user in a few lines \
             what you would pick up first. Start no work until they answer.\n",
        );
    }

    out
}

fn effort_kind_word(kind: EffortKind) -> &'static str {
    match kind {
        EffortKind::Feature => "feature",
        EffortKind::Fix => "fix",
        EffortKind::Cleanup => "cleanup",
        EffortKind::Research => "research",
        EffortKind::Experiment => "experiment",
    }
}
