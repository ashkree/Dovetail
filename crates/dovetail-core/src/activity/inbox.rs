//! Needs you: raising inbox items and acting on their answers (M7, M9).
//!
//! Each item remembers what waits on it ([`Waiter`]): a held permission request in a session, an
//! `core_ask_user` question whose answer goes to the agent as a message, a `project_start_slice` call waiting
//! for approval, or a worktree removal waiting for confirmation. Answers go straight to whatever waits, so one held item never blocks
//! another (stream rule 3).

use dovetail_api::Event;
use dovetail_api::activity::{
    ActivityKind,
    inbox::{
        InboxEvent, InboxId, InboxItem, InboxKind, PermissionAnswer, QuestionAnswer,
        QuestionOption, RuleSuggestion, TASK_DONE_PERMISSION, about_question, clean_title,
        numbered_options, shown_answers,
    },
};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::agents::conversation::Attachment;
use dovetail_api::tracking::{effort::EffortId, task::TaskId};
use dovetail_driver::{ControlAnswer, ControlId, PermissionRequest};
use dovetail_tools::{
    SocketResponseBody,
    report::{AddOption, WithdrawQuestion},
};
use serde_json::Value;

use crate::engine::{Core, InboxEntry};
use crate::mcp::tools::{error, ok};
use crate::sessions::SessionError;
use crate::slice::{SliceRequest, SliceStart};
use crate::storage::now_ms;

/// What waits on an inbox item's answer.
pub(crate) enum Waiter {
    /// Nothing: a finished turn or an error, only acknowledged.
    None,
    /// A `can_use_tool` request held by the session.
    Control {
        control: ControlId,
        /// The rules Claude Code offered, as sent, for "always allow".
        suggestions: Vec<Value>,
    },
    /// A `core_ask_user` question: it never blocks, and the answer goes to the session as a message
    /// (ADR 0007).
    Question { question: String },
    /// A `project_start_slice` waiting for approval; the call already returned `pending`, and the
    /// answer goes to the coordinator as a message (ADR 0004).
    StartSlice { request: SliceRequest },
    /// An `areas_start_job` waiting for approval, answered like [`Waiter::StartSlice`].
    StartJob {
        request: crate::agents::area::JobRequest,
    },
    /// A build's plan (ADR 0040): `y` is the user's go, `d` asks for a change.
    Plan {
        effort: dovetail_api::effort::EffortId,
        build: dovetail_api::effort::BuildId,
    },
    /// Unsaved work in the code copy a job needs: `y` removes it, `d` keeps it and the job
    /// waits.
    DiscardCopy { job: dovetail_api::area::JobId },
    /// A slice archive waiting for confirmation that unsaved work may go.
    RemoveWorktree,
    /// A `core_ask_user` question from before a restart: its call is gone, so the answer goes to
    /// the agent as a normal message (M10, decided 2026-11-06).
    RestoredQuestion { question: String },
    /// A worktree no agent owns, found by the sweep on open (M10): `y` removes it, `d` keeps
    /// it for good.
    RemoveOrphan {
        found: crate::sessions::restore::Orphan,
    },
    /// A take-over lock left by a crash whose native run cannot be checked (M14): `y` releases
    /// it, `d` keeps it.
    ReleaseLock,
    /// A staged upgrade (ADR 0014): `y` restarts once every agent is idle, `d` keeps the build
    /// for the next ordinary quit.
    UpgradeReady,
    /// A `research_propose` call (ADR 0015): the call already returned `pending`; `y` writes
    /// it, `d` drops it, and the coordinator gets a message either way.
    Proposal,
    /// A proposal to close or reopen an effort (`efforts_propose_close`, or the offer after its
    /// last criterion is approved): `y` changes the status, `d` leaves it, and the proposer gets
    /// a message either way.
    /// `others` are later proposers of the same change, told the answer too.
    EffortStatus {
        effort: EffortId,
        reopen: bool,
        others: Vec<AgentId>,
    },
    /// A `tasks_propose_done` call: `y` marks the task done, `d` leaves it, and the proposer
    /// gets a message either way.
    /// `others` are later proposers, told the answer too.
    TaskDone { task: TaskId, others: Vec<AgentId> },
    /// An unfiled coordinator finding (stored in `state.db` with no task): `y` files it under a
    /// task the user picks ([`dovetail_api::research::ResearchCommand::FileUnfiled`]), `d` deletes it.
    UnfiledFinding { finding: i64 },
    /// A `config_propose` call (task #59): `y` writes the changes to `config.toml` and reloads
    /// it, `d` leaves the file, and the proposer gets a message either way.
    ConfigChange {
        changes: Vec<dovetail_tools::config::ConfigChange>,
        /// Why, as proposed: asked again if the file changes before `y`.
        why: String,
        /// The diff and warnings the user was shown; `y` writes only if they still hold.
        diff: String,
        cautions: Vec<crate::settings::edit::Caution>,
    },
    /// A `config_propose` call for a pipeline file (ADR 0040).
    PipelineChange {
        proposal: dovetail_tools::config::ProposeConfig,
        /// What the user was shown; `y` writes only if it still holds.
        diff: String,
    },
    /// A hand edit of `config.toml` that changes sensitive settings (task #59): `y` applies
    /// them live, `d` leaves them for the next restart.
    ConfigHeld,
}

impl Waiter {
    /// Proposers after the first, for a status proposal.
    pub(crate) fn other_proposers(&self) -> Vec<AgentId> {
        match self {
            Waiter::EffortStatus { others, .. } | Waiter::TaskDone { others, .. } => others.clone(),
            _ => Vec::new(),
        }
    }

    /// Whether the agent is held until the answer (it shows as needing you).
    pub(crate) fn holds_agent(&self) -> bool {
        matches!(self, Waiter::Control { .. })
    }
}

/// A suggestion in words for the inbox hint: the rule text for `addRules`
/// (`Bash(cargo test:*)`), `switch to acceptEdits` for `setMode`, `add directory /x` for
/// `addDirectories`; never a bare type name (live check 2026-11-06).
fn suggestion_label(raw: &Value) -> String {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let list = |key: &str| -> Vec<String> {
        raw.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let rules: Vec<String> = raw
        .get("rules")
        .and_then(Value::as_array)
        .map(|rules| {
            rules
                .iter()
                .map(|r| {
                    let tool = text(r, "toolName").unwrap_or_else(|| "a tool".into());
                    match text(r, "ruleContent") {
                        Some(content) => format!("{tool}({content})"),
                        None => tool,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let kind = text(raw, "type").unwrap_or_default();
    match kind.as_str() {
        "setMode" => match text(raw, "mode").as_deref() {
            Some("default") => "switch to manual mode".into(),
            Some(mode) => format!("switch to {mode}"),
            None => "switch permission mode".into(),
        },
        "addDirectories" => format!("add directory {}", list("directories").join(", ")),
        "removeDirectories" => format!("remove directory {}", list("directories").join(", ")),
        _ if !rules.is_empty() => rules.join(", "),
        _ => {
            // An unknown kind: its name in words (`someNewKind` → `some new kind`).
            let mut words = String::new();
            for c in kind.chars() {
                if c.is_uppercase() && !words.is_empty() {
                    words.push(' ');
                }
                words.extend(c.to_lowercase());
            }
            if words.is_empty() {
                "the offered rule".into()
            } else {
                words
            }
        }
    }
}

/// A suggestion as Dovetail sends it back: kept for this session only, because any other
/// destination (`localSettings`, `projectSettings`) writes into the repo, and nothing may.
fn session_only(mut raw: Value) -> Value {
    if let Some(obj) = raw.as_object_mut()
        && obj.contains_key("destination")
    {
        obj.insert("destination".into(), Value::String("session".into()));
    }
    raw
}

impl Core {
    /// Puts an item in Needs you, stores it, and updates the agent's status.
    pub(crate) fn raise(&mut self, agent: &AgentId, kind: InboxKind, waiter: Waiter) -> InboxId {
        self.raise_titled(agent, kind, waiter, None)
    }

    /// [`raise`](Self::raise) with the short title the raising agent wrote (task #69); it is
    /// cleaned with [`clean_title`].
    pub(crate) fn raise_titled(
        &mut self,
        agent: &AgentId,
        kind: InboxKind,
        waiter: Waiter,
        title: Option<&str>,
    ) -> InboxId {
        self.raise_item(agent, kind, waiter, |item| item.title = clean_title(title))
    }

    /// A question for the user: an item in Needs you, with the answers it offers and the round
    /// it is part of.
    pub(crate) fn raise_question(
        &mut self,
        agent: &AgentId,
        question: String,
        title: Option<&str>,
        options: Vec<QuestionOption>,
        round: Option<InboxId>,
    ) -> InboxId {
        let kind = InboxKind::Question {
            text: question.clone(),
        };
        self.raise_item(agent, kind, Waiter::Question { question }, |item| {
            item.title = clean_title(title);
            item.options = options;
            item.round = round;
        })
    }

    fn raise_item(
        &mut self,
        agent: &AgentId,
        kind: InboxKind,
        waiter: Waiter,
        fill: impl FnOnce(&mut InboxItem),
    ) -> InboxId {
        let mut item = InboxItem {
            id: InboxId(self.activity.next_inbox),
            agent: agent.clone(),
            at_ms: now_ms(),
            kind,
            title: None,
            options: Vec::new(),
            round: None,
        };
        fill(&mut item);
        self.activity.next_inbox += 1;
        let id = item.id;
        self.persist("an inbox item", self.db.insert_inbox(item.clone()));
        self.emit(Event::Inbox(InboxEvent::Upserted(item.clone())));
        self.activity.inbox.insert(id, InboxEntry { item, waiter });
        self.refresh_status(agent);
        id
    }

    /// Takes an item out of Needs you. The caller acts on its waiter.
    pub(crate) fn resolve(&mut self, id: InboxId, answer: Option<String>) -> Option<InboxEntry> {
        let entry = self.activity.inbox.remove(&id)?;
        self.persist("an inbox answer", self.db.resolve_inbox(id, answer));
        self.emit(Event::Inbox(InboxEvent::Resolved { id }));
        self.refresh_status(&entry.item.agent);
        Some(entry)
    }

    /// The agent's turn ended: at most one such item per agent, the newest (ADR 0001).
    pub(crate) fn finished_turn(&mut self, agent: &AgentId, preview: String) {
        let old: Vec<InboxId> = self
            .activity
            .inbox
            .values()
            .filter(|p| {
                &p.item.agent == agent && matches!(p.item.kind, InboxKind::FinishedTurn { .. })
            })
            .map(|p| p.item.id)
            .collect();
        for id in old {
            self.resolve(id, None);
        }
        // Reading mode's Ask answers in the column the user asked in (ADR 0018).
        let ask = self
            .agents
            .rows
            .get(agent)
            .is_some_and(|r| r.agent.kind == dovetail_api::agents::agent::AgentKind::Ask);
        if ask {
            return;
        }
        self.raise(agent, InboxKind::FinishedTurn { preview }, Waiter::None);
    }

    pub(crate) fn permission_request(&mut self, agent: &AgentId, request: PermissionRequest) {
        let suggestions = request
            .suggestions
            .iter()
            .map(|raw| RuleSuggestion {
                label: suggestion_label(raw),
                raw: raw.clone(),
            })
            .collect();
        let mut reason = request.decision_reason.or(request.description);
        if let Some(sub) = &request.agent_id {
            // M11 attributes it to the subagent's own node.
            reason = Some(format!(
                "from subagent {sub}{}",
                reason.map(|r| format!(": {r}")).unwrap_or_default()
            ));
        }
        let kind = InboxKind::Permission {
            tool: request.display_name.unwrap_or(request.tool_name),
            input: request.input,
            reason,
            suggestions,
        };
        self.raise(
            agent,
            kind,
            Waiter::Control {
                control: request.id,
                suggestions: request.suggestions,
            },
        );
    }

    /// Claude Code withdrew a request (`control_cancel_request`).
    pub(crate) fn permission_cancelled(&mut self, agent: &AgentId, control: &ControlId) {
        let found = self.activity.inbox.values().find_map(|p| match &p.waiter {
            Waiter::Control { control: c, .. } if &p.item.agent == agent && c == control => {
                Some(p.item.id)
            }
            _ => None,
        });
        if let Some(id) = found {
            self.resolve(id, Some("cancelled".into()));
        }
    }

    /// A session ended: its held requests can no longer be answered.
    pub(crate) fn drop_session_items(&mut self, agent: &AgentId) {
        let held: Vec<InboxId> = self
            .activity
            .inbox
            .values()
            .filter(|p| &p.item.agent == agent && matches!(p.waiter, Waiter::Control { .. }))
            .map(|p| p.item.id)
            .collect();
        for id in held {
            self.resolve(id, Some("session ended".into()));
        }
    }

    /// `y`, `A`, `d`, `D` on a Permission item.
    pub(crate) async fn answer_permission(&mut self, id: InboxId, answer: PermissionAnswer) {
        let Some(entry) = self.activity.inbox.get(&id) else {
            self.fail(format!("no inbox item {}", id.0));
            return;
        };
        // A research proposal is answered with the same `y` and `d` (ADR 0015).
        if matches!(entry.waiter, Waiter::Proposal) {
            self.answer_proposal(id, answer).await;
            return;
        }
        if matches!(
            entry.waiter,
            Waiter::EffortStatus { .. } | Waiter::TaskDone { .. }
        ) {
            self.answer_status_proposal(id, answer).await;
            return;
        }
        if matches!(
            entry.waiter,
            Waiter::ConfigChange { .. } | Waiter::PipelineChange { .. } | Waiter::ConfigHeld
        ) {
            self.answer_config_proposal(id, answer).await;
            return;
        }
        if !matches!(entry.item.kind, InboxKind::Permission { .. }) {
            self.fail("that item is not a permission request");
            return;
        }
        // `y` on an upgrade keeps the item while it waits for the agents to go idle.
        if matches!(entry.waiter, Waiter::UpgradeReady) {
            self.answer_upgrade(id, answer);
            return;
        }
        let label = match &answer {
            PermissionAnswer::Allow => "allowed".to_owned(),
            PermissionAnswer::AllowAlways => "always allowed".to_owned(),
            PermissionAnswer::Deny { message } => {
                format!(
                    "denied{}",
                    message
                        .as_ref()
                        .map(|m| format!(": {m}"))
                        .unwrap_or_default()
                )
            }
        };
        let tool = match &self.activity.inbox[&id].item.kind {
            InboxKind::Permission { tool, .. } => tool.clone(),
            _ => String::new(),
        };
        let Some(entry) = self.resolve(id, Some(label.clone())) else {
            return;
        };
        let agent = entry.item.agent.clone();
        self.activity(
            ActivityKind::Permission,
            Some(&agent),
            format!("{tool}: {}", label.lines().next().unwrap_or_default()),
        );
        match entry.waiter {
            Waiter::Control {
                control,
                suggestions,
            } => {
                let reply = match answer {
                    PermissionAnswer::Allow => ControlAnswer::allow(),
                    PermissionAnswer::AllowAlways if suggestions.is_empty() => {
                        self.notice(&agent, "No rule was offered; allowed once");
                        ControlAnswer::allow()
                    }
                    PermissionAnswer::AllowAlways => ControlAnswer::allow_with_rules(
                        suggestions.into_iter().map(session_only).collect(),
                    ),
                    PermissionAnswer::Deny { message } => {
                        let text = message
                            .clone()
                            .unwrap_or_else(|| "The user denied this.".into());
                        self.notice(
                            &agent,
                            match message {
                                Some(m) => format!("Denied: {m}"),
                                None => "Denied".into(),
                            },
                        );
                        ControlAnswer::deny(text)
                    }
                };
                let sent = match self.sessions.live.get(&agent) {
                    Some(live) => live
                        .session
                        .answer_control(control, reply)
                        .map_err(|e| e.to_string()),
                    None => Err("the session has ended".into()),
                };
                if let Err(message) = sent {
                    self.fail(message);
                }
            }
            Waiter::StartSlice { request } => {
                let name = request.name.clone();
                let text = match answer {
                    PermissionAnswer::Deny { message } => {
                        let why = message.map(|m| format!(": {m}")).unwrap_or_default();
                        format!("project_start_slice {name} denied by the user{why}")
                    }
                    _ => match self.request_slice(request).await {
                        Ok(SliceStart::Started(_)) => format!(
                            "project_start_slice {name} approved: it is setting up; wait for \"slice \
                             {name} ready\" before you message it"
                        ),
                        Ok(SliceStart::Queued(_)) => format!(
                            "project_start_slice {name} approved and queued: the maximum number of \
                             slices is running; it starts when one is archived"
                        ),
                        Err(e) => {
                            self.fail(format!("slice {name} could not start: {e}"));
                            format!(
                                "project_start_slice {name} approved, but it could not start: {e}"
                            )
                        }
                    },
                };
                self.tell_coordinator(text);
            }
            Waiter::StartJob { request } => {
                let denied = match answer {
                    PermissionAnswer::Deny { message } => {
                        Some(message.map(|m| format!(": {m}")).unwrap_or_default())
                    }
                    _ => None,
                };
                self.answer_start_job(request, denied).await;
            }
            Waiter::Plan { build, .. } => self.answer_plan(build, answer).await,
            Waiter::DiscardCopy { job } => {
                let keep = matches!(answer, PermissionAnswer::Deny { .. });
                self.answer_discard_copy(job, !keep);
            }
            Waiter::RemoveWorktree => match answer {
                PermissionAnswer::Deny { .. } => self.keep_slice(&agent),
                _ => self.remove_worktree(&agent, true),
            },
            Waiter::RemoveOrphan { found } => match answer {
                PermissionAnswer::Deny { .. } => self.keep_orphan(found),
                _ => self.remove_orphan(found),
            },
            Waiter::ReleaseLock => match answer {
                // Kept: it is checked again before the next start.
                PermissionAnswer::Deny { .. } => {}
                _ => self.release_lock(&agent),
            },
            _ => {}
        }
        self.refresh_status(&agent);
    }

    /// `r` on a Question item (or any item: B22 sends a normal message to its agent).
    pub(crate) async fn answer_question(&mut self, id: InboxId, text: String) {
        let Some(entry) = self.activity.inbox.get(&id) else {
            self.fail(format!("no inbox item {}", id.0));
            return;
        };
        if matches!(entry.item.kind, InboxKind::Permission { .. }) {
            self.fail("that item is a permission request: y or d");
            return;
        }
        if matches!(
            entry.waiter,
            Waiter::Question { .. } | Waiter::RestoredQuestion { .. }
        ) {
            self.answer_questions(vec![QuestionAnswer { item: id, text }]);
            return;
        }
        // The answer goes to the session, which cannot take it while native has it (M14):
        // refused before the item leaves Needs you, so it can be answered later.
        let agent = entry.item.agent.clone();
        if self.locked(&agent) {
            self.fail(SessionError::TakenOver(self.name_of(&agent)));
            return;
        }
        let Some(entry) = self.resolve(id, Some(text.clone())) else {
            return;
        };
        let agent = entry.item.agent;
        // An answer continues the thread the agent is on: it keeps the agent's tag.
        let effort = self.tracking.effort_tags.get(&agent).copied();
        self.prompt(&agent, text, Vec::new(), effort).await;
    }

    /// Sends one agent the answers to questions it asked, as one message. The chat shows the
    /// user's own words. Live and restored questions get the same text (M10 decision).
    pub(crate) fn answer_questions(&mut self, answers: Vec<QuestionAnswer>) {
        let mut agent: Option<AgentId> = None;
        // Each question with what the chat calls it.
        let mut asked: Vec<(String, String)> = Vec::new();
        for (at, answer) in answers.iter().enumerate() {
            let Some(entry) = self.activity.inbox.get(&answer.item) else {
                self.fail(
                    "one of those questions was already answered or closed, so nothing was sent",
                );
                return;
            };
            let (Waiter::Question { question } | Waiter::RestoredQuestion { question }) =
                &entry.waiter
            else {
                self.fail("that item is not a question");
                return;
            };
            let problem = if answer.text.trim().is_empty() {
                Some("an answer is empty")
            } else if answers[..at].iter().any(|a| a.item == answer.item) {
                Some("a question is answered twice")
            } else if agent.get_or_insert_with(|| entry.item.agent.clone()) != &entry.item.agent {
                Some("those questions come from different agents")
            } else {
                None
            };
            if let Some(problem) = problem {
                self.fail(problem);
                return;
            }
            asked.push((question.clone(), entry.item.gist().to_owned()));
        }
        let Some(agent) = agent else {
            self.fail("there is no answer to send");
            return;
        };
        if self.locked(&agent) {
            self.fail(SessionError::TakenOver(self.name_of(&agent)));
            return;
        }
        let shown: Vec<(&str, &str)> = asked
            .iter()
            .zip(&answers)
            .map(|((_, gist), a)| (gist.as_str(), a.text.as_str()))
            .collect();
        let shown = shown_answers(&shown);
        let message = if let ([(question, _)], [answer]) = (&asked[..], &answers[..]) {
            format!("Answer to your question '{question}': {}", answer.text)
        } else {
            let lines: Vec<String> = asked
                .iter()
                .zip(&answers)
                .map(|((question, _), a)| format!("- '{question}': {}", a.text))
                .collect();
            format!("Answers to your questions:\n{}", lines.join("\n"))
        };
        // Sent before the questions leave Needs you: a session that will not take it keeps
        // them, with nothing to type again.
        if let Err(problem) = self.say(&agent, message, shown, Vec::new()) {
            self.fail(problem);
            return;
        }
        for answer in answers {
            self.resolve(answer.item, Some(answer.text));
        }
    }

    /// The user's words about an open question, which stays open. The agent that asked gets the
    /// question and its options with them; the chat shows what they are about, and them.
    pub(crate) fn talk_about(&mut self, id: InboxId, text: String, attachments: Vec<Attachment>) {
        let Some(entry) = self.activity.inbox.get(&id) else {
            self.fail(format!("no inbox item {}", id.0));
            return;
        };
        let item = &entry.item;
        let InboxKind::Question { text: question } = &item.kind else {
            self.fail("that item is not a question");
            return;
        };
        if text.trim().is_empty() && attachments.is_empty() {
            self.fail("there is nothing to say about the question");
            return;
        }
        let number = id.0;
        let mut message = format!("About your question {number}, which is still open: {question}");
        if !item.options.is_empty() {
            message.push_str("\n\nIts options:\n");
            message.push_str(&numbered_options(&item.options));
        }
        let words = if text.trim().is_empty() {
            "(the attached images)"
        } else {
            &text
        };
        message.push_str(&format!(
            "\n\nThe user writes: {words}\n\nReply to that. The question stays open until they \
             answer it, so do not act on it yet. If this brings up another answer, add it with \
             `core_add_option` (question {number}): mark `yours` for their idea, `new` for one \
             of yours. If this settles it, take it back with `core_withdraw_question`."
        ));
        let shown = about_question(item.gist(), &text);
        let agent = item.agent.clone();
        if self.locked(&agent) {
            self.fail(SessionError::TakenOver(self.name_of(&agent)));
            return;
        }
        if let Err(problem) = self.say(&agent, message, shown, attachments) {
            self.fail(problem);
        }
    }

    /// `core_add_option`: one more answer on a question the calling agent asked, still open.
    pub(crate) fn handle_add_option_tool(
        &mut self,
        agent: &AgentId,
        add: AddOption,
    ) -> SocketResponseBody {
        let number = add.question.0;
        let item = match self.own_question(agent, add.question) {
            Ok(item) => item,
            Err(refused) => return refused,
        };
        let option = QuestionOption {
            label: add.label,
            why: add.why,
            mark: Some(add.mark),
        };
        if let Some(label) = push_option(&mut item.options, option) {
            return error(format!(
                "question {number} already has the option \"{label}\""
            ));
        }
        let item = item.clone();
        let place = item.options.len();
        self.persist("an added option", self.db.insert_inbox(item.clone()));
        self.emit(Event::Inbox(InboxEvent::Upserted(item)));
        ok(format!(
            "Added as option {place} of question {number}, marked \"{}\". The question stays \
             open.",
            add.mark.word()
        ))
    }

    /// `core_withdraw_question`: the calling agent takes back a question it asked. The user is
    /// not asked; it just goes.
    pub(crate) fn handle_withdraw_question_tool(
        &mut self,
        agent: &AgentId,
        withdraw: WithdrawQuestion,
    ) -> SocketResponseBody {
        let number = withdraw.question.0;
        if let Err(refused) = self.own_question(agent, withdraw.question) {
            return refused;
        }
        self.resolve(withdraw.question, Some("withdrawn".into()));
        ok(format!(
            "Question {number} is withdrawn: the user is no longer asked."
        ))
    }

    /// The open question `number`, for a tool only the agent that asked it may use on it; else
    /// the refusal to send back.
    fn own_question(
        &mut self,
        agent: &AgentId,
        number: InboxId,
    ) -> Result<&mut InboxItem, SocketResponseBody> {
        let Some(entry) = self.activity.inbox.get_mut(&number) else {
            return Err(error(format!(
                "question {} is not open: it was answered, dismissed or withdrawn",
                number.0
            )));
        };
        let item = &mut entry.item;
        if &item.agent != agent || !matches!(item.kind, InboxKind::Question { .. }) {
            return Err(error(format!("question {} is not one you asked", number.0)));
        }
        Ok(item)
    }

    /// `d` on a non-permission item, or `x`: take it out without an answer.
    pub(crate) async fn dismiss(&mut self, id: InboxId) {
        // Dismissing is idempotent: the UI may dismiss an item that a newer finished turn or an
        // answer already took out, and that is no error to show the user.
        let Some(entry) = self.resolve(id, Some("dismissed".into())) else {
            tracing::debug!(item = id.0, "dismissed an item already gone");
            return;
        };
        let agent = entry.item.agent;
        match entry.waiter {
            Waiter::Control { control, .. } => {
                if let Some(live) = self.sessions.live.get(&agent) {
                    let _ = live.session.answer_control(
                        control,
                        ControlAnswer::deny("The user dismissed this request."),
                    );
                }
            }
            Waiter::StartSlice { request } => {
                self.tell_coordinator(format!(
                    "project_start_slice {} denied: the user dismissed the request",
                    request.name
                ));
            }
            Waiter::StartJob { request } => {
                let denied = Some(": they dismissed the request".to_owned());
                self.answer_start_job(request, denied).await;
            }
            Waiter::Plan { build, .. } => {
                self.answer_plan(build, PermissionAnswer::Deny { message: None })
                    .await;
            }
            Waiter::DiscardCopy { job } => self.answer_discard_copy(job, false),
            Waiter::RemoveWorktree => self.keep_slice(&agent),
            Waiter::RemoveOrphan { found } => self.keep_orphan(found),
            Waiter::ReleaseLock => {}
            Waiter::Proposal => {
                if let InboxKind::Proposal { kind, text, .. } = &entry.item.kind {
                    self.tell_coordinator(format!(
                        "research_propose dropped: the user dismissed your {} \"{}\"",
                        kind.as_str(),
                        text.lines().next().unwrap_or("")
                    ));
                }
            }
            Waiter::EffortStatus { .. } | Waiter::TaskDone { .. } => {
                let what = proposal_label(&entry.item.kind);
                for who in std::iter::once(agent.clone()).chain(entry.waiter.other_proposers()) {
                    self.tell_agent(
                        &who,
                        format!("{what} dropped: the user dismissed your proposal"),
                    );
                }
            }
            Waiter::ConfigHeld => self.config_held_dismissed(entry.item.id),
            Waiter::ConfigChange { .. } | Waiter::PipelineChange { .. } => self.tell_agent(
                &agent,
                "config_propose dropped: the user dismissed your proposal".into(),
            ),
            Waiter::UpgradeReady => self.upgrade_item_gone(),
            Waiter::UnfiledFinding { finding } => self.drop_unfiled_finding(finding).await,
            Waiter::None | Waiter::Question { .. } | Waiter::RestoredQuestion { .. } => {}
        }
    }
}

/// Adds an option an agent wrote, its label and reason each on one line, so that neither can
/// pass for another numbered option. Two answers may not read the same: a label that is there
/// already is given back, and nothing is added.
pub(crate) fn push_option(
    options: &mut Vec<QuestionOption>,
    mut option: QuestionOption,
) -> Option<String> {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    option.label = one_line(&option.label);
    option.why = one_line(&option.why);
    if options.iter().any(|o| o.label == option.label) {
        return Some(option.label);
    }
    options.push(option);
    None
}

/// The tool name a status proposal came from, for the message the proposer gets.
fn proposal_label(kind: &InboxKind) -> &'static str {
    match kind {
        InboxKind::Permission { tool, .. } if tool == TASK_DONE_PERMISSION => "tasks_propose_done",
        _ => "efforts_propose_close",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn suggestions_are_labelled_and_kept_out_of_the_repo() {
        let raw = json!({"behavior": "allow", "destination": "localSettings",
            "rules": [{"ruleContent": "cargo test:*", "toolName": "Bash"}], "type": "addRules"});
        assert_eq!(suggestion_label(&raw), "Bash(cargo test:*)");
        let mode = json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"});
        assert_eq!(suggestion_label(&mode), "switch to acceptEdits");
        let dirs = json!({"type": "addDirectories", "directories": ["/tmp/x"]});
        assert_eq!(suggestion_label(&dirs), "add directory /tmp/x");
        assert_eq!(session_only(raw)["destination"], "session");
    }
}
