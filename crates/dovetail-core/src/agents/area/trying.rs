//! "Try it" (ADR 0040): the recipe's `try` command on a finished build, in one of the
//! project's code copies. It takes a copy as a job does ([`super::pool`]), and gives it back when
//! the user is done.

use std::path::PathBuf;

use dovetail_api::Event;
use dovetail_api::area::{Job, JobState};
use dovetail_api::effort::{BuildId, BuildStage, EffortEvent, TryState, Trying};
use tokio::sync::oneshot;

use super::AreaError;
use crate::code::command::{self, Handle};
use crate::code::copies;
use crate::engine::{Core, Input};
use crate::memory;
use crate::projects::Repo;
use crate::recipe::Recipe;
use crate::worktree::WorktreeError;

/// How many names the units of what is tried take turns with.
const TRY_UNITS: u64 = 8;

/// What the user is trying, or could not.
pub(crate) struct Try {
    now: Trying,
    /// Tells a late answer from this one's.
    run: u64,
    repo: Repo,
    /// The commit the build is at; none in a folder without git.
    commit: Option<String>,
    /// The code copy it is in, from when that is made ready.
    copy: Option<PathBuf>,
    /// While the command runs. Dropping it ends the command's watcher too.
    process: Option<(Handle, oneshot::Sender<()>)>,
}

impl super::Areas {
    pub(crate) fn trying(&self) -> Option<Trying> {
        self.trying.as_ref().map(|t| t.now.clone())
    }

    /// The code copy that is the user's now, also while it is made ready for something they no
    /// longer want.
    pub(super) fn tried_copy(&self) -> Option<PathBuf> {
        let trying = self.trying.as_ref().and_then(|t| t.copy.clone());
        trying.or_else(|| self.showing.clone())
    }
}

impl Core {
    fn whole_recipe(&self) -> Recipe {
        Recipe::load(&self.paths.recipe(self.tracking.project.key())).unwrap_or_else(|e| {
            tracing::warn!("{e}");
            Recipe::default()
        })
    }

    /// The recipe as it applies to `repo`.
    pub(super) fn recipe_for(&self, repo: &str) -> Recipe {
        self.whole_recipe().for_repo(repo)
    }

    /// Whether the project's recipe names something to try.
    pub(crate) fn can_try(&self) -> bool {
        self.whole_recipe().can_try()
    }

    /// The user may write a way to try it into the recipe while finished work waits for them.
    pub(crate) fn look_at_recipe(&mut self) {
        let mut builds = self
            .tracking
            .efforts
            .values()
            .filter_map(|e| e.build.as_ref());
        if builds.any(|b| b.stage == BuildStage::Try) && self.can_try() != self.agents.areas.can_try
        {
            self.trying_changed();
        }
    }

    pub(super) fn trying_changed(&mut self) {
        let now = self.agents.areas.trying();
        let can = self.can_try();
        self.agents.areas.can_try = can;
        self.emit(Event::Effort(EffortEvent::Trying { now, can }));
    }

    fn set_try_state(&mut self, state: TryState) {
        if let Some(t) = &mut self.agents.areas.trying {
            if matches!(state, TryState::Failed { .. }) {
                t.copy = None;
            }
            t.now.state = state;
        }
        self.trying_changed();
    }

    /// The user wants to try a build.
    pub(super) async fn try_build(&mut self, id: BuildId) -> Result<(), AreaError> {
        let (effort, build) = self.build(id)?;
        if build.stage != BuildStage::Try {
            return Err(AreaError::NotToTry(self.effort_name(effort)));
        }
        let (job, run) = self.last_done_job(id).await?;
        let Some((repo, git)) = self.repo_of_job(&run) else {
            return Err(AreaError::NoRepo);
        };
        if self.recipe_for(&repo.name).try_it.is_none() {
            return Err(AreaError::NothingToRun);
        }
        self.end_trying();
        self.agents.areas.last_try += 1;
        self.agents.areas.trying = Some(Try {
            now: Trying {
                build: id,
                state: TryState::Waiting {
                    on: self.copy_holder(),
                },
            },
            run: self.agents.areas.last_try,
            repo,
            commit: last_commit(&job).filter(|_| git),
            copy: None,
            process: None,
        });
        self.trying_changed();
        // The loop starts it when the copy is free.
        Ok(())
    }

    /// What has to end before something can be tried, in words.
    fn copy_holder(&self) -> String {
        let areas = &self.agents.areas;
        // One that waits gives its copy.
        let running = areas.active().find(|j| j.state == JobState::Running);
        match running.or(areas.active().next()) {
            Some(job) => format!("job {} in {}", job.id.0, self.area_name_of(job)),
            None => "the job before it, which is ending".into(),
        }
    }

    /// Starts what waits to be tried, once a code copy is free.
    pub(crate) fn start_next_try(&mut self) {
        let Some(t) = &self.agents.areas.trying else {
            return;
        };
        if !matches!(t.now.state, TryState::Waiting { .. }) {
            return;
        }
        let (run, repo) = (t.run, t.repo.clone());
        let Some(commit) = t.commit.clone() else {
            // No git: there is only the folder itself.
            if !self.folder_in_use(&repo) {
                self.run_try(repo.path);
            }
            return;
        };
        if self.agents.areas.showing.is_some() {
            return;
        }
        let Some(copy) = self.free_copy(&repo.path) else {
            return self.want_copy();
        };
        self.agents.areas.showing = Some(copy.clone());
        if let Some(t) = &mut self.agents.areas.trying {
            t.copy = Some(copy.clone());
        }
        self.set_try_state(TryState::Preparing);
        let recipe = self.recipe_for(&repo.name);
        let project = self.tracking.project.key().to_owned();
        let (paths, inputs) = (self.paths.clone(), self.inputs.clone());
        tokio::task::spawn_blocking(move || {
            let result =
                copies::show(&paths, &project, &repo.path, &copy, &commit, &recipe).map(|()| copy);
            let _ = inputs.send(Input::TryReady { run, result });
        });
    }

    pub(crate) fn on_try_ready(&mut self, run: u64, result: Result<PathBuf, WorktreeError>) {
        self.agents.areas.showing = None;
        let current = self
            .agents
            .areas
            .trying
            .as_ref()
            .is_some_and(|t| t.run == run);
        if !current || self.quitting.is_some() {
            return;
        }
        match result {
            Ok(copy) => {
                self.agents.areas.unsaved.remove(&copy);
                self.run_try(copy);
            }
            Err(WorktreeError::Unsafe(_)) if self.tries_elsewhere() => {}
            Err(WorktreeError::Unsafe(found)) => self.set_try_state(TryState::Failed {
                output: format!(
                    "The code copy has work that is not saved on a branch, and it stays \
                     there: {}",
                    if found.uncommitted.is_empty() {
                        "commits on no branch".to_owned()
                    } else {
                        found.uncommitted.join(", ")
                    }
                ),
            }),
            Err(e) => self.set_try_state(TryState::Failed {
                output: format!("The code copy could not be made ready: {e}"),
            }),
        }
    }

    /// The copy holds unsaved work of an earlier job: the loop takes another one if it may.
    fn tries_elsewhere(&mut self) -> bool {
        let Some(t) = &mut self.agents.areas.trying else {
            return false;
        };
        let (Some(copy), repo) = (t.copy.take(), t.repo.path.clone()) else {
            return false;
        };
        self.agents.areas.unsaved.insert(copy);
        let other = self.free_copy(&repo);
        if !other.is_some_and(|c| !self.agents.areas.unsaved.contains(&c)) {
            return false;
        }
        let on = self.copy_holder();
        self.set_try_state(TryState::Waiting { on });
        true
    }

    fn run_try(&mut self, folder: PathBuf) {
        let Some(t) = &self.agents.areas.trying else {
            return;
        };
        let run = t.run;
        let recipe = self.recipe_for(&t.repo.name);
        let Some(command) = recipe.try_command(&folder) else {
            let output = AreaError::NothingToRun.to_string();
            return self.set_try_state(TryState::Failed { output });
        };
        let gb = self.config.memory.slice_gb;
        let started = command::start(
            &self.sessions.scopes,
            self.try_unit(run),
            memory::cap_bytes(gb),
            &command,
            &folder,
            recipe.env_for(&folder),
        );
        let (mut child, handle, tail) = match started {
            Ok(started) => started,
            Err(e) => {
                let output = format!("`{command}` could not start: {e}");
                return self.set_try_state(TryState::Failed { output });
            }
        };
        let (stop, stopped) = oneshot::channel();
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = stopped => {
                    let _ = child.kill().await;
                    return;
                }
            };
            // The readers may still hold the last lines of output.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let failure = match status {
                Ok(s) if s.success() => None,
                Ok(s) => Some(tail.after(format!("`{command}` ended with an error ({s})"))),
                Err(e) => Some(tail.after(format!("waiting for `{command}`: {e}"))),
            };
            let _ = inputs.send(Input::TryEnded { run, failure });
        });
        if let Some(t) = &mut self.agents.areas.trying {
            t.process = Some((handle, stop));
        }
        self.set_try_state(TryState::Running);
    }

    /// The command ended by itself: the user closed what it opened, or it failed.
    pub(crate) fn on_try_ended(&mut self, run: u64, failure: Option<String>) {
        let Some(t) = self.agents.areas.trying.take_if(|t| t.run == run) else {
            return;
        };
        if let Some((handle, _)) = t.process {
            handle.kill();
        }
        if let Some(output) = failure {
            self.agents.areas.trying = Some(Try {
                now: Trying {
                    build: t.now.build,
                    state: TryState::Failed { output },
                },
                process: None,
                copy: None,
                ..t
            });
        }
        self.trying_changed();
    }

    /// Ends what is being tried and gives the copy back.
    pub(crate) fn stop_trying(&mut self) {
        if self.end_trying() {
            self.trying_changed();
        }
    }

    /// Ends it if it is `build` that is being tried.
    pub(super) fn stop_trying_build(&mut self, build: BuildId) {
        if self.agents.areas.trying().is_some_and(|t| t.build == build) {
            self.stop_trying();
        }
    }

    fn end_trying(&mut self) -> bool {
        let Some(t) = self.agents.areas.trying.take() else {
            return false;
        };
        if let Some((handle, stop)) = t.process {
            handle.kill();
            let _ = stop.send(());
        }
        true
    }

    /// The command's unit. The one before it may still be ending, so it has another name.
    fn try_unit(&self, run: u64) -> String {
        let name = format!("try-{}", run % TRY_UNITS);
        memory::unit_name(self.tracking.project.key(), &name)
    }

    /// After a crash the command may still run in the copy.
    pub(super) fn clear_stale_try(&self) {
        for run in 0..TRY_UNITS {
            let unit = self.try_unit(run);
            if let Some(cgroup) = self.sessions.scopes.cgroup(&unit) {
                memory::clear_stale_scope(&cgroup, &unit);
            }
        }
    }
}

/// The commit a finished job left.
pub(super) fn last_commit(job: &Job) -> Option<String> {
    job.passed.iter().rev().find_map(|p| p.commit.clone())
}
