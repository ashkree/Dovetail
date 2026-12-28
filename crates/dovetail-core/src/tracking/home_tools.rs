//! MCP tool handlers for `Suite::Home` (task #48): read-only project listing/summaries and
//! confirmed project open/create actions for the persistent Home greeter session.

use std::path::Path;

use dovetail_api::Event;
use dovetail_api::agents::tangent::TANGENTS_PROJECT;
use dovetail_api::tracking::project::{
    CrossProjectNeedsYouKind, ProjectEvent, ProjectId, ProjectKind,
};
use dovetail_tools::SocketResponseBody;
use dovetail_tools::home::{CreateProject, HomeTool, OpenProject, ProjectSummary};

use crate::engine::Core;
use crate::engine::screens::{ScreenId, To};
use crate::mcp::tools::{error, ok};
use crate::storage::DbError;
use crate::tracking::projects::Project;

fn kind_label(project: &Project) -> &'static str {
    if project.is_research() {
        "research"
    } else {
        "code"
    }
}

fn format_last_opened(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "never".into();
    };
    jiff::Timestamp::from_millisecond(ms)
        .map(|ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| ms.to_string())
}

impl Core {
    /// Handles a `Suite::Home` tool call.
    pub(crate) async fn handle_home_tool(&mut self, tool: HomeTool) -> SocketResponseBody {
        match tool {
            HomeTool::ListProjects(_) => self.home_list_projects().await,
            HomeTool::ProjectSummary(args) => self.home_project_summary(args).await,
            HomeTool::OpenProject(args) => self.home_open_project(args).await,
            HomeTool::CreateProject(args) => self.home_create_project(args),
        }
    }

    async fn home_list_projects(&self) -> SocketResponseBody {
        let projects = match self.db.list_projects().await {
            Ok(list) => list,
            Err(e) => return error(format!("could not list projects: {e}")),
        };
        let projects: Vec<Project> = projects
            .into_iter()
            .filter(|p| p.id != TANGENTS_PROJECT)
            .collect();
        if projects.is_empty() {
            return ok("No registered projects.");
        }
        let mut lines = Vec::with_capacity(projects.len());
        for project in projects {
            let counts = self
                .db
                .home_list_counts(self.paths.state_db(&project.id))
                .await
                .unwrap_or_default();
            let mut paths = Vec::new();
            for repo in &project.repos {
                paths.push(format!("{}: {}", repo.name, repo.path.display()));
            }
            if let Some(wd) = &project.working_dir {
                paths.push(format!("dir: {}", wd.display()));
            }
            let paths_text = if paths.is_empty() {
                "no repos".into()
            } else {
                paths.join(", ")
            };
            lines.push(format!(
                "- `{}` ({}, {}): {} | last opened: {} | open tasks: {} | needs you: {}",
                project.id,
                project.name,
                kind_label(&project),
                paths_text,
                format_last_opened(project.last_opened_ms),
                counts.open_tasks,
                counts.needs_you,
            ));
        }
        ok(lines.join("\n"))
    }

    async fn home_project_summary(&self, args: ProjectSummary) -> SocketResponseBody {
        let query = args.project.trim();
        let project = match self.find_non_tangents_project(query).await {
            Ok(Some(project)) => project,
            Ok(None) => return error(format!("unknown project `{query}`")),
            Err(e) => return error(format!("could not look up project `{query}`: {e}")),
        };
        let summary = match self
            .db
            .home_project_summary(
                self.paths.state_db(&project.id),
                project.id.clone(),
                project.name.clone(),
            )
            .await
        {
            Ok(s) => s,
            Err(e) => return error(format!("could not read project `{}`: {e}", project.id)),
        };

        let mut out = format!(
            "# {} (`{}`, {})\n",
            project.name,
            project.id,
            kind_label(&project)
        );
        if !project.repos.is_empty() {
            out.push_str("\nRepos:\n");
            for repo in &project.repos {
                out.push_str(&format!("- `{}`: {}\n", repo.name, repo.path.display()));
            }
        }
        if let Some(wd) = &project.working_dir {
            out.push_str(&format!("\nWorking dir: {}\n", wd.display()));
        }

        out.push_str("\n## Open efforts\n");
        if summary.efforts.is_empty() {
            out.push_str("None.\n");
        } else {
            for e in &summary.efforts {
                let goal = if e.question_or_goal.trim().is_empty() {
                    String::new()
                } else {
                    format!(" — {}", e.question_or_goal.trim())
                };
                out.push_str(&format!("- #{} `{}` ({}){goal}\n", e.id, e.name, e.kind));
                if !e.where_was_i.waits_on_you.trim().is_empty() {
                    out.push_str(&format!(
                        "  - waits on you: {}\n",
                        e.where_was_i.waits_on_you.trim()
                    ));
                }
                if !e.where_was_i.next_step.trim().is_empty() {
                    out.push_str(&format!(
                        "  - next step: {}\n",
                        e.where_was_i.next_step.trim()
                    ));
                }
            }
        }

        out.push_str("\n## Now / Next tasks\n");
        if summary.tasks.is_empty() {
            out.push_str("None.\n");
        } else {
            for t in &summary.tasks {
                let p = t.p_level.map(|n| format!(" P{n}")).unwrap_or_default();
                out.push_str(&format!(
                    "- #{} [{}]{} ({}) {}\n",
                    t.id, t.bucket, p, t.status, t.title
                ));
            }
        }

        out.push_str("\n## Needs you\n");
        if summary.needs_you.is_empty() {
            out.push_str("Nothing waiting.\n");
        } else {
            for item in &summary.needs_you {
                let kind = match item.kind {
                    CrossProjectNeedsYouKind::Inbox => "inbox",
                    CrossProjectNeedsYouKind::ClaimedCriterion => "criterion",
                };
                out.push_str(&format!("- [{kind}] {}\n", item.summary));
            }
        }
        ok(out.trim_end().to_owned())
    }

    async fn home_open_project(&mut self, args: OpenProject) -> SocketResponseBody {
        let id = args.id.trim().to_owned();
        if id == TANGENTS_PROJECT {
            return error("Tangents cannot be opened via `home_open_project`");
        }
        let project = match self.db.get_project(id.clone()).await {
            Ok(Some(project)) => project,
            Ok(None) => return error(format!("unknown project `{id}`")),
            Err(e) => return error(format!("could not look up project `{id}`: {e}")),
        };
        if project.id == self.tracking.project.key() {
            return error(format!("project `{}` is already open", project.id));
        }
        if let Err(e) = crate::projects::check_working_dir(&project) {
            return error(e.to_string());
        }
        let prompt = args
            .prompt
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        match prompt {
            None => {
                let id = ProjectId(project.id.clone());
                match self.screens.home_writer() {
                    // Asked for on a joined screen: that one opens it, and this core stays.
                    Some(screen) if screen != ScreenId::OWNER => {
                        let opening = Event::Project(ProjectEvent::Opening { id });
                        self.screens.event(To::One(screen), opening);
                    }
                    _ => self.open_other_project(id, None).await,
                }
                ok(format!(
                    "opening project `{}` ({}).",
                    project.id, project.name
                ))
            }
            Some(prompt) => {
                let confirm = ProjectEvent::ConfirmOpen {
                    id: ProjectId(project.id.clone()),
                    name: project.name.clone(),
                    prompt,
                };
                self.emit_for(self.screens.home_writer(), Event::Project(confirm));
                ok(format!(
                    "pending confirmation: asked the user whether to open `{}` ({}) and send the \
                     initial prompt. Tell them to press Esc to leave the chat box, then y.",
                    project.id, project.name
                ))
            }
        }
    }

    fn home_create_project(&mut self, args: CreateProject) -> SocketResponseBody {
        let name = args.name.trim().to_owned();
        if name.is_empty() {
            return error("project name must not be empty");
        }
        let path = args
            .path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .map(|p| self.typed_folder(Path::new(&p)));
        if args.kind == ProjectKind::Code
            && let Some(p) = &path
            && !p.is_dir()
        {
            return error(format!(
                "path `{}` does not exist or is not a directory",
                p.display()
            ));
        }
        let kind_str = match args.kind {
            ProjectKind::Code => "code",
            ProjectKind::Research => "research",
        };
        // One screen only: two that both said yes would make two projects.
        let confirm = ProjectEvent::ConfirmCreate {
            name: name.clone(),
            kind: args.kind,
            path,
        };
        self.emit_for(self.screens.home_writer(), Event::Project(confirm));
        ok(format!(
            "pending confirmation: asked the user whether to add {kind_str} project `{name}`. \
             Tell them to press Esc to leave the chat box, then y."
        ))
    }

    async fn find_non_tangents_project(&self, query: &str) -> Result<Option<Project>, DbError> {
        if query == TANGENTS_PROJECT {
            return Ok(None);
        }
        if let Some(project) = self.db.get_project(query.to_owned()).await? {
            return Ok(Some(project));
        }
        let projects = self.db.list_projects().await?;
        let needle = query.to_ascii_lowercase();
        Ok(projects
            .into_iter()
            .find(|p| p.id != TANGENTS_PROJECT && p.name.to_ascii_lowercase() == needle))
    }
}
