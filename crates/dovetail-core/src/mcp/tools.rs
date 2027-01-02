//! The MCP tools' thin router (M9, ADR 0002–0005). The bridge parses and validates each call,
//! and the core checks the role and tool suites again before delegating to the owning domain.

use dovetail_api::tracking::task::TaskId;
use dovetail_tools::{
    SocketResponseBody, Tool,
    config::ConfigTool,
    coordination::CoordinationTool,
    project::{
        ProjectTool,
        archive_result::{ARCHIVED, WAITING_FOR_USER},
    },
    report::ReportTool,
};
use tokio::sync::oneshot;

use crate::agents::slice::ArchiveCall;
use crate::engine::Core;
use crate::mcp::socket::ToolCall;

pub(crate) fn ok(text: impl Into<String>) -> SocketResponseBody {
    SocketResponseBody::ToolResult {
        text: text.into(),
        is_error: false,
    }
}

pub(crate) fn error(text: impl Into<String>) -> SocketResponseBody {
    SocketResponseBody::ToolResult {
        text: text.into(),
        is_error: true,
    }
}

/// Answers a settled `tasks_archive` call: `archived` or `waiting_for_user`
/// first, or an error.
pub(crate) fn answer_archive(call: ArchiveCall) {
    let _ = call.reply.send(archive_reply(
        call.task,
        &call.archived,
        &call.waiting,
        &call.failed,
    ));
}

fn archive_reply(
    task: Option<TaskId>,
    archived: &[String],
    waiting: &[String],
    failed: &[String],
) -> SocketResponseBody {
    let names = |list: &[String]| list.join(", ");
    let waiting_text = |list: &[String]| {
        format!(
            "{WAITING_FOR_USER}: slice {} has uncommitted or unpushed work. The user is asked \
             whether it may go; the answer arrives as a message, \"slice <name> archived\" or \
             \"slice <name> kept\".",
            names(list)
        )
    };
    match task {
        None => {
            if !failed.is_empty() {
                error(format!("could not archive slice {}", names(failed)))
            } else if !waiting.is_empty() {
                ok(waiting_text(waiting))
            } else {
                ok(format!(
                    "{ARCHIVED}: slice {} is gone: session stopped, worktree and branch \
                     removed, its place freed.",
                    names(archived)
                ))
            }
        }
        Some(id) => {
            let mut text = if !waiting.is_empty() {
                format!("{} Task #{} is archived.", waiting_text(waiting), id.0)
            } else {
                format!("{ARCHIVED}: task #{}.", id.0)
            };
            if !archived.is_empty() {
                text.push_str(&format!(" Archived slice {}.", names(archived)));
            }
            if failed.is_empty() {
                ok(text)
            } else {
                error(format!("{text} Could not archive slice {}.", names(failed)))
            }
        }
    }
}

impl Core {
    /// Answers one tool call, at once: `core_ask_user` too, whose answer arrives later as a message
    /// (ADR 0007).
    pub(crate) async fn tool(
        &mut self,
        call: ToolCall,
        reply: oneshot::Sender<SocketResponseBody>,
    ) {
        let ToolCall { agent, call, .. } = call;
        let Some(role) = self.role_of(&agent) else {
            let _ = reply.send(SocketResponseBody::Error {
                message: format!("unknown agent `{}`", agent.0),
            });
            return;
        };
        if !Tool::allowed(call.name(), self.config.suites.for_role(role)) {
            let _ = reply.send(error(format!(
                "`{}` is not in this session's tool suites",
                call.name()
            )));
            return;
        }
        if let Err(problem) = call.validate(role) {
            let _ = reply.send(error(problem.to_string()));
            return;
        }
        self.count_tool(&agent, call.name());
        let answer = match call {
            Tool::Report(ReportTool::AskUser(ask)) => self.handle_ask_user_tool(&agent, ask),
            Tool::Report(ReportTool::AddOption(add)) => self.handle_add_option_tool(&agent, add),
            Tool::Report(ReportTool::WithdrawQuestion(withdraw)) => {
                self.handle_withdraw_question_tool(&agent, withdraw)
            }
            Tool::Report(ReportTool::ReportStatus(report)) => {
                self.handle_report_status_tool(&agent, report)
            }
            Tool::Report(ReportTool::LogDecision(decision)) => {
                self.handle_log_decision_tool(&agent, decision).await
            }
            Tool::Coordination(CoordinationTool::Report(report)) => {
                self.slice_report(&agent, report).await
            }
            Tool::Coordination(CoordinationTool::ClaimCriterion(claim)) => {
                self.claim_criterion_tool(&agent, claim).await
            }
            Tool::Coordination(CoordinationTool::FinishStage(finish)) => {
                self.finish_stage_tool(&agent, finish, reply).await;
                return;
            }
            Tool::Area(tool) => self.handle_area_tool(&agent, tool).await,
            Tool::Canvas(tool) => self.handle_canvas_tool(&agent, tool).await,
            Tool::Design(tool) => self.handle_design_tool(&agent, tool).await,
            Tool::Research(tool) => self.handle_research_tool(&agent, tool).await,
            Tool::Effort(tool) => self.handle_effort_tool(&agent, tool).await,
            Tool::Project(ProjectTool::AddProject(_)) => self.handle_add_project_tool(&agent).await,
            Tool::Task(tool) => {
                self.handle_task_tool(&agent, tool, reply).await;
                return;
            }
            Tool::Home(tool) => self.handle_home_tool(tool).await,
            Tool::Config(ConfigTool::Propose(proposal)) => self.propose_config(&agent, proposal),
        };
        let _ = reply.send(answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_tools::Role;

    #[test]
    fn suites_are_checked_with_the_shared_rule_for_new_and_old_names() {
        let slice = Role::Slice.default_suites();
        let coordinator = Role::Coordinator.default_suites();
        for name in [
            "project_add",
            "add_project",
            "tasks_archive",
            "tasks_list",
            "tasks_get",
            "tasks_update",
            "research_get",
        ] {
            assert!(!Tool::allowed(name, slice), "{name}");
            assert!(Tool::allowed(name, coordinator), "{name}");
        }
        for name in ["core_ask_user", "ask_user", "design_declare_variants"] {
            assert!(Tool::allowed(name, slice), "{name}");
        }
        let side_chat = Role::SideChat.default_suites();
        assert!(Tool::allowed("core_log_decision", side_chat));
        assert!(!Tool::allowed("design_declare_variants", side_chat));
    }
}
