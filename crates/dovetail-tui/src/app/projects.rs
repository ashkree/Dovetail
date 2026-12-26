//! Projects: the project switcher (`<leader>pp`, `:project`), opening another project (B24),
//! `:project new <name> --research` (research-only projects, decided 2026-11-11), and
//! `:project dir` (the project's working directory, ADR 0031) and `:project move` (a repo the
//! user moved, ADR 0033).

use dovetail_api::{
    Command,
    activity::status::UNREGISTERED_WARNING,
    agents::agent::AgentStatus,
    tracking::project::{ProjectCommand, ProjectId, ProjectKind},
};

use std::path::PathBuf;

use crate::keymap::command::{self, ProjectDir};
use crate::layout::region::{BufferKind, RegionId};

use super::overlay::{Overlay, Purpose};
use super::{App, Confirm, Then};
use crate::overlay::picker::Picker;
use crate::overlay::switcher;

/// What `:project move` says without a path.
const MOVE_USAGE: &str = "usage: :project move [<repo>] <path> (move the folder first; Dovetail \
                          re-points the repo)";

/// What `:project new` says when it is not given a name and `--research`.
const NEW_USAGE: &str = "usage: :project new <name> --research (for a folder of yours: \
                         :project add <path>)";

impl App {
    /// `<leader>pp`: every registered project, research ones marked.
    pub(super) fn open_project_picker(&mut self) {
        let items = switcher::project_items(&self.snap, &self.theme);
        if items.is_empty() {
            self.note = Some(
                "no projects yet: :project add <path> adds a folder, :project new <name> --research \
                 makes a research project"
                    .into(),
            );
            return;
        }
        self.open_overlay(Overlay::Picker(
            Picker::new("Projects", items),
            Purpose::Open,
        ));
    }

    /// On the first snapshot: outside a project (an unregistered folder) the home screen shows
    /// in the main region; inside one the app opens on the coordinator as before.
    pub(super) fn show_home_at_launch(&mut self) {
        if std::mem::replace(&mut self.launched, true) {
            return;
        }
        let unregistered = self
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        if unregistered || self.snap.started_at_home {
            self.show_home(true);
        }
    }

    /// A project was picked: ask, then the core quits and the app starts again on it.
    pub(super) fn pick_project(&mut self, id: ProjectId) {
        let Some(project) = self.snap.projects.iter().find(|p| p.id == id) else {
            return;
        };
        if self.snap.project.as_ref().is_some_and(|p| p.id == id) {
            self.note = Some(format!("{} is already open", project.name));
            return;
        }
        let unregistered = self
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        let running = self
            .snap
            .agents
            .iter()
            .any(|a| a.kind.is_session() && a.status == AgentStatus::Working);
        let why = if unregistered {
            "This folder is not a project yet, so its chat is lost. "
        } else if running {
            "A turn is running. "
        } else {
            ""
        };
        self.confirm = Some(Confirm::new(
            format!(
                "{why}Open {}? This project's sessions stop and resume when you come back.",
                project.name
            ),
            Then::Commands(vec![Command::Project(ProjectCommand::Open {
                id,
                prompt: None,
            })]),
        ));
    }

    /// Whether the app is open on a folder that is not a project yet.
    pub(super) fn folder_unregistered(&self) -> bool {
        self.snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING)
    }

    /// `:project add [<path>]`: that folder, else the open one, else (on Home) the one `dvtl`
    /// was started in. The core registers it; no agent is asked.
    pub(super) fn add_project(&mut self, arg: &str) {
        let open = self.snap.project.as_ref().map(|p| p.repo_path.clone());
        self.pending.adding_project = !arg.is_empty() || open.is_none();
        let path = if arg.is_empty() {
            open.unwrap_or_default()
        } else {
            arg.into()
        };
        self.outbox
            .push(Command::Project(ProjectCommand::Register { path }));
    }

    /// `:project new <name> --research`. Only research projects are made this way: a code
    /// project is a folder of the user's, added from inside it.
    pub(super) fn new_project(&mut self, arg: &str) {
        let Some(name) = crate::keymap::command::parse_new_research_project(arg) else {
            self.note = Some(NEW_USAGE.into());
            return;
        };
        self.note = Some(format!("creating research project {name}"));
        self.pending.new_project = Some(name.clone());
        self.outbox
            .push(Command::Project(ProjectCommand::NewResearch { name }));
    }

    /// `:project dir [<path> | --clear]` on the open project. The core expands `~`, creates the
    /// folder and refuses one another project has; its refusal shows in the status line.
    pub(super) fn project_dir(&mut self, arg: &str) {
        let unregistered = self
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        let Some(project) = self.snap.project.as_ref().filter(|_| !unregistered) else {
            self.note = Some("this folder is not a project yet: :project add keeps it".into());
            return;
        };
        let id = project.id.clone();
        let path = match command::parse_project_dir(arg) {
            ProjectDir::Show => {
                self.note = Some(match &project.working_dir {
                    Some(dir) => format!("{}'s folder is {}", project.name, dir.display()),
                    None => format!(
                        "{} uses Dovetail's internal folder: :project dir <path> sets one",
                        project.name
                    ),
                });
                return;
            }
            ProjectDir::Clear => {
                self.note = Some(format!(
                    "{} goes back to Dovetail's internal folder",
                    project.name
                ));
                None
            }
            ProjectDir::Set(path) => {
                self.note = Some(format!("setting {}'s folder to {path}", project.name));
                Some(path.into())
            }
        };
        self.outbox
            .push(Command::Project(ProjectCommand::SetWorkingDir { id, path }));
    }

    /// `:project move [<repo>] <path>` on the open project. The core checks the path is the same
    /// repo and that it has moved; its refusal shows in the status line.
    pub(super) fn move_repo(&mut self, arg: &str) {
        let unregistered = self
            .snap
            .warnings
            .iter()
            .any(|w| w.id.0 == UNREGISTERED_WARNING);
        let Some(project) = self.snap.project.as_ref().filter(|_| !unregistered) else {
            self.note = Some("this folder is not a project yet: :project add keeps it".into());
            return;
        };
        let names: Vec<&str> = project.repos.iter().map(|r| r.name.as_str()).collect();
        let Some(wanted) = command::parse_project_move(arg, &names) else {
            self.note = Some(MOVE_USAGE.into());
            return;
        };
        self.note = Some(format!(
            "moving {} to {}",
            wanted.repo.unwrap_or("the repo"),
            wanted.path
        ));
        self.outbox.push(Command::Project(ProjectCommand::MoveRepo {
            project: project.id.clone(),
            repo: wanted.repo.map(str::to_owned),
            to: wanted.path.into(),
            force: false,
        }));
    }

    /// The folder this app opened on looks like a registered repo that was moved here (ADR 0033
    /// point 2): asks whether to re-point it. `y` has the core do the move and open the project;
    /// `n` leaves the folder as it is, not a project yet.
    pub(super) fn offer_adopt_moved(
        &mut self,
        project: ProjectId,
        name: &str,
        repo: String,
        old_path: PathBuf,
        path: PathBuf,
    ) {
        self.confirm = Some(Confirm::new(
            format!(
                "This looks like {name}, moved from {}. Update its location?",
                old_path.display()
            ),
            Then::Commands(vec![Command::Project(ProjectCommand::AdoptMoved {
                project,
                repo,
                to: path,
            })]),
        ));
    }

    /// A repo was moved: say what was done, and when its old path is a symlink to the new one,
    /// ask whether to remove it (`to` is the repo's new path, which the link must resolve to).
    pub(super) fn repo_moved(&mut self, summary: String, old_link: Option<PathBuf>, to: PathBuf) {
        self.note = Some(summary);
        if let Some(path) = old_link {
            self.confirm = Some(Confirm::new(
                format!("Remove the symlink at {}?", path.display()),
                Then::Commands(vec![Command::Project(ProjectCommand::RemoveOldLink {
                    path,
                    to,
                })]),
            ));
        }
    }

    /// The snapshot that follows `:project new <name> --research` lists the project: asks
    /// whether to open it now. `y` switches as the project switcher does; `n` stays.
    pub(super) fn offer_new_project(&mut self) {
        let Some(name) = self.pending.new_project.take_if(|name| {
            self.snap
                .projects
                .iter()
                .any(|p| p.kind == ProjectKind::Research && p.name == *name)
        }) else {
            return;
        };
        let Some(project) = self
            .snap
            .projects
            .iter()
            .find(|p| p.kind == ProjectKind::Research && p.name == name)
        else {
            return;
        };
        let id = project.id.clone();
        self.offer_added(id, &name);
    }

    /// Says that a project was added and asks whether to open it. On Home the question waits
    /// while the user types ([`App::promote_confirm`]).
    pub(super) fn offer_added(&mut self, id: ProjectId, name: &str) {
        self.note = Some(format!("{name} was added"));
        let ask = Confirm::new(
            format!("{name} was added. Open it now?"),
            Then::Commands(vec![Command::Project(ProjectCommand::Open {
                id,
                prompt: None,
            })]),
        );
        if self.regions.buffer(RegionId::Main) == BufferKind::Home {
            self.waiting_confirms.push_back(ask.by_home());
            self.promote_confirm();
        } else {
            self.confirm = Some(ask);
        }
    }
}
