//! Registering the open folder as a project (ADR 0005), and the project state the core runs
//! on before and after.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dovetail_api::activity::ActivityKind;
use dovetail_api::agents::agent::{AgentId, AgentKind};
use dovetail_api::tracking::project::{ProjectEvent, ProjectId, ProjectSummary, RepoId};

use crate::engine::screens::{ScreenId, To};
use crate::engine::{Core, CoreHandler, serve};
use crate::paths::Paths;
use crate::project_admin::{self, ProjectOp};
use crate::projects::{self, Candidate, Project, ProjectError, Repo, Resolution};
use crate::recipe;
use crate::relocate;
use crate::socket::{self, SocketHandler};
use crate::storage::{AgentRow, DbError};

/// Registering the open folder as a project (ADR 0005).
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// Storage failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// How long a repo move waits for the sessions it stopped to exit: their shutdown grace, then a
/// second for the kill and reap ([`crate::engine::shutdown::QUIT_GRACE`]).
pub(crate) const MOVE_EXIT_WAIT: std::time::Duration =
    crate::engine::shutdown::QUIT_GRACE.saturating_add(std::time::Duration::from_secs(1));

/// A repo move between stopping the sessions whose folder changes and applying it.
#[derive(Debug)]
pub(crate) struct PendingMove {
    /// Which move this is ([`crate::tracking::TrackingState::move_token`]).
    pub(crate) token: u64,
    /// What it will do.
    pub(crate) plan: relocate::MovePlan,
    /// The stopped sessions not exited yet.
    pub(crate) waiting: HashSet<AgentId>,
    /// The screen that asked for it.
    pub(crate) asker: Option<ScreenId>,
}

/// Why a blocking task gave no value: its own error, or the task itself failed.
#[derive(Debug, thiserror::Error)]
enum Blocking<E: std::fmt::Display> {
    #[error("{0}")]
    Failed(E),
    #[error("{what} did not run: {join}")]
    NotRun {
        what: &'static str,
        join: tokio::task::JoinError,
    },
}

/// A blocking task's value, or why there is none (`what` names the task).
fn blocking<T, E: std::fmt::Display>(
    joined: Result<Result<T, E>, tokio::task::JoinError>,
    what: &'static str,
) -> Result<T, Blocking<E>> {
    match joined {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(Blocking::Failed(e)),
        Err(join) => Err(Blocking::NotRun { what, join }),
    }
}

/// Whether `dir` is the user's home folder or holds it.
fn holds_home(dir: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| Path::new(&home).starts_with(dir))
}

/// The warning shown until the folder is a project.
pub(crate) use dovetail_api::activity::status::UNREGISTERED_WARNING;

/// The open folder: a registered project, one that is not a project yet (ADR 0005), or Home mode
/// (bare `dvtl` with no project open). It carries its key, so registering switches everything
/// named after it at once.
#[derive(Debug, Clone)]
pub(crate) enum ProjectState {
    Registered(Project),
    Unregistered {
        candidate: Candidate,
        /// `new-<pid>` until registration.
        key: String,
    },
    /// Bare `dvtl` launch in Home mode, with no project open.
    Home {
        /// `home-<pid>`.
        key: String,
    },
}

impl ProjectState {
    /// Whether the core launched in Home mode (bare `dvtl`, no project open).
    pub(crate) fn is_home(&self) -> bool {
        matches!(self, ProjectState::Home { .. })
    }

    /// The project id, `new-<pid>` before registration, or `home-<pid>` in Home mode. Names run
    /// directories, worktree directories, hook outcomes, to-do list ids and the worktree hook's
    /// `DOVETAIL_PROJECT`.
    pub(crate) fn key(&self) -> &str {
        match self {
            ProjectState::Registered(p) => &p.id,
            ProjectState::Unregistered { key, .. } | ProjectState::Home { key } => key,
        }
    }

    pub(crate) fn summary(&self, paths: &Paths) -> ProjectSummary {
        match self {
            ProjectState::Registered(p) => p.summary(paths),
            ProjectState::Unregistered { candidate, .. } => candidate.summary(),
            ProjectState::Home { .. } => ProjectSummary {
                id: ProjectId("home".into()),
                name: "Home".into(),
                repo_path: paths.home_dir(),
                ..ProjectSummary::default()
            },
        }
    }

    /// The open project's summary for [`dovetail_api::Snapshot::project`]: `None` in Home mode.
    pub(crate) fn summary_opt(&self, paths: &Paths) -> Option<ProjectSummary> {
        (!self.is_home()).then(|| self.summary(paths))
    }

    /// Where the coordinator, side chats and Ask run (ADR 0021 point 3): a registered project's
    /// `home/` folder, every repo attached with `--add-dir`; for a folder not registered yet
    /// (TUI only), the folder itself; for Home mode, `<data>/home/`.
    pub(crate) fn coordinator_folder(&self, paths: &Paths) -> PathBuf {
        match self {
            ProjectState::Registered(p) => p.home(paths),
            ProjectState::Unregistered { candidate, .. } => candidate.repo_path.clone(),
            ProjectState::Home { .. } => paths.home_dir(),
        }
    }

    /// The folders attached to the coordinator with `--add-dir`: every repo of a registered
    /// project that is not equal to or inside the coordinator's folder (ADR 0031), none for an
    /// unregistered folder (it runs in it).
    pub(crate) fn attached(&self, paths: &Paths) -> Vec<PathBuf> {
        let home = self.coordinator_folder(paths);
        let home_canon = home.canonicalize().unwrap_or(home);
        self.registered()
            .map(|p| {
                p.repos
                    .iter()
                    .filter(|r| {
                        let repo_canon = r.path.canonicalize().unwrap_or_else(|_| r.path.clone());
                        !repo_canon.starts_with(&home_canon)
                    })
                    .map(|r| r.path.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The repo `id`, or with `None` the first one. An unregistered folder is its own one repo
    /// (id 0, never stored), as is a registered working directory with no repos.
    pub(crate) fn repo(&self, id: Option<RepoId>) -> Option<Repo> {
        match self {
            ProjectState::Registered(p) => match id {
                Some(id) => p.repo(id),
                None => p.first_repo(),
            }
            .cloned()
            .or_else(|| p.folder_repo()),
            ProjectState::Unregistered { candidate, .. } => Some(match &candidate.git_common_dir {
                Some(git_common_dir) => Repo {
                    id: RepoId(0),
                    name: candidate.slug(),
                    path: candidate.repo_path.clone(),
                    git_common_dir: git_common_dir.clone(),
                    fingerprint: None,
                },
                // Transitional, as a registered folder project's (`Project::folder_repo`).
                None => Repo::folder(candidate.slug(), candidate.repo_path.clone()),
            }),
            ProjectState::Home { .. } => None,
        }
    }

    /// Every repo: a registered project's, or the unregistered folder as its one repo.
    pub(crate) fn repos(&self) -> Vec<Repo> {
        match self {
            ProjectState::Registered(p) => match p.folder_repo() {
                Some(folder) => vec![folder],
                None => p.repos.clone(),
            },
            ProjectState::Unregistered { .. } => self.repo(None).into_iter().collect(),
            ProjectState::Home { .. } => Vec::new(),
        }
    }

    /// The first repo's folder: `:docs`, `:upgrade` and the research folder use it until a repo
    /// can be named there. `None` for a research project.
    pub(crate) fn first_repo_path(&self) -> Option<PathBuf> {
        self.repo(None).map(|r| r.path)
    }

    /// A research project: code paths that need a repo (slices, worktrees, git) check this.
    pub(crate) fn is_research(&self) -> bool {
        self.is_home() || self.registered().is_some_and(Project::is_research)
    }

    pub(crate) fn registered(&self) -> Option<&Project> {
        match self {
            ProjectState::Registered(p) => Some(p),
            ProjectState::Unregistered { .. } | ProjectState::Home { .. } => None,
        }
    }

    /// The repo agent `row` works in (ADR 0021): a slice's stored repo, or the first when it has
    /// none stored (slices from before the migration); a subagent's parent's (`find` looks rows
    /// up by id); for any other agent, the first repo. `None` in a project with no repos, when
    /// the repo was removed, or when a subagent's parent is not found.
    pub(crate) fn repo_of<'a>(
        &self,
        row: &'a AgentRow,
        find: impl Fn(&AgentId) -> Option<&'a AgentRow>,
    ) -> Option<Repo> {
        let mut row = row;
        loop {
            match (row.agent.kind, &row.agent.parent) {
                (AgentKind::Subagent { .. }, Some(parent)) if *parent != row.agent.id => {
                    row = find(parent)?;
                }
                (kind, _) if kind.works_in_repo() => return self.repo(row.repo),
                _ => return self.repo(None),
            }
        }
    }

    /// The working directory of `agent`'s session: a slice's worktree (or, without git, the
    /// folder of `repo`, the repo it works in: [`Self::repo_of`]), a tangent's Tangents' folder
    /// whatever project runs it (ADR 0017), else the coordinator's folder (ADR 0021).
    pub(crate) fn session_cwd(
        &self,
        paths: &Paths,
        agent: &dovetail_api::agents::agent::Agent,
        repo: impl FnOnce() -> Option<Repo>,
    ) -> PathBuf {
        match (agent.kind, &agent.worktree) {
            (kind, Some(w)) if kind.works_in_repo() => w.path.clone(),
            (kind, None) if kind.works_in_repo() => {
                repo().map_or_else(|| self.coordinator_folder(paths), |r| r.path)
            }
            (AgentKind::Tangent, _) => {
                paths.project_dir(dovetail_api::agents::tangent::TANGENTS_PROJECT)
            }
            (AgentKind::Home, _) => paths.home_dir(),
            (AgentKind::Ideate, _) => paths.ideate_dir(self.key()),
            _ => self.coordinator_folder(paths),
        }
    }
}

impl Core {
    /// Every registered project as the UI lists it, with Home's counts (ADR 0021).
    pub(crate) async fn project_summaries(&self) -> Result<Vec<ProjectSummary>, DbError> {
        let projects = self.db.list_projects().await?;
        let mut out = Vec::with_capacity(projects.len());
        for project in &projects {
            out.push(self.project_summary(project).await);
        }
        Ok(out)
    }

    /// One project as the UI lists it, with its counts (zero, logged, when they cannot be read).
    pub(crate) async fn project_summary(&self, project: &Project) -> ProjectSummary {
        let mut summary = project.summary(&self.paths);
        match self
            .db
            .project_counts(self.paths.state_db(&project.id))
            .await
        {
            Ok(counts) => summary.counts = counts,
            Err(e) => tracing::warn!(project = %project.id, "reading its counts: {e}"),
        }
        summary
    }

    /// One of the five project commands (ADR 0021). Any project may be changed; when it is the
    /// open one, the core takes the change in at once ([`Core::open_project_changed`]).
    pub(crate) async fn project_op(&mut self, op: ProjectOp) {
        let open = self.tracking.project.registered().map(|p| p.id.clone());
        let is_open = op
            .project()
            .is_some_and(|id| open.as_deref() == Some(id.0.as_str()));
        if is_open && let ProjectOp::RemoveRepo { repo, .. } = &op {
            let busy: Vec<String> = self
                .agents
                .rows
                .values()
                // An area is off between jobs; what it did last is no reason to keep a repo.
                .filter(|r| r.agent.kind == AgentKind::Slice || self.area_has_job(&r.agent.id))
                .filter(|r| self.repo_of(&r.agent.id).is_some_and(|x| x.id == *repo))
                .map(|r| r.agent.name.clone())
                .collect();
            if !busy.is_empty() {
                return self.fail(ProjectError::RepoInUse(busy.join(", ")).to_string());
            }
        }
        let creating = matches!(op, ProjectOp::Create { .. });
        // `start` runs git and reads files: off the loop's thread.
        let (db, paths, config) = (self.db.clone(), self.paths.clone(), self.config.clone());
        let started = tokio::task::spawn_blocking(move || op.start(&db, &paths, &config)).await;
        let pending = match blocking(started, "the project change") {
            Ok(pending) => pending,
            Err(e) => return self.fail(e),
        };
        let project = match pending.await {
            Ok(project) => project,
            Err(e) => return self.fail(e.to_string()),
        };
        if creating {
            match project_admin::write_starter_recipe(&self.paths, &self.config, &project) {
                Ok(_) => {}
                Err(e) => tracing::warn!(project = %project.id, "writing its starter recipe: {e}"),
            }
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!("project {} created", project.name),
            );
        }
        let summary = self.project_summary(&project).await;
        self.emit(dovetail_api::Event::Project(ProjectEvent::Upserted(
            summary,
        )));
        if is_open {
            self.open_project_changed(project).await;
        }
    }

    /// The open project changed in the registry: its account takes effect at each session's
    /// next start, its repos at the coordinator's (ADR 0021 point 4), and a `working_dir` change
    /// restarts the coordinator in the new folder and rebuilds research files (ADR 0031).
    async fn open_project_changed(&mut self, new: Project) {
        let Some(old) = self.tracking.project.registered().cloned() else {
            return;
        };
        self.tracking.project = ProjectState::Registered(new.clone());
        if old.account != new.account {
            self.sessions.claude = crate::engine::project_claude_home(
                &self.paths,
                &self.config,
                &self.tracking.project,
            );
            self.profile_error_notice();
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "{} now runs under {}; running sessions keep theirs until they next start",
                    new.name,
                    new.account.as_deref().unwrap_or("the default account")
                ),
            );
        }
        let working_dir_changed = old.working_dir != new.working_dir;
        if working_dir_changed {
            let old_dir = old.home(&self.paths);
            let new_dir = new.home(&self.paths);
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "working directory changed to {}; files in {} were left untouched",
                    new_dir.display(),
                    old_dir.display()
                ),
            );
            self.rebuild_research_files().await;
            self.restart_for_working_dir(&old_dir, &new_dir).await;
            self.send_snapshot(To::All).await;
        }
        let mut lines = Vec::new();
        for repo in new.repos.iter().filter(|r| old.repo(r.id).is_none()) {
            lines.push(format!(
                "repo `{}` attached at {}",
                repo.name,
                repo.path.display()
            ));
        }
        for repo in old.repos.iter().filter(|r| new.repo(r.id).is_none()) {
            lines.push(format!(
                "repo `{}` detached ({})",
                repo.name,
                repo.path.display()
            ));
        }
        if !lines.is_empty() {
            let text = format!(
                "Dovetail: {}. Start slices with `project_start_slice` and name the repo with \
                 `repo` when there are several.",
                lines.join("; ")
            );
            for line in &lines {
                self.activity(ActivityKind::Lifecycle, None, line.clone());
            }
            self.reattach_coordinator(text);
        }
        if working_dir_changed || old.repos != new.repos {
            self.idea_places_changed();
        }
    }

    /// `:project move` (ADR 0033 point 1): re-points a repo of the open project that the user
    /// moved. Refused while the coordinator or an agent the move touches has a turn running.
    /// Idle slices and other agents keep running: their Claude Code state follows them when they
    /// next start ([`Core::carry_on_start`]). Only a coordinator whose folder changes is stopped
    /// first, since it restarts anyway; the move goes on once it has exited
    /// ([`Core::finish_move`]). Afterwards the coordinator restarts resumed (new `--add-dir`,
    /// maybe a new folder).
    pub(crate) async fn move_repo(
        &mut self,
        project: ProjectId,
        repo: Option<String>,
        to: PathBuf,
        force: bool,
    ) {
        let Some(open) = self
            .tracking
            .project
            .registered()
            .filter(|p| p.id == project.0)
            .cloned()
        else {
            return self.fail(relocate::RelocateError::NotOpen(project.0).to_string());
        };
        if self.tracking.moving.is_some() {
            return self.fail("a repo move is already waiting for its sessions to stop");
        }
        let rows: Vec<AgentRow> = self.agents.rows.values().cloned().collect();
        let (db, paths) = (self.db.clone(), self.paths.clone());
        let planned = tokio::task::spawn_blocking(move || {
            relocate::plan_move(&db, &paths, &open, &rows, repo.as_deref(), &to, force)
        })
        .await;
        let plan = match blocking(planned, "the move") {
            Ok(plan) => plan,
            Err(e) => return self.fail(e),
        };
        let busy = self.busy_for_move(&plan);
        if !busy.is_empty() {
            return self.fail(relocate::RelocateError::Busy(busy.join(", ")).to_string());
        }
        // The coordinator restarts after a move anyway: stop it now, and carry its state once it
        // has exited, never under a live writer. Other live agents keep running.
        let mut waiting = HashSet::new();
        for moved in &plan.agents {
            if moved.agent.0 != crate::engine::COORDINATOR {
                continue;
            }
            if let Some(live) = self.sessions.live.get_mut(&moved.agent) {
                live.stopping = true;
                live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
                waiting.insert(moved.agent.clone());
            }
        }
        self.tracking.move_token += 1;
        let token = self.tracking.move_token;
        let empty = waiting.is_empty();
        self.tracking.moving = Some(PendingMove {
            token,
            plan,
            waiting,
            asker: self.screens.asker,
        });
        if empty {
            return self.finish_move(token).await;
        }
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            tokio::time::sleep(MOVE_EXIT_WAIT).await;
            let _ = inputs.send(crate::engine::Input::MoveSessionsStopped { token });
        });
    }

    /// A session exited: when it was the last one a repo move waits for, the move goes on.
    pub(crate) fn move_session_exited(&mut self, agent: &AgentId) {
        let Some(pending) = self.tracking.moving.as_mut() else {
            return;
        };
        if pending.waiting.remove(agent) && pending.waiting.is_empty() {
            let token = pending.token;
            let _ = self
                .inputs
                .send(crate::engine::Input::MoveSessionsStopped { token });
        }
    }

    /// The second half of a repo move, once a stopped coordinator has exited or the wait ran
    /// out. Agents still running keep their Claude Code state where it is until they next start
    /// (a coordinator still running after the wait is named in the note); everything else is
    /// applied.
    pub(crate) async fn finish_move(&mut self, token: u64) {
        let Some(PendingMove { plan, .. }) = self
            .tracking
            .moving
            .take_if(|pending| pending.token == token)
        else {
            return;
        };
        let running: HashSet<AgentId> = plan
            .agents
            .iter()
            .filter(|a| self.sessions.live.contains_key(&a.agent))
            .map(|a| a.agent.clone())
            .collect();
        let (db, paths) = (self.db.clone(), self.paths.clone());
        let applied = {
            let (plan, running) = (plan.clone(), running.clone());
            tokio::task::spawn_blocking(move || relocate::apply_move(&db, &paths, &plan, &running))
                .await
        };
        let report = match blocking(applied, "the move") {
            Ok(report) => report,
            Err(e) => return self.fail(e),
        };
        for kept in plan.agents.iter().filter(|a| running.contains(&a.agent)) {
            self.notice(
                &kept.agent,
                format!(
                    "Its folder moved to {}. This session keeps running from the old path; it \
                     works in the new one from its next start.",
                    kept.to.display()
                ),
            );
        }
        self.tracking.project = ProjectState::Registered(report.project.clone());
        let ids: Vec<AgentId> = self.agents.rows.keys().cloned().collect();
        for id in ids {
            let transcript = report
                .agents
                .iter()
                .find(|a| a.agent == id)
                .map(|a| a.transcript.clone());
            self.update_agent(&id, |row| {
                if let Some(w) = &mut row.agent.worktree
                    && let Some(new) =
                        crate::session::carry::rebase(&w.path, &report.from, &report.to)
                {
                    w.path = new;
                }
                if let Some(transcript) = transcript {
                    row.transcript_path = transcript;
                }
            });
        }
        let summary = report.summary();
        self.activity(ActivityKind::Lifecycle, None, summary.clone());
        let project_summary = self.project_summary(&report.project).await;
        self.emit(dovetail_api::Event::Project(ProjectEvent::Upserted(
            project_summary,
        )));
        self.emit(dovetail_api::Event::Project(ProjectEvent::Moved {
            project: ProjectId(report.project.id.clone()),
            repo: report.repo.clone(),
            from: report.from.clone(),
            to: report.to.clone(),
            summary,
            old_link: report.old_link.clone(),
        }));
        if report.working_dir.is_some() {
            self.rebuild_research_files().await;
        }
        self.reattach_coordinator(format!(
            "Dovetail: repo `{}` moved from {} to {}; use the new path from now on. Old paths in \
             the history were left as they were.",
            report.repo,
            report.from.display(),
            report.to.display()
        ));
        self.idea_places_changed();
    }

    /// The live sessions a move must wait for, by name: the coordinator, the repo's slices and
    /// their subagents, and any agent whose folder changes, while a turn runs.
    fn busy_for_move(&self, plan: &relocate::MovePlan) -> Vec<String> {
        self.agents
            .rows
            .values()
            .filter(|r| {
                r.agent.kind == AgentKind::Coordinator
                    || plan.agents.iter().any(|a| a.agent == r.agent.id)
                    || ((r.agent.kind.works_in_repo()
                        || matches!(r.agent.kind, AgentKind::Subagent { .. }))
                        && self
                            .repo_of(&r.agent.id)
                            .is_some_and(|x| x.id == plan.repo.id))
            })
            .filter(|r| {
                self.sessions
                    .live
                    .get(&r.agent.id)
                    .is_some_and(|live| live.turn.busy())
            })
            .map(|r| r.agent.name.clone())
            .collect()
    }

    /// Accepting [`ProjectEvent::LooksMoved`] (ADR 0033 point 2): re-points `repo` of the
    /// registered project `project`, which this app does not have open, to `to`, the folder
    /// this app is on, then opens the project the way the switcher does. Refused when another
    /// Dovetail has the project open. The move's Activity note goes into the project's own
    /// history ([`relocate::adopt_moved`]), not this folder's.
    pub(crate) async fn adopt_moved(&mut self, project: ProjectId, repo: String, to: PathBuf) {
        if self.tracking.project.registered().is_some() {
            return self.fail("this folder is a project already: use :project move");
        }
        let paths = self.paths.clone();
        let id = project.0.clone();
        let moved =
            tokio::task::spawn_blocking(move || relocate::adopt_moved(&paths, &id, &repo, &to))
                .await;
        match blocking(moved, "the move") {
            Ok(_) => self.open_other_project(project, None).await,
            Err(e) => self.fail(e),
        }
    }

    /// Removes the symlink a move left at a repo's old path, after checking it is one to `to`,
    /// the repo's new path.
    pub(crate) async fn remove_old_link(&mut self, path: PathBuf, to: PathBuf) {
        let link = path.clone();
        let removed =
            tokio::task::spawn_blocking(move || relocate::remove_old_link(&link, &to)).await;
        match blocking(removed, "the symlink removal") {
            Ok(()) => self.activity(
                ActivityKind::Lifecycle,
                None,
                format!("removed the symlink at {}", path.display()),
            ),
            Err(e) => self.fail(e),
        }
    }

    /// Gets the coordinator onto the project's current repos: an idle one is restarted at once
    /// (a resume, with the new `--add-dir` flags) and told `note`; a working one when its turn
    /// ends; one not running hears it at its next start, which has the new flags anyway.
    pub(crate) fn reattach_coordinator(&mut self, note: String) {
        let id = AgentId(crate::engine::COORDINATOR.into());
        let Some(live) = self.sessions.live.get_mut(&id) else {
            self.hold_for_coordinator(note);
            return;
        };
        // A second change before the restart adds to the note rather than replace it.
        self.tracking.reattach = Some(match self.tracking.reattach.take() {
            Some(earlier) => format!("{earlier}\n{note}"),
            None => note,
        });
        if !live.turn.busy() && self.quitting.is_none() {
            live.stopping = true;
            live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
        }
    }

    /// The coordinator's turn ended: a pending reattach or fresh restart stops it now.
    pub(crate) fn reattach_after_turn(&mut self) {
        if (self.tracking.reattach.is_none() && self.agents.pending_fresh.is_none())
            || self.quitting.is_some()
        {
            return;
        }
        let id = AgentId(crate::engine::COORDINATOR.into());
        if let Some(live) = self.sessions.live.get_mut(&id)
            && !live.turn.busy()
            && !live.stopping
        {
            live.stopping = true;
            live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
        }
    }

    /// `:project new <name> --research` (decided 2026-11-11): registers a research project and
    /// makes its state folder, where its sessions will run. The open project stays open; the
    /// fresh snapshot lists the new one in the switcher.
    pub(crate) async fn new_research_project(&mut self, name: String) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return self.fail(crate::projects::ProjectError::NoName.to_string());
        }
        let project = match self
            .db
            .register_research(crate::projects::slug(&name), name.clone())
            .await
        {
            Ok(Some(project)) => project,
            Ok(None) => {
                return self.fail(crate::projects::ProjectError::NameTaken(name).to_string());
            }
            Err(e) => return self.fail(e.to_string()),
        };
        let path = self.paths.project_dir(&project.id);
        if let Err(source) = std::fs::create_dir_all(&path) {
            let error = crate::projects::ProjectError::Folder { path, source };
            return self.fail(error.to_string());
        }
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!(
                "research project {} created as {}: <leader>pp opens it",
                project.name, project.id
            ),
        );
        // The project list changed: there is no event for that, so resend the state.
        self.send_snapshot(To::All).await;
    }

    /// The user picked another project in the switcher (B24): remember it for the binary, tell
    /// the UI, and quit the way `:q` does (sessions end and resume when the project is opened
    /// again).
    pub(crate) async fn open_other_project(
        &mut self,
        id: dovetail_api::tracking::project::ProjectId,
        prompt: Option<String>,
    ) {
        if self.quitting.is_some() {
            return;
        }
        if id.0 == self.tracking.project.key() {
            return self.fail(format!("{} is already open", id.0));
        }
        match self.db.get_project(id.0.clone()).await {
            Ok(Some(project)) => {
                if let Err(e) = crate::projects::check_working_dir(&project) {
                    return self.fail(e.to_string());
                }
            }
            Ok(None) => {
                return self.fail(crate::projects::ProjectError::UnknownId(id.0).to_string());
            }
            Err(e) => return self.fail(e.to_string()),
        }
        let recorded = match self.switch_to.lock() {
            Ok(mut slot) => {
                *slot = Some(crate::engine::shutdown::SwitchTarget {
                    id: id.0.clone(),
                    prompt,
                });
                true
            }
            Err(_) => false,
        };
        if !recorded {
            return self.fail("could not record the project to open");
        }
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("opening project {}", id.0),
        );
        self.emit(dovetail_api::Event::Project(ProjectEvent::Opening { id }));
        self.begin_quit();
    }

    /// Re-scans every registered non-Tangents project's `state.db` read-only and emits
    /// [`ProjectEvent::CrossProjectNeedsYou`].
    #[allow(dead_code)] // Used by Stage 2/3 Home refresh paths.
    pub(crate) async fn refresh_cross_project_needs_you(&mut self) {
        match self.db.cross_project_needs_you(self.paths.clone()).await {
            Ok(items) => self.emit(dovetail_api::Event::Project(
                ProjectEvent::CrossProjectNeedsYou(items),
            )),
            Err(e) => tracing::warn!("scanning cross-project needs you: {e}"),
        }
    }

    /// Registers a folder other than the open one: `path` as the user typed it, else the folder
    /// `dvtl` was started in. The open project stays open.
    pub(crate) async fn add_folder(&mut self, path: PathBuf) {
        let typed = !path.as_os_str().is_empty();
        let dir = match (&self.options.launch_cwd, typed) {
            (_, true) => self.typed_folder(&path),
            (Some(cwd), false) if !holds_home(cwd) => cwd.clone(),
            // Started from the home folder, which nobody means to add whole.
            _ => return self.fail("which folder? :project add <path>"),
        };
        let db = self.db.clone();
        // Runs git and reads files: off the loop's thread.
        let added = tokio::task::spawn_blocking(move || match projects::locate(&db, &dir)? {
            Resolution::Registered(project) => Ok((project, false)),
            Resolution::Candidate(candidate)
            | Resolution::Moved { candidate, .. }
            | Resolution::AmbiguousMove { candidate, .. } => {
                projects::register(&db, &candidate).map(|p| (p, true))
            }
            Resolution::Home => Err(ProjectError::NotRegistered(dir)),
        })
        .await;
        let project = match blocking(added, "adding the project") {
            Ok((project, true)) => project,
            Ok((project, false)) => {
                return self.fail(format!(
                    "{} is already a project: <leader>pp opens it",
                    project.name
                ));
            }
            Err(e) => return self.fail(e),
        };
        self.write_starter_recipe(&project);
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("project {} added", project.name),
        );
        let summary = self.project_summary(&project).await;
        self.emit(dovetail_api::Event::Project(ProjectEvent::Upserted(
            summary,
        )));
    }

    /// A folder as the user says it: `~/x`, or relative to where `dvtl` was started.
    pub(crate) fn typed_folder(&self, path: &Path) -> PathBuf {
        let path = project_admin::expand_home(path);
        match &self.options.launch_cwd {
            Some(cwd) => cwd.join(path),
            None => path,
        }
    }

    /// Registers the open folder (ADR 0005): writes the in-memory state to the new project's
    /// `state.db`, writes a starter recipe when the project has none, listens on its socket, and
    /// sends a fresh snapshot. Returns the project and the starter recipe's path when one was
    /// written now (`None` when it was registered already or a recipe existed).
    pub(crate) async fn register_project(
        &mut self,
    ) -> Result<(Project, Option<PathBuf>), RegisterError> {
        let candidate = match &self.tracking.project {
            ProjectState::Registered(p) => return Ok((p.clone(), None)),
            ProjectState::Unregistered { candidate, .. } => candidate.clone(),
            ProjectState::Home { .. } => {
                return Err(RegisterError::Db(DbError::Refused(
                    "no folder is open: :project add <path>".into(),
                )));
            }
        };
        let working_dir = candidate
            .git_common_dir
            .is_none()
            .then(|| candidate.repo_path.clone());
        let project = self
            .db
            .register_project(
                candidate.slug(),
                candidate.name.clone(),
                working_dir,
                candidate.new_repo(),
            )
            .await?;
        if let Some(wd) = &project.working_dir
            && let Err(e) =
                crate::projects::ensure_git_exclude(wd, crate::projects::DOVETAIL_EXCLUDE)
        {
            tracing::warn!(project = %project.id, "updating .git/info/exclude: {e}");
        }
        self.db
            .persist_state(self.paths.state_db(&project.id))
            .await?;
        let path = self.paths.socket(&project.id);
        match socket::bind(&path) {
            Ok(listener) => {
                let handler: Arc<dyn SocketHandler> = Arc::new(CoreHandler {
                    inputs: self.inputs.clone(),
                });
                tokio::spawn(serve(listener, handler));
                self.mcp.extra_sockets.push(path);
            }
            Err(e) => tracing::warn!("project socket: {e}"),
        }
        let key = self.tracking.project.key().to_owned();
        self.write_features();
        self.persist("usage", self.db.move_usage(key, project.id.clone()));
        let old_lists = crate::sessions::task_list_prefix(self.tracking.project.key());
        crate::worktree::adopt_setup_state(&self.paths, self.tracking.project.key(), &project.id);
        self.tracking.project = ProjectState::Registered(project.clone());
        self.load_pipeline();
        let starter = self.write_starter_recipe(&project);
        // A recipe may already pick a profile; sessions that ran before keep theirs until they
        // next start (ADR 0009).
        self.sessions.claude =
            crate::engine::project_claude_home(&self.paths, &self.config, &self.tracking.project);
        self.profile_error_notice();
        // An agent that never ran takes the project id in its to-do list id. One that has run
        // keeps the id its process uses (its lists live there), across every later resume.
        let new_lists = crate::sessions::task_list_prefix(&project.id);
        let ids: Vec<AgentId> = self
            .agents
            .rows
            .values()
            .filter(|r| {
                r.transcript_path.is_none() && !self.sessions.live.contains_key(&r.agent.id)
            })
            .map(|r| r.agent.id.clone())
            .collect();
        for id in ids {
            self.update_agent(&id, |row| {
                if let Some(list) = &mut row.task_list_id
                    && let Some(rest) = list.strip_prefix(&old_lists)
                {
                    *list = format!("{new_lists}{rest}");
                }
            });
        }
        self.activity
            .warnings
            .retain(|w| w.id.0 != UNREGISTERED_WARNING);
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!(
                "{} added as project {}",
                candidate.repo_path.display(),
                project.id
            ),
        );
        // The project itself changed: there is no event for that, so resend the state.
        self.send_snapshot(To::All).await;
        Ok((project, starter))
    }

    /// Writes `~/.config/dovetail/projects/<id>.toml` from [`recipe::starter`] unless a file is
    /// there already (task #31): it is never overwritten. The path when written; a failure is
    /// noted in the activity log and registration goes on without it.
    fn write_starter_recipe(&mut self, project: &Project) -> Option<PathBuf> {
        match project_admin::write_starter_recipe(&self.paths, &self.config, project) {
            Ok(written) => written,
            Err(e) => {
                let path = self.paths.recipe(&project.id);
                self.activity(
                    ActivityKind::Lifecycle,
                    None,
                    format!("could not write the starter recipe {}: {e}", path.display()),
                );
                None
            }
        }
    }

    /// The profile picker after `:project add` chose `profile` (task #31): uncomments it in the
    /// starter recipe just written. Sessions that already run keep their account until they next
    /// start (ADR 0009).
    pub(crate) fn set_recipe_profile(
        &mut self,
        id: dovetail_api::tracking::project::ProjectId,
        profile: String,
    ) {
        let Some(project) = self
            .tracking
            .project
            .registered()
            .filter(|p| p.id == id.0)
            .cloned()
        else {
            return self.fail(format!("{} is not the open project", id.0));
        };
        if !self.config.profiles.contains_key(&profile) {
            return self.fail(format!("config.toml lists no profile {profile}"));
        }
        let path = self.paths.recipe(&project.id);
        let updated = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| recipe::set_profile_text(&text, &profile));
        let Some(text) = updated else {
            return self.fail(format!(
                "could not set the profile: add `profile = \"{profile}\"` to {} by hand",
                path.display()
            ));
        };
        if let Err(e) = std::fs::write(&path, text) {
            return self.fail(format!("could not write {}: {e}", path.display()));
        }
        self.sessions.claude =
            crate::engine::project_claude_home(&self.paths, &self.config, &self.tracking.project);
        self.profile_error_notice();
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("{} now runs under profile {profile}", project.id),
        );
    }
}
