//! Helpers: an area that is made for one job and closed after it. It has no paths and no notes,
//! and starts fresh. What the slices did, it does.

use dovetail_api::Event;
use dovetail_api::area::{Area, AreaEvent, AreaId, JobSize};
use dovetail_api::model::DriverKind;
use dovetail_api::task::{NewTask, TaskId};

use super::{AreaError, JobRequest, area_agent};
use crate::agents::DEFAULT_WORKER_MODEL;
use crate::engine::Core;
use crate::storage::{ModelChoice, QueuedSlice};

impl Core {
    /// The user starts a helper on a task, or on a new one made from `name` and `brief`.
    pub(super) async fn start_helper(
        &mut self,
        task: Option<TaskId>,
        name: &str,
        brief: String,
        repo: Option<String>,
    ) -> Result<(), AreaError> {
        let mut brief = brief;
        if let Some(task) = task {
            if let Some(job) = self.open_job_on(task) {
                return Err(AreaError::JobOpen(job.0, task.0));
            }
            // A new task takes its title from `name`; on one there is, it is part of the brief.
            brief = format!("{}\n\n{}", name.trim(), brief.trim())
                .trim()
                .to_owned();
        }
        let model = ModelChoice {
            model: self.own_model(),
            effort: None,
        };
        self.give_helper(task, name, brief, repo, model, DriverKind::Claude)
            .await?;
        Ok(())
    }

    async fn give_helper(
        &mut self,
        task: Option<TaskId>,
        name: &str,
        brief: String,
        repo: Option<String>,
        model: ModelChoice,
        driver: DriverKind,
    ) -> Result<String, AreaError> {
        // Before a task is made for it.
        let repo = self.pick_repo(repo.as_deref())?;
        let stages = self.unplanned(&JobSize::SMALL)?;
        let task = match task {
            Some(id) => {
                let task = self.task(id).await.ok_or(AreaError::NoTask(id.0))?;
                if self.plan_for(&task, None).await?.is_some() {
                    return Err(AreaError::PlannedSince);
                }
                id
            }
            None => {
                let new = NewTask {
                    title: name.trim().to_owned(),
                    notes: brief.trim().to_owned(),
                    p_level: None,
                    bucket: None,
                    follow_up_of: None,
                    pr: None,
                    related: Vec::new(),
                    effort: Default::default(),
                    criterion: None,
                };
                self.create_task(new, false).await?
            }
        };
        self.add_job(JobRequest {
            area: None,
            name: "a helper".into(),
            task,
            build: None,
            brief,
            stages,
            goes_on: None,
            repo: Some(repo.id).filter(|r| r.0 > 0),
            model,
            driver,
        })
        .await
    }

    /// The slices that waited for their turn at the update to helpers start as helpers.
    pub(crate) async fn adopt_queued_slices(&mut self) {
        let queue = match self.db.load_queue().await {
            Ok(queue) => queue,
            Err(e) => return tracing::warn!("reading the slices that waited: {e}"),
        };
        for queued in queue {
            let QueuedSlice {
                id,
                task,
                name,
                brief,
                repo,
                model_choice,
                driver,
                ..
            } = queued;
            let model = match model_choice {
                Some(choice) => Ok(choice),
                None => {
                    let own = (driver == DriverKind::Claude).then(|| self.own_model());
                    let model = self.model_for(driver, own.as_deref());
                    model.map(|model| ModelChoice {
                        model,
                        effort: None,
                    })
                }
            };
            let given = match model {
                Ok(model) => {
                    self.give_helper(task, &name, brief.clone(), repo, model, driver)
                        .await
                }
                Err(e) => Err(e),
            };
            self.tell_coordinator(match given {
                Ok(text) => format!(
                    "slice {name} was waiting for its turn. There are no new slices any more: a \
                     helper does it. {text}"
                ),
                Err(e) => format!(
                    "slice {name} was waiting for its turn. There are no new slices any more, and \
                     no helper could start in its place: {e}. Its brief:\n\n{brief}"
                ),
            });
            self.persist("the slices that waited", self.db.dequeue_slice(id));
        }
    }

    /// The model of a helper nobody chose one for: the user's default, if `config.toml` has one.
    fn own_model(&self) -> String {
        let own = self.config.default_model.as_deref();
        own.unwrap_or(DEFAULT_WORKER_MODEL).to_owned()
    }

    /// The model a worker on `driver` gets.
    pub(super) fn model_for(
        &self,
        driver: DriverKind,
        asked: Option<&str>,
    ) -> Result<String, AreaError> {
        if self.options.drivers.get(driver).is_none() {
            return Err(AreaError::NoDriver(driver));
        }
        let model = match (asked, driver) {
            (Some(model), _) => model.trim(),
            (None, DriverKind::Claude) => DEFAULT_WORKER_MODEL,
            (None, other) => return Err(AreaError::DriverModel(other)),
        };
        self.check_model(driver, model)?;
        Ok(model.to_owned())
    }

    /// A helper with no job yet.
    pub(super) async fn make_helper(&mut self) -> Result<AreaId, AreaError> {
        let free = |name: &String| self.area_name(name, None).is_ok();
        let name = (1..).map(|n| format!("Helper {n}")).find(free);
        let mut area = Area {
            id: AreaId(0),
            name: name.unwrap_or_default(),
            paths: Vec::new(),
            notes: String::new(),
            colour: 0,
            last_on_ms: None,
            jobs: Vec::new(),
            helper: true,
        };
        area.id = self.db.insert_area(area.clone()).await?;
        let id = area.id;
        self.agents.areas.all.insert(id, area);
        Ok(id)
    }

    /// Forgets a helper whose job is over, once nothing of it runs or holds a code copy.
    pub(super) fn close_helper(&mut self, id: AreaId) {
        let areas = &self.agents.areas;
        let over = areas
            .all
            .get(&id)
            .is_some_and(|a| a.helper && !a.has_open_job());
        if !over
            || areas.busy.contains(&id)
            || self.copy_of(id).is_some()
            || !self.sessions_of(id).is_empty()
        {
            return;
        }
        self.persist("a helper", self.db.close_area(id, None));
        self.closed(&area_agent(id));
        self.agents.areas.all.remove(&id);
        self.emit(Event::Area(AreaEvent::Removed(id)));
    }
}
