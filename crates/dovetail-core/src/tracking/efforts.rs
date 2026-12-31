//! Efforts, their acceptance criteria and the effort tag on chat lines (`docs/design-v2.md` §4).
//!
//! The core keeps every effort in memory (there are few), loaded at open and replaced whenever
//! the database returns a changed one. Each handler writes through the DB thread first, then
//! tells the UI with [`EffortEvent::Upserted`], which carries the whole effort.
//!
//! Approving a criterion is reachable only from [`dovetail_api::tracking::effort::EffortCommand::ApproveCriterion`]:
//! no tool handler calls it, so an agent can claim (`coordination_claim_criterion`) but never
//! tick. The user may approve a criterion nobody claimed, as a shortcut (decided 2026-11-16).

use dovetail_api::Event;
use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::clean_title;
use dovetail_api::agents::{agent::AgentId, conversation::EntryKind};
use dovetail_api::tracking::{
    effort::{
        CriterionId, Effort, EffortChange, EffortEvent, EffortId, NewEffort, WhereWasI, effort_name,
    },
    task::TaskId,
};

use dovetail_tools::{SocketResponseBody, coordination::ClaimCriterion, effort::EffortTool};

use crate::engine::Core;
use crate::storage::{CriterionStep, DbError, now_ms};
use crate::tools::{error, ok};
use crate::tracking::read;

impl Core {
    /// Reads every effort, and each agent's effort tag from its conversation: the tag of the
    /// last message the user sent it.
    pub(crate) async fn load_efforts(&mut self) -> Result<(), DbError> {
        self.tracking.efforts = self
            .db
            .load_efforts()
            .await?
            .into_iter()
            .map(|e| (e.id, e))
            .collect();
        for (agent, tail) in &self.agents.tails {
            let last_user = tail
                .entries
                .iter()
                .rev()
                .find(|e| e.kind == EntryKind::User);
            if let Some(effort) = last_user.and_then(|e| e.effort) {
                self.tracking.effort_tags.insert(agent.clone(), effort);
            }
        }
        // An effort lead always stays bound to its own effort.
        for (id, row) in &self.agents.rows {
            if let Some(effort) = row.agent.effort_id {
                self.tracking.effort_tags.insert(id.clone(), effort);
            }
        }
        Ok(())
    }

    /// The tag a new entry of `agent` gets: the agent's current tag for what the user wrote and
    /// the agent's answer to it, none for Dovetail's own notices and for messages from other
    /// agents.
    pub(crate) fn entry_tag(&self, agent: &AgentId, kind: EntryKind) -> Option<EffortId> {
        match kind {
            EntryKind::User | EntryKind::Assistant | EntryKind::ToolSummary | EntryKind::Shell => {
                self.tracking.effort_tags.get(agent).copied()
            }
            EntryKind::Notice | EntryKind::ToAgent | EntryKind::AgentMessage => None,
        }
    }

    /// Sets the tag for `agent`'s next entries from a prompt's `effort`. `false`, with the
    /// command failed, when it names no effort of this project.
    pub(crate) fn tag_prompt(&mut self, agent: &AgentId, effort: Option<EffortId>) -> bool {
        match effort {
            Some(id) if !self.tracking.efforts.contains_key(&id) => {
                self.fail(format!("no effort {}", id.0));
                false
            }
            Some(id) => {
                self.tracking.effort_tags.insert(agent.clone(), id);
                true
            }
            None => {
                if let Some(own) = self.agents.rows.get(agent).and_then(|r| r.agent.effort_id) {
                    self.tracking.effort_tags.insert(agent.clone(), own);
                } else {
                    self.tracking.effort_tags.remove(agent);
                }
                true
            }
        }
    }

    /// Keeps a changed effort and tells the UI.
    pub(crate) fn effort_upserted(&mut self, effort: Effort) {
        self.tracking.efforts.insert(effort.id, effort.clone());
        self.drop_moot_effort_items(effort.id);
        self.sync_plan_question(effort.id);
        self.emit(Event::Effort(EffortEvent::Upserted(effort)));
    }

    /// Keeps a changed effort and tells the UI; a refusal goes back as a failed command.
    fn effort_changed(&mut self, result: Result<Effort, DbError>) -> Option<Effort> {
        match result {
            Ok(effort) => {
                self.tracking.efforts.insert(effort.id, effort.clone());
                self.drop_moot_effort_items(effort.id);
                self.sync_plan_question(effort.id);
                self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                Some(effort)
            }
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    pub(crate) async fn create_effort(&mut self, mut new: NewEffort) {
        new.name = effort_name(&new.name);
        new.question_or_goal = new.question_or_goal.trim().to_owned();
        let result = self.db.create_effort(new).await;
        if let Some(effort) = self.effort_changed(result) {
            self.activity(
                ActivityKind::Task,
                None,
                format!("effort {}: created", effort.name),
            );
        }
    }

    pub(crate) async fn rename_effort(&mut self, id: EffortId, name: String) {
        let result = self.db.rename_effort(id, effort_name(&name)).await;
        self.effort_changed(result);
    }

    pub(crate) async fn update_effort(&mut self, id: EffortId, patch: Vec<EffortChange>) {
        let result = self.db.update_effort(id, patch).await;
        self.effort_changed(result);
    }

    pub(crate) async fn set_where_was_i(&mut self, id: EffortId, card: WhereWasI) {
        let result = self.db.set_where_was_i(id, card).await;
        self.effort_changed(result);
    }

    pub(crate) async fn add_criterion(&mut self, effort: EffortId, text: String) {
        let result = self.db.add_criterion(effort, text).await;
        self.effort_changed(result);
    }

    /// The user rewords a criterion. The coordinator is told: it plans the work by them.
    pub(crate) async fn update_criterion(&mut self, id: CriterionId, text: String) {
        let result = self.db.update_criterion(id, text).await;
        if let Some(effort) = self.effort_changed(result) {
            self.criterion_activity(&effort, id, "reworded by you");
            let text = criterion_text(&effort, id);
            self.tell_coordinator(format!(
                "the user reworded criterion {} of effort {}: \"{text}\"",
                id.0, effort.name
            ));
        }
    }

    /// The user takes a criterion away.
    pub(crate) async fn remove_criterion(&mut self, id: CriterionId) {
        let mut all = self.tracking.efforts.values().flat_map(|e| &e.criteria);
        let text = all.find(|c| c.id == id).map(|c| c.text.clone());
        let (effort, tasks) = match self.db.remove_criterion(id).await {
            Ok(removed) => removed,
            Err(e) => return self.fail(e),
        };
        self.emit_tasks(tasks);
        if let Some(effort) = self.effort_changed(Ok(effort)) {
            let text = text.unwrap_or_default();
            self.activity(
                ActivityKind::Task,
                None,
                format!("effort {}: \"{text}\" removed by you", effort.name),
            );
            self.tell_coordinator(format!(
                "the user removed criterion {} of effort {}: \"{text}\"",
                id.0, effort.name
            ));
        }
    }

    /// The user claims a criterion met, with evidence; it now waits for approval.
    pub(crate) async fn claim_criterion(&mut self, id: CriterionId, evidence: String) {
        let result = self
            .db
            .step_criterion(
                id,
                CriterionStep::Claim {
                    evidence,
                    title: None,
                    at_ms: now_ms(),
                },
            )
            .await;
        if let Some(effort) = self.effort_changed(result) {
            self.criterion_activity(&effort, id, "claimed met");
        }
    }

    /// `coordination_claim_criterion` from `agent`: the same claim, answered to the agent.
    /// Validation already refused other roles and empty evidence. It can only claim: a met
    /// criterion is refused, and nothing here approves.
    pub(crate) async fn claim_criterion_tool(
        &mut self,
        agent: &AgentId,
        claim: ClaimCriterion,
    ) -> SocketResponseBody {
        let id = claim.criterion;
        let result = self
            .db
            .step_criterion(
                id,
                CriterionStep::Claim {
                    evidence: claim.evidence,
                    title: clean_title(claim.title.as_deref()),
                    at_ms: now_ms(),
                },
            )
            .await;
        match result {
            Ok(effort) => {
                self.tracking.efforts.insert(effort.id, effort.clone());
                self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                let who = self
                    .agents
                    .rows
                    .get(agent)
                    .map_or_else(|| agent.0.clone(), |r| r.agent.name.clone());
                self.criterion_activity(&effort, id, &format!("claimed met by {who}"));
                ok(format!(
                    "Criterion {} of effort {} is claimed; it waits for the user's approval.",
                    id.0, effort.name
                ))
            }
            Err(e) => error(format!("could not claim criterion {}: {e}", id.0)),
        }
    }

    /// The user approves a criterion. Called for [`dovetail_api::tracking::effort::EffortCommand::ApproveCriterion`]
    /// only.
    pub(crate) async fn approve_criterion(&mut self, id: CriterionId) {
        let result = self.db.step_criterion(id, CriterionStep::Approve).await;
        if let Some(effort) = self.effort_changed(result) {
            self.criterion_activity(&effort, id, "approved by you");
            self.offer_close_when_all_met(&effort);
            let text = criterion_text(&effort, id);
            self.tell_coordinator(format!(
                "the user approved criterion {} of effort {}: \"{text}\" is met",
                id.0, effort.name
            ));
        }
    }

    /// The user sends a criterion back to open; the coordinator is told why.
    pub(crate) async fn return_criterion(&mut self, id: CriterionId, reason: Option<String>) {
        let result = self.db.step_criterion(id, CriterionStep::Return).await;
        if let Some(effort) = self.effort_changed(result) {
            self.criterion_activity(&effort, id, "sent back by you");
            let text = criterion_text(&effort, id);
            let why = reason
                .map(|r| r.trim().to_owned())
                .filter(|r| !r.is_empty())
                .map(|r| format!(": {r}"))
                .unwrap_or_default();
            self.tell_coordinator(format!(
                "the user sent criterion {} of effort {} back as not met (\"{text}\"){why}",
                id.0, effort.name
            ));
        }
    }

    pub(crate) async fn move_task(
        &mut self,
        id: TaskId,
        effort: EffortId,
        criterion: Option<CriterionId>,
    ) {
        match self.db.move_task(id, effort, criterion).await {
            Ok(tasks) => self.emit_tasks(tasks),
            Err(e) => self.fail(e),
        }
    }

    /// `effort <id> (<name>)` when the effort is known, else `effort <id>`.
    pub(crate) fn effort_label(&self, id: EffortId) -> String {
        match self.tracking.efforts.get(&id) {
            Some(effort) => format!("effort {} ({})", id.0, effort.name),
            None => format!("effort {}", id.0),
        }
    }

    /// Handles tools in the `efforts` suite. Closing/reopening efforts and approving criteria
    /// remain user-only (reachable only via [`dovetail_api::tracking::effort::EffortCommand`]).
    pub(crate) async fn handle_effort_tool(
        &mut self,
        agent: &AgentId,
        tool: EffortTool,
    ) -> SocketResponseBody {
        match tool {
            EffortTool::ProposePlan(plan) => self.propose_plan_tool(agent, plan).await,
            EffortTool::ProposeClose(propose) => self.propose_effort_status(agent, propose),
            EffortTool::List(list) => match self.db.load_tasks().await {
                Ok(tasks) => ok(read::effort_list(
                    &self.tracking.efforts,
                    &tasks,
                    list.include_closed,
                )),
                Err(e) => error(format!("could not read the tasks: {e}")),
            },
            EffortTool::Create(create) => {
                let new = NewEffort {
                    name: effort_name(&create.name),
                    kind: create.kind,
                    question_or_goal: create.question_or_goal.trim().to_owned(),
                };
                match self.db.create_effort(new).await {
                    Ok(effort) => {
                        let reply = format!("Created effort {} ({}).", effort.id.0, effort.name);
                        self.tracking.efforts.insert(effort.id, effort.clone());
                        self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                        self.activity(
                            ActivityKind::Task,
                            Some(agent),
                            format!("effort {}: created", effort.name),
                        );
                        ok(reply)
                    }
                    Err(e) => error(format!("could not create the effort: {e}")),
                }
            }
            EffortTool::Update(update) => {
                let id = update.id;
                let mut latest = None;
                if let Some(name) = update.name {
                    match self.db.rename_effort(id, effort_name(&name)).await {
                        Ok(effort) => latest = Some(effort),
                        Err(e) => return error(format!("could not update effort {}: {e}", id.0)),
                    }
                }
                let mut patch = Vec::new();
                if let Some(kind) = update.kind {
                    patch.push(EffortChange::Kind(kind));
                }
                if let Some(goal) = update.question_or_goal {
                    patch.push(EffortChange::QuestionOrGoal(goal.trim().to_owned()));
                }
                if !patch.is_empty() {
                    match self.db.update_effort(id, patch).await {
                        Ok(effort) => latest = Some(effort),
                        Err(e) => return error(format!("could not update effort {}: {e}", id.0)),
                    }
                }
                let Some(effort) = latest else {
                    return error(format!("nothing changed on effort {}", id.0));
                };
                let reply = format!("Updated effort {} ({}).", effort.id.0, effort.name);
                self.tracking.efforts.insert(effort.id, effort.clone());
                self.emit(Event::Effort(EffortEvent::Upserted(effort)));
                ok(reply)
            }
            EffortTool::AddCriterion(add) => {
                match self.db.add_criterion(add.effort, add.text).await {
                    Ok(effort) => {
                        let added_id = effort.criteria.last().map(|c| c.id);
                        self.tracking.efforts.insert(effort.id, effort.clone());
                        self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                        if let Some(cid) = added_id {
                            self.criterion_activity(&effort, cid, "added");
                            ok(format!(
                                "Added criterion {} to effort {} ({}).",
                                cid.0, effort.id.0, effort.name
                            ))
                        } else {
                            ok(format!(
                                "Added criterion to effort {} ({}).",
                                effort.id.0, effort.name
                            ))
                        }
                    }
                    Err(e) => error(format!(
                        "could not add criterion to effort {}: {e}",
                        add.effort.0
                    )),
                }
            }
            EffortTool::UpdateCriterion(update) => {
                match self.db.update_criterion(update.id, update.text).await {
                    Ok(effort) => {
                        self.tracking.efforts.insert(effort.id, effort.clone());
                        self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                        self.criterion_activity(&effort, update.id, "reworded");
                        ok(format!(
                            "Updated criterion {} on effort {} ({}).",
                            update.id.0, effort.id.0, effort.name
                        ))
                    }
                    Err(e) => error(format!("could not update criterion {}: {e}", update.id.0)),
                }
            }
            EffortTool::RemoveCriterion(remove) => {
                match self.db.remove_criterion(remove.id).await {
                    Ok((effort, cleared_tasks)) => {
                        let cleared = cleared_tasks.len();
                        self.tracking.efforts.insert(effort.id, effort.clone());
                        self.emit(Event::Effort(EffortEvent::Upserted(effort.clone())));
                        self.emit_tasks(cleared_tasks);
                        self.activity(
                            ActivityKind::Task,
                            Some(agent),
                            format!("effort {}: removed criterion {}", effort.name, remove.id.0),
                        );
                        let note = match cleared {
                            0 => String::new(),
                            1 => "; cleared criterion on 1 task".into(),
                            n => format!("; cleared criterion on {n} tasks"),
                        };
                        ok(format!(
                            "Removed criterion {} from effort {} ({}){note}.",
                            remove.id.0, effort.id.0, effort.name
                        ))
                    }
                    Err(e) => error(format!("could not remove criterion {}: {e}", remove.id.0)),
                }
            }
            EffortTool::SetWhereWasI(set) => {
                let Some(current) = self.tracking.efforts.get(&set.effort) else {
                    return error(format!("no effort {}", set.effort.0));
                };
                let mut card = current.where_was_i.clone();
                if let Some(last_done) = set.last_done {
                    card.last_done = last_done.trim().to_owned();
                }
                if let Some(waits_on_you) = set.waits_on_you {
                    card.waits_on_you = waits_on_you.trim().to_owned();
                }
                if let Some(next_step) = set.next_step {
                    card.next_step = next_step.trim().to_owned();
                }
                match self.db.set_where_was_i(set.effort, card).await {
                    Ok(effort) => {
                        let reply = format!(
                            "Updated \"where was I\" on effort {} ({}).",
                            effort.id.0, effort.name
                        );
                        self.tracking.efforts.insert(effort.id, effort.clone());
                        self.emit(Event::Effort(EffortEvent::Upserted(effort)));
                        ok(reply)
                    }
                    Err(e) => error(format!(
                        "could not update \"where was I\" on effort {}: {e}",
                        set.effort.0
                    )),
                }
            }
        }
    }

    fn criterion_activity(&mut self, effort: &Effort, id: CriterionId, what: &str) {
        let text = criterion_text(effort, id);
        self.activity(
            ActivityKind::Task,
            None,
            format!("effort {}: \"{text}\" {what}", effort.name),
        );
    }
}

/// A criterion's text, for messages; empty when the effort does not hold it.
fn criterion_text(effort: &Effort, id: CriterionId) -> String {
    effort
        .criteria
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.text.clone())
        .unwrap_or_default()
}
