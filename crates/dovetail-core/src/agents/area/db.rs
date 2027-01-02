//! Areas and their jobs in `state.db` (ADR 0038, ADR 0040).

use std::collections::BTreeMap;

use dovetail_api::area::{Area, AreaId, AreaPath, Job, JobId, JobState, PassedStage, Stage};
use dovetail_api::effort::BuildId;
use dovetail_api::model::ReasoningEffort;
use dovetail_api::project::RepoId;
use dovetail_api::task::TaskId;
use rusqlite::{Connection, Row, ToSql, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{JobRun, Merge};
use crate::storage::{Db, DbError, ModelChoice, Pending};

/// What the open project holds: its open areas, and how each of their jobs runs.
pub(crate) type Stored = (Vec<Area>, BTreeMap<JobId, JobRun>);

impl Db {
    /// The open areas, each with its latest finished job and the ones not finished.
    pub(crate) fn load_areas(&self) -> Pending<Stored> {
        self.run(|c, _| load(c.state()?))
    }

    /// Stores a new area (its `id` is ignored) and returns its id.
    pub(crate) fn insert_area(&self, area: Area) -> Pending<AreaId> {
        self.run(move |c, now| {
            let c = c.state()?;
            c.execute(
                "INSERT INTO areas (name, paths, notes, colour, created_ms, helper) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    area.name,
                    json(&area.paths)?,
                    area.notes,
                    area.colour,
                    now,
                    area.helper
                ],
            )?;
            Ok(AreaId(c.last_insert_rowid()))
        })
    }

    /// Stores what may change on `areas`, all or none.
    pub(crate) fn save_areas(&self, areas: Vec<Area>) -> Pending<()> {
        self.run(move |c, _| {
            let tx = c.state()?.transaction()?;
            for area in &areas {
                save_area(&tx, area)?;
            }
            Ok(tx.commit()?)
        })
    }

    /// Closes an area, storing `into`, the one that got its paths and notes, with it.
    pub(crate) fn close_area(&self, id: AreaId, into: Option<Area>) -> Pending<()> {
        self.run(move |c, now| {
            let tx = c.state()?.transaction()?;
            if let Some(into) = &into {
                save_area(&tx, into)?;
            }
            tx.execute(
                "UPDATE areas SET closed_ms = ?2 WHERE id = ?1",
                params![id.0, now],
            )?;
            Ok(tx.commit()?)
        })
    }

    /// Stores a new job (its `id` is ignored) and returns its id.
    pub(crate) fn insert_job(&self, job: Job, run: JobRun) -> Pending<JobId> {
        self.run(move |c, _| {
            let c = c.state()?;
            c.execute(
                "INSERT INTO jobs (area_id, task_id, repo_id, brief, model, effort, state, \
                 stages, summary, created_ms, build_id, branch, from_commit, driver) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    job.area.0,
                    job.task.0,
                    run.repo.map(|r| r.0),
                    job.brief,
                    run.model.model,
                    run.model.effort.map(ReasoningEffort::as_str),
                    word(&job.state)?,
                    json(&job.stages)?,
                    job.summary,
                    job.created_ms,
                    job.build.map(|b| b.0),
                    job.branch,
                    run.from,
                    run.driver.as_str(),
                ],
            )?;
            Ok(JobId(c.last_insert_rowid()))
        })
    }

    /// Stores where a job is now, with the stage it just `passed` and its area's new `notes`, if
    /// any.
    pub(crate) fn save_job(
        &self,
        job: Job,
        run: JobRun,
        passed: Option<PassedStage>,
        area: Option<Area>,
    ) -> Pending<()> {
        self.run(move |c, _| {
            let tx = c.state()?.transaction()?;
            tx.execute(
                "UPDATE jobs SET state = ?2, stage = ?3, branch = ?4, base = ?5, pending = ?6, \
                 summary = ?7, finished_ms = ?8, merge = ?9, to_try = ?10, placed = ?11 \
                 WHERE id = ?1",
                params![
                    job.id.0,
                    word(&job.state)?,
                    job.stage.as_ref().map(Stage::name),
                    job.branch,
                    run.base,
                    run.pending,
                    job.summary,
                    job.finished_ms,
                    run.merge.as_ref().map(word).transpose()?,
                    run.to_try,
                    run.placed,
                ],
            )?;
            if let Some(p) = &passed {
                tx.execute(
                    "INSERT INTO passed_stages (job_id, stage, result, why, page, commit_id, at_ms) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        job.id.0,
                        p.stage.name(),
                        word(&p.result)?,
                        p.why,
                        p.page,
                        p.commit,
                        p.at_ms,
                    ],
                )?;
            }
            if let Some(area) = &area {
                save_area(&tx, area)?;
            }
            Ok(tx.commit()?)
        })
    }

    /// The jobs of a build, the first one first.
    pub(crate) fn jobs_of(&self, build: BuildId) -> Pending<Vec<(Job, JobRun)>> {
        self.run(move |c, _| jobs_where(c.state()?, "build_id = ?1 ORDER BY id", build.0))
    }

    /// The jobs whose work nobody has merged yet.
    pub(crate) fn unmerged_jobs(&self) -> Pending<Vec<(Job, JobRun)>> {
        self.run(|c, _| jobs_where(c.state()?, "merge = ?1 ORDER BY id", word(&Merge::Waits)?))
    }

    /// Stores what became of the pull request of a finished job; `None`: it was merged.
    pub(crate) fn set_merge(&self, id: JobId, merge: Option<Merge>) -> Pending<()> {
        self.run(move |c, _| {
            c.state()?.execute(
                "UPDATE jobs SET merge = ?2 WHERE id = ?1",
                params![id.0, merge.as_ref().map(word).transpose()?],
            )?;
            Ok(())
        })
    }
}

fn save_area(c: &Connection, area: &Area) -> Result<(), DbError> {
    c.execute(
        "UPDATE areas SET name = ?2, paths = ?3, notes = ?4, last_on_ms = ?5 WHERE id = ?1",
        params![
            area.id.0,
            area.name,
            json(&area.paths)?,
            area.notes,
            area.last_on_ms
        ],
    )?;
    Ok(())
}

fn load(c: &Connection) -> Result<Stored, DbError> {
    let mut areas: Vec<Area> = c
        .prepare(
            "SELECT id, name, paths, notes, colour, last_on_ms, helper FROM areas \
             WHERE closed_ms IS NULL ORDER BY id",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, String>(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .map(|row| {
            let (id, name, paths, notes, colour, last_on_ms, helper) = row?;
            Ok(Area {
                id: AreaId(id),
                name,
                paths: parse::<Vec<AreaPath>>("an area's paths", &paths)?,
                notes,
                colour,
                last_on_ms,
                jobs: Vec::new(),
                helper,
            })
        })
        .collect::<Result<_, DbError>>()?;
    let mut runs = BTreeMap::new();
    let mut jobs = c.prepare(&format!(
        "{JOBS} WHERE area_id = ?1 AND (finished_ms IS NULL OR id = \
         (SELECT id FROM jobs WHERE area_id = ?1 AND finished_ms IS NOT NULL \
          ORDER BY finished_ms DESC, id DESC LIMIT 1)) \
         ORDER BY finished_ms IS NULL, id",
    ))?;
    for area in &mut areas {
        let mut rows = jobs.query([area.id.0])?;
        while let Some(row) = rows.next()? {
            let (job, run) = whole_job(c, row)?;
            if job.state.is_open() {
                runs.insert(job.id, run);
            }
            area.jobs.push(job);
        }
    }
    Ok((areas, runs))
}

/// What [`job`] reads.
const JOBS: &str = "SELECT id, area_id, task_id, repo_id, brief, model, effort, state, stages, \
                    stage, branch, base, pending, summary, created_ms, finished_ms, build_id, \
                    from_commit, merge, to_try, placed, driver FROM jobs";

/// The jobs `rest` finds, a condition with one parameter and an order.
fn jobs_where(
    c: &Connection,
    rest: &str,
    value: impl ToSql,
) -> Result<Vec<(Job, JobRun)>, DbError> {
    let mut stmt = c.prepare(&format!("{JOBS} WHERE {rest}"))?;
    let mut rows = stmt.query([value])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(whole_job(c, row)?);
    }
    Ok(out)
}

fn whole_job(c: &Connection, r: &Row) -> Result<(Job, JobRun), DbError> {
    let (mut job, run) = job(r)?;
    job.passed = passed(c, &job)?;
    Ok((job, run))
}

fn job(r: &Row) -> Result<(Job, JobRun), DbError> {
    let effort = r
        .get::<_, Option<String>>(6)?
        .map(|e| {
            ReasoningEffort::parse(&e).ok_or_else(|| DbError::Corrupt(format!("effort {e:?}")))
        })
        .transpose()?;
    let state: String = r.get(7)?;
    let stages = parse::<Vec<Stage>>("a job's stages", &r.get::<_, String>(8)?)?;
    let stage = r.get::<_, Option<String>>(9)?;
    let stage = stage.map(|name| stage_of(&stages, &name)).transpose()?;
    let job = Job {
        id: JobId(r.get(0)?),
        area: AreaId(r.get(1)?),
        task: TaskId(r.get(2)?),
        build: r.get::<_, Option<i64>>(16)?.map(BuildId),
        brief: r.get(4)?,
        state: from_word::<JobState>("a job's state", state)?,
        stages,
        stage,
        branch: r.get(10)?,
        summary: r.get(13)?,
        passed: Vec::new(),
        created_ms: r.get(14)?,
        finished_ms: r.get(15)?,
    };
    let run = JobRun {
        repo: r.get::<_, Option<i64>>(3)?.map(RepoId),
        model: ModelChoice {
            model: r.get(5)?,
            effort,
        },
        base: r.get(11)?,
        pending: r.get(12)?,
        from: r.get(17)?,
        merge: r
            .get::<_, Option<String>>(18)?
            .map(|m| from_word("a job's merge", m))
            .transpose()?,
        to_try: r.get(19)?,
        placed: r.get(20)?,
        nudged: false,
        driver: from_word("a job's driver", r.get(21)?)?,
    };
    Ok((job, run))
}

/// The one of a job's `stages` that is stored as `name`.
fn stage_of(stages: &[Stage], name: &str) -> Result<Stage, DbError> {
    let found = stages.iter().find(|s| s.name() == name);
    found
        .cloned()
        .ok_or_else(|| DbError::Corrupt(format!("a job's stage {name:?}")))
}

fn passed(c: &Connection, job: &Job) -> Result<Vec<PassedStage>, DbError> {
    let mut stmt = c.prepare(
        "SELECT stage, result, why, page, commit_id, at_ms FROM passed_stages \
         WHERE job_id = ?1 ORDER BY id",
    )?;
    let mut rows = stmt.query([job.id.0])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(PassedStage {
            stage: stage_of(&job.stages, &r.get::<_, String>(0)?)?,
            result: from_word("a stage's result", r.get(1)?)?,
            why: r.get(2)?,
            page: r.get(3)?,
            commit: r.get(4)?,
            at_ms: r.get(5)?,
        });
    }
    Ok(out)
}

fn json<T: Serialize>(value: &T) -> Result<String, DbError> {
    serde_json::to_string(value).map_err(|e| DbError::Corrupt(e.to_string()))
}

fn parse<T: DeserializeOwned>(what: &str, text: &str) -> Result<T, DbError> {
    serde_json::from_str(text).map_err(|e| DbError::Corrupt(format!("{what}: {e}")))
}

/// The one word an enum without fields is in JSON.
fn word<T: Serialize>(value: &T) -> Result<String, DbError> {
    Ok(json(value)?.trim_matches('"').to_owned())
}

fn from_word<T: DeserializeOwned>(what: &str, word: String) -> Result<T, DbError> {
    serde_json::from_value(serde_json::Value::String(word))
        .map_err(|e| DbError::Corrupt(format!("{what}: {e}")))
}
