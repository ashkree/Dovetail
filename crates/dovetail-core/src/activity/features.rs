//! Counts which commands the user gives and which tools the agents call, for `usage.db`
//! (`docs/plan/logging-and-usage.md`). Counts are kept in memory and written once a minute and
//! at quit, so typing never waits for the disk; a crash loses up to a minute of them.
//!
//! Names come from the lists here and in `dovetail-tools`, never from a command's content.

use std::collections::HashMap;
use std::time::Duration;

use dovetail_api::agents::area::AreaCommand;
use dovetail_api::agents::idea::IdeaCommand;
use dovetail_api::agents::{
    agent::{AgentCommand, AgentId},
    conversation::ConversationCommand,
    journal::JournalCommand,
    mcp::{McpCommand, McpRequest},
    model::ModelCommand,
    tangent::TangentCommand,
};
use dovetail_api::{
    Command,
    app::AppCommand,
    canvas::CanvasCommand,
    decision::DecisionCommand,
    design::DesignCommand,
    effort::EffortCommand,
    inbox::InboxCommand,
    library::LibraryCommand,
    project::ProjectCommand,
    research::{ResearchCommand, ResearchWhat},
    status::StatusCommand,
    task::TaskCommand,
    worktree::WorktreeCommand,
};

use crate::engine::Core;
use crate::storage::{FeatureCount, FeatureSource};

/// How long counts wait in memory.
const WRITE_EVERY: Duration = Duration::from_secs(60);

/// Counts not written yet.
#[derive(Debug, Default)]
pub(crate) struct Features {
    /// By project, source and name.
    counts: HashMap<(String, FeatureSource, &'static str), u32>,
    /// When to write them; `None` while there are none, so an idle app never wakes.
    pub(crate) write_at: Option<tokio::time::Instant>,
}

impl Core {
    /// Counts a command of the user's.
    pub(crate) fn count_command(&mut self, command: &Command) {
        if let Some(name) = command_name(command) {
            let project = self.usage_project(None);
            self.count(project, FeatureSource::Command, name);
        }
    }

    /// Counts a tool call of `agent`'s.
    pub(crate) fn count_tool(&mut self, agent: &AgentId, name: &'static str) {
        let project = self.usage_project(Some(agent));
        self.count(project, FeatureSource::Tool, name);
    }

    fn count(&mut self, project: String, source: FeatureSource, name: &'static str) {
        let features = &mut self.activity.features;
        *features.counts.entry((project, source, name)).or_default() += 1;
        features
            .write_at
            .get_or_insert_with(|| tokio::time::Instant::now() + WRITE_EVERY);
    }

    /// Writes the counts to `usage.db`.
    pub(crate) fn write_features(&mut self) {
        let features = std::mem::take(&mut self.activity.features);
        if features.counts.is_empty() {
            return;
        }
        let counts = features
            .counts
            .into_iter()
            .map(|((project, source, name), count)| FeatureCount {
                project,
                source,
                name,
                count,
            })
            .collect();
        self.persist("feature counts", self.db.count_features(counts));
    }
}

/// The name a command is counted under; `None` for what the UI sends by itself (loading, paging,
/// the terminal hand-over). No wildcard, so a new command has to choose.
fn command_name(command: &Command) -> Option<&'static str> {
    Some(match command {
        Command::Task(c) => match c {
            TaskCommand::Create(_) => "task.create",
            TaskCommand::Update { .. } => "task.update",
            TaskCommand::Move { .. } => "task.move",
            TaskCommand::Archive { .. } => "task.archive",
            TaskCommand::Reorder { .. } => "task.reorder",
        },
        Command::Decision(DecisionCommand::Log(_)) => "decision.log",
        Command::Agent(c) => match c {
            AgentCommand::Interrupt { .. } => "agent.interrupt",
            AgentCommand::CyclePermissionMode { .. } | AgentCommand::SetPermissionMode { .. } => {
                "agent.permission_mode"
            }
            AgentCommand::NewSlice { .. } => "agent.new_slice",
            AgentCommand::CloseSlice { .. } => "agent.close",
            AgentCommand::NewSideChat { .. } => "agent.new_side_chat",
            AgentCommand::StartEffortLead { .. } => "agent.start_effort_lead",
        },
        Command::Idea(c) => match c {
            IdeaCommand::Start { .. } => "idea.start",
            IdeaCommand::Look { .. } => "idea.look",
            IdeaCommand::Send { .. } => "idea.send",
            IdeaCommand::Close { .. } => "idea.close",
        },
        Command::Area(c) => match c {
            AreaCommand::SetNotes { .. } => "area.set_notes",
            AreaCommand::StopJob { .. } => "area.stop_job",
            AreaCommand::Close { .. } => "area.close",
        },
        Command::Conversation(c) => match c {
            ConversationCommand::Prompt { .. } => "chat.prompt",
            ConversationCommand::RunShell { .. } => "chat.shell",
            ConversationCommand::ListPaths { .. } | ConversationCommand::Load { .. } => {
                return None;
            }
        },
        Command::Inbox(c) => match c {
            InboxCommand::AnswerPermission { .. } => "inbox.answer_permission",
            InboxCommand::AnswerQuestion { .. } => "inbox.answer_question",
            InboxCommand::AnswerRound { .. } => "inbox.answer_round",
            InboxCommand::TalkAbout { .. } => "inbox.talk_about",
            InboxCommand::Dismiss { .. } => "inbox.dismiss",
        },
        Command::Model(c) => match c {
            ModelCommand::Set { .. } => "model.set",
            ModelCommand::SwitchDriver { .. } => "model.switch_driver",
        },
        Command::Mcp(McpCommand::Request { request, .. }) => match request {
            McpRequest::Status => return None,
            McpRequest::Reconnect { .. } => "mcp.reconnect",
            McpRequest::Toggle { .. } => "mcp.toggle",
            McpRequest::Authenticate { .. } => "mcp.log_in",
            McpRequest::OAuthCallback { .. } => return None,
            McpRequest::ClearAuth { .. } => "mcp.log_out",
        },
        Command::Journal(c) => match c {
            JournalCommand::Handoff | JournalCommand::HandoffAgent { .. } => "handoff",
            JournalCommand::FreshSession | JournalCommand::FreshAgent { .. } => "fresh",
        },
        Command::Tangent(c) => match c {
            TangentCommand::New { .. } => "tangent.new",
            TangentCommand::Attach { .. } => "tangent.attach",
            TangentCommand::File { .. } => "tangent.file",
            TangentCommand::StartFrom { .. } => "tangent.start_from",
            TangentCommand::Drop { .. } => "tangent.drop",
            TangentCommand::Load { what, .. } => return read_name(what, "tangent.read"),
        },
        Command::Canvas(c) => match c {
            CanvasCommand::CreateBlock { .. } => "canvas.create_block",
            CanvasCommand::RenameBlock { .. } => "canvas.rename_block",
            CanvasCommand::AddCard { .. } => "canvas.add_card",
            CanvasCommand::PlaceCard { .. } => "canvas.place_card",
            CanvasCommand::MoveCard { .. } => "canvas.move_card",
            CanvasCommand::DeleteCard { .. } => "canvas.delete_card",
            CanvasCommand::DropIncoming { .. } => "canvas.drop_incoming",
            CanvasCommand::LinkCards { .. } => "canvas.link_cards",
            CanvasCommand::UnlinkCards { .. } => "canvas.unlink_cards",
            CanvasCommand::CardFromReply { .. } => "canvas.card_from_reply",
            CanvasCommand::SeeCard { .. } | CanvasCommand::LoadCard { .. } => return None,
        },
        Command::Design(c) => match c {
            DesignCommand::StartPreview { .. } => "design.preview",
            DesignCommand::RestartPreview { .. } => "design.restart_preview",
            DesignCommand::SelectVariant { .. } => "design.select_variant",
            DesignCommand::KeepVariants { .. } => "design.keep_variants",
        },
        Command::Effort(c) => match c {
            EffortCommand::Create(_) => "effort.create",
            EffortCommand::Rename { .. } => "effort.rename",
            EffortCommand::Update { .. } => "effort.update",
            EffortCommand::SetWhereWasI { .. } => "effort.where_was_i",
            EffortCommand::AddCriterion { .. } => "effort.add_criterion",
            EffortCommand::UpdateCriterion { .. } => "effort.update_criterion",
            EffortCommand::RemoveCriterion { .. } => "effort.remove_criterion",
            EffortCommand::ClaimCriterion { .. } => "effort.claim_criterion",
            EffortCommand::ApproveCriterion { .. } => "effort.approve_criterion",
            EffortCommand::ReturnCriterion { .. } => "effort.return_criterion",
            EffortCommand::SetBuildSize { .. } => "effort.set_build_size",
            EffortCommand::MoveBuild { .. } => "effort.move_build",
            EffortCommand::Good { .. } => "effort.good",
            EffortCommand::ChangeBuild { .. } => "effort.change_build",
            EffortCommand::TryBuild { .. } => "effort.try_build",
            EffortCommand::StopTrying => "effort.stop_trying",
        },
        Command::Worktree(c) => match c {
            WorktreeCommand::Remove { .. } => "worktree.remove",
            WorktreeCommand::Refresh => "worktree.view",
            WorktreeCommand::LoadChanges { .. } => "worktree.changes",
            WorktreeCommand::LoadFile { .. } => "worktree.file",
        },
        Command::Project(c) => match c {
            ProjectCommand::Open { .. } => "project.open",
            ProjectCommand::NewResearch { .. } => "project.new_research",
            ProjectCommand::Create { .. } => "project.create",
            ProjectCommand::Rename { .. } => "project.rename",
            ProjectCommand::SetAccount { .. } => "project.set_account",
            ProjectCommand::SetWorkingDir { .. } => "project.set_working_dir",
            ProjectCommand::AddRepo { .. } => "project.add_repo",
            ProjectCommand::RemoveRepo { .. } => "project.remove_repo",
            ProjectCommand::MoveRepo { .. } => "project.move_repo",
            ProjectCommand::AdoptMoved { .. } => "project.adopt_moved",
            ProjectCommand::RemoveOldLink { .. } => "project.remove_old_link",
            ProjectCommand::Register { .. } => "project.register",
            ProjectCommand::SetRecipeProfile { .. } => "project.set_recipe_profile",
        },
        Command::Research(c) => match c {
            ResearchCommand::StartRound { .. } => "research.start_round",
            ResearchCommand::CloseRound { .. } => "research.close_round",
            ResearchCommand::DropRound { .. } => "research.drop_round",
            ResearchCommand::SetKind { .. } => "research.set_kind",
            ResearchCommand::FileUnfiled { .. } => "research.file_unfiled",
            ResearchCommand::StartAsk { .. } => "research.ask",
            ResearchCommand::Load { what, .. } => return read_name(what, "research.read"),
        },
        Command::Library(c) => match c {
            LibraryCommand::ListDocs => "library.open",
            LibraryCommand::LoadDoc { .. } => "library.read_doc",
            LibraryCommand::BrowseProject { .. } => "library.browse_project",
            LibraryCommand::LoadBrowsed { .. } => "library.read_browsed",
        },
        Command::Status(StatusCommand::LoadUsage) => "usage",
        Command::App(c) => match c {
            AppCommand::OpenExternal { .. } => "app.open_link",
            AppCommand::OpenEditor { .. } => "app.open_editor",
            AppCommand::TakeOver { .. } => "app.take_over",
            AppCommand::Paste { .. } | AppCommand::PasteText { .. } => "app.paste",
            AppCommand::Copy { .. } => "app.copy",
            AppCommand::ChangeSetting(_) => "app.change_setting",
            AppCommand::StartUpgrade { .. } => "app.upgrade",
            AppCommand::LoadSettings
            | AppCommand::Resync
            | AppCommand::Quit { .. }
            | AppCommand::TerminalReleased => {
                return None;
            }
        },
    })
}

/// Opening one document counts; the listings behind the library are loaded for every task.
fn read_name(what: &ResearchWhat, name: &'static str) -> Option<&'static str> {
    (!matches!(what, ResearchWhat::Listing)).then_some(name)
}
