//! Blocks and cards (ADR 0025, ADR 0027): the handlers of the canvas commands and of the agents'
//! canvas tools.
//!
//! The database is the only copy (the snapshot reads it, as it reads tasks), so every handler
//! writes through the DB thread first and then announces the stored row. The DB layer chooses
//! every position a new block or card gets; agents add blocks and cards, link, move and remove
//! cards.

use dovetail_api::Event;
use dovetail_api::activity::ActivityKind;
use dovetail_api::agents::{agent::AgentId, conversation::EntryId};
use dovetail_api::tracking::{
    effort::{EffortId, UNSORTED_EFFORT},
    task::TaskId,
};
use dovetail_api::visual::canvas::{
    BlockId, CanvasEvent, Card, CardId, CardKind, CardRef, Layout, NewCard, Point, RefKind,
};
use dovetail_tools::{
    SocketResponseBody,
    canvas::{CanvasAddBlock, CanvasAddCard, CanvasLinkCards, CanvasMoveCard, CanvasRemoveCard},
};

use crate::engine::Core;
use crate::storage::{DbError, USER};
use crate::tools::{error, ok};

impl Core {
    pub(crate) async fn create_block(
        &mut self,
        effort: EffortId,
        title: String,
        layout: Layout,
        near: Option<Point>,
    ) {
        match self.db.create_block(effort, title, layout, near).await {
            Ok(block) => self.emit(Event::Canvas(CanvasEvent::BlockUpserted(block))),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn rename_block(&mut self, id: BlockId, title: String) {
        match self.db.rename_block(id, title).await {
            Ok(block) => self.emit(Event::Canvas(CanvasEvent::BlockUpserted(block))),
            Err(e) => self.fail(e),
        }
    }

    /// Adds a card for `added_by`, then announces it and its link.
    async fn add_card_as(
        &mut self,
        card: NewCard,
        link_from: Option<CardId>,
        added_by: &str,
    ) -> Result<Card, DbError> {
        let (card, link) = self
            .db
            .add_card(card, link_from, added_by.to_owned())
            .await?;
        self.emit(Event::Canvas(CanvasEvent::CardUpserted(card.clone())));
        if let Some(link) = link {
            self.emit(Event::Canvas(CanvasEvent::CardLinked(link)));
        }
        Ok(card)
    }

    pub(crate) async fn add_card(&mut self, card: NewCard, link_from: Option<CardId>) {
        if let Err(e) = self.add_card_as(card, link_from, USER).await {
            self.fail(e);
        }
    }

    pub(crate) async fn place_card(&mut self, id: CardId, block: Option<BlockId>) {
        match self.db.place_card(id, block).await {
            Ok((card, made)) => {
                if let Some(block) = made {
                    self.emit(Event::Canvas(CanvasEvent::BlockUpserted(block)));
                }
                self.emit(Event::Canvas(CanvasEvent::CardUpserted(card)));
            }
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn see_card(&mut self, id: CardId) {
        match self.db.see_card(id).await {
            Ok(card) => self.emit(Event::Canvas(CanvasEvent::CardUpserted(card))),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn move_card(&mut self, id: CardId, x: i64, y: i64) {
        match self.db.move_card(id, x, y).await {
            Ok(card) => self.emit(Event::Canvas(CanvasEvent::CardUpserted(card))),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn delete_card(&mut self, id: CardId, incoming_only: bool) {
        match self.db.delete_card(id, incoming_only).await {
            Ok(()) => self.emit(Event::Canvas(CanvasEvent::CardRemoved(id))),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn link_cards(&mut self, from: CardId, to: CardId, label: String) {
        match self.db.link_cards(from, to, label).await {
            Ok(link) => self.emit(Event::Canvas(CanvasEvent::CardLinked(link))),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn unlink_cards(&mut self, from: CardId, to: CardId) {
        match self.db.unlink_cards(from, to).await {
            Ok(()) => self.emit(Event::Canvas(CanvasEvent::CardUnlinked { from, to })),
            Err(e) => self.fail(e),
        }
    }

    pub(crate) async fn load_card(&mut self, id: CardId) {
        match self.db.load_card_body(id).await {
            Ok(body) => self.emit(Event::Canvas(CanvasEvent::CardLoaded { id, body })),
            Err(e) => self.fail(e),
        }
    }

    /// A chat reply becomes an idea card in the effort's incoming strip, by copying its text
    /// (ADR 0025, point 6): the card keeps the words whatever happens to the conversation.
    pub(crate) async fn card_from_reply(
        &mut self,
        agent: AgentId,
        entry: EntryId,
        effort: EffortId,
    ) {
        let text = self
            .agents
            .tails
            .get(&agent)
            .and_then(|t| t.entries.iter().find(|e| e.id == entry))
            .map(|e| e.text.clone());
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            self.fail("that reply has no text to keep (or it is no longer loaded)");
            return;
        };
        let card = NewCard {
            effort,
            block: None,
            kind: CardKind::Idea,
            reference: None,
            text,
        };
        self.add_card(card, None).await;
    }

    /// A finding was filed under `task`: one finding card goes into its effort's incoming strip.
    /// Failing to make it never fails the filing; it is logged.
    pub(crate) async fn card_for_finding(
        &mut self,
        finding: dovetail_api::research::FindingId,
        task: TaskId,
        agent: &AgentId,
    ) {
        match self
            .db
            .add_finding_card(finding, task, agent.0.clone())
            .await
        {
            Ok(card) => self.emit(Event::Canvas(CanvasEvent::CardUpserted(card))),
            Err(e) => tracing::warn!("making a card for finding {}: {e}", finding.0),
        }
    }

    /// The effort an agent's canvas call is about: the one it names, else the one the user last
    /// tagged, else Unsorted.
    fn tool_effort(&self, agent: &AgentId, named: Option<EffortId>) -> EffortId {
        named
            .or_else(|| self.agents.rows.get(agent).and_then(|r| r.agent.effort_id))
            .or_else(|| self.tracking.effort_tags.get(agent).copied())
            .unwrap_or(UNSORTED_EFFORT)
    }

    /// `canvas_add_block`: validation already checked the shape of the call.
    pub(crate) async fn canvas_add_block_tool(
        &mut self,
        agent: &AgentId,
        call: CanvasAddBlock,
    ) -> SocketResponseBody {
        let effort = self.tool_effort(agent, call.effort);
        let title = call.block_title().to_owned();
        match self.db.create_block(effort, title, call.layout, None).await {
            Ok(block) => {
                self.activity(
                    ActivityKind::Task,
                    Some(agent),
                    format!("canvas: added block {} \"{}\"", block.id.0, block.title),
                );
                let effort_label = self.effort_label(block.effort);
                let text = format!(
                    "Added block {} to the canvas of {effort_label}. Put cards in it with \
                     canvas_add_card and `block`: {}.",
                    block.id.0, block.id.0
                );
                self.emit(Event::Canvas(CanvasEvent::BlockUpserted(block)));
                ok(text)
            }
            Err(e) => error(format!("could not add the block: {e}")),
        }
    }

    /// `canvas_add_card`: validation already checked the shape of the call.
    pub(crate) async fn canvas_add_card_tool(
        &mut self,
        agent: &AgentId,
        call: CanvasAddCard,
    ) -> SocketResponseBody {
        // A card in a block belongs to the block's effort unless the call says otherwise (and
        // then the DB refuses a mismatch).
        let block_effort = match call.block {
            Some(id) => match self.db.block(id).await {
                Ok(b) => Some(b.effort),
                Err(e) => return error(format!("could not add the card: {e}")),
            },
            None => None,
        };
        let effort = self.tool_effort(agent, call.effort.or(block_effort));
        let reference = match (call.kind.has_own_text(), call.reference) {
            (false, Some(id)) => {
                let kind = match call.kind {
                    CardKind::Finding => RefKind::Finding,
                    CardKind::Source => RefKind::Source,
                    CardKind::Decision => RefKind::Decision,
                    _ => RefKind::Task,
                };
                Some(CardRef { kind, id })
            }
            _ => None,
        };
        let new = NewCard {
            effort,
            block: call.block,
            kind: call.kind,
            reference,
            text: call.text,
        };
        match self.add_card_as(new, call.under, &agent.0).await {
            Ok(card) => {
                let effort_label = self.effort_label(card.effort);
                let (to, said) = match card.block {
                    Some(b) => (
                        format!("block {}", b.0),
                        format!(
                            "Added card {} to block {} on {effort_label}.",
                            card.id.0, b.0
                        ),
                    ),
                    None => (
                        "incoming".to_owned(),
                        format!(
                            "Added card {} to the incoming strip of {effort_label}; the user places it.",
                            card.id.0
                        ),
                    ),
                };
                self.activity(
                    ActivityKind::Task,
                    Some(agent),
                    format!(
                        "canvas: added card {} \"{}\" to {to}",
                        card.id.0, card.title
                    ),
                );
                ok(said)
            }
            Err(e) => error(format!("could not add the card: {e}")),
        }
    }

    /// `canvas_link_cards`.
    pub(crate) async fn canvas_link_cards_tool(
        &mut self,
        call: CanvasLinkCards,
    ) -> SocketResponseBody {
        match self.db.link_cards(call.from, call.to, call.label).await {
            Ok(link) => {
                let text = format!("Linked card {} to card {}.", link.from.0, link.to.0);
                self.emit(Event::Canvas(CanvasEvent::CardLinked(link)));
                ok(text)
            }
            Err(e) => error(format!("could not link the cards: {e}")),
        }
    }

    /// `canvas_remove_card`: remove a card and its links.
    pub(crate) async fn canvas_remove_card_tool(
        &mut self,
        agent: &AgentId,
        call: CanvasRemoveCard,
    ) -> SocketResponseBody {
        match self.db.delete_card(call.id, false).await {
            Ok(()) => {
                self.activity(
                    ActivityKind::Task,
                    Some(agent),
                    format!("canvas: removed card {}", call.id.0),
                );
                self.emit(Event::Canvas(CanvasEvent::CardRemoved(call.id)));
                ok(format!("Removed card {}.", call.id.0))
            }
            Err(e) => error(format!("could not remove card {}: {e}", call.id.0)),
        }
    }

    /// `canvas_move_card`: move a card to an effort's incoming strip or a block of that effort,
    /// dropping any links that would span different efforts.
    pub(crate) async fn canvas_move_card_tool(
        &mut self,
        agent: &AgentId,
        call: CanvasMoveCard,
    ) -> SocketResponseBody {
        match self
            .db
            .reassign_card(call.id, call.effort, call.block)
            .await
        {
            Ok((card, removed_links)) => {
                let effort_label = self.effort_label(card.effort);
                let dest = match card.block {
                    Some(b) => format!("block {} on {effort_label}", b.0),
                    None => format!("the incoming strip of {effort_label}"),
                };
                self.activity(
                    ActivityKind::Task,
                    Some(agent),
                    format!("canvas: moved card {} to {dest}", card.id.0),
                );
                for (from, to) in &removed_links {
                    self.emit(Event::Canvas(CanvasEvent::CardUnlinked {
                        from: *from,
                        to: *to,
                    }));
                }
                self.emit(Event::Canvas(CanvasEvent::CardUpserted(card.clone())));
                let unlinked = match removed_links.len() {
                    0 => String::new(),
                    1 => " Dropped 1 cross-effort link.".into(),
                    n => format!(" Dropped {n} cross-effort links."),
                };
                ok(format!("Moved card {} to {dest}.{unlinked}", card.id.0))
            }
            Err(e) => error(format!("could not move card {}: {e}", call.id.0)),
        }
    }
}
