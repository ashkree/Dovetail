//! Queries on a project's `state.db`: the builds of its efforts (ADR 0040).

use dovetail_api::area::{AreaId, JobSize};
use dovetail_api::project::RepoId;
use dovetail_api::tracking::effort::{Build, BuildId, BuildStage, Effort, EffortId, PlannedJob};
use dovetail_api::tracking::task::TaskId;
use rusqlite::{Connection, params};

use super::efforts::load_effort;
use crate::storage::DbError;
use crate::storage::sessions::{from_text, to_text};

/// The latest build of each effort, or of `only` one.
pub(super) fn latest(
    conn: &Connection,
    only: Option<i64>,
) -> Result<Vec<(EffortId, Build)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT effort_id, id, branch, place, size, plan, stage, try_first, to_try, asked, \
         repo_id, built, started, stages, tried FROM builds WHERE id IN (SELECT MAX(id) FROM builds GROUP BY effort_id) \
         AND (?1 IS NULL OR effort_id = ?1)",
    )?;
    let mut rows = stmt.query([only])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id = BuildId(r.get(1)?);
        let build = Build {
            id,
            jobs: planned(conn, id)?,
            branch: r.get(2)?,
            place: r.get(3)?,
            started: r.get(12)?,
            repo: r.get::<_, Option<i64>>(10)?.map(RepoId),
            size: JobSize::named(r.get::<_, String>(4)?),
            stages: serde_json::from_str(&r.get::<_, String>(13)?)
                .map_err(|e| DbError::Corrupt(format!("a build's stages: {e}")))?,
            tried: r.get(14)?,
            plan: r.get(5)?,
            stage: from_text("build stage", &r.get::<_, String>(6)?)?,
            try_first: r.get(7)?,
            to_try: r.get(8)?,
            asked: r.get(9)?,
            built: r
                .get::<_, Option<String>>(11)?
                .map(|b| serde_json::from_str(&b))
                .transpose()
                .map_err(|e| DbError::Corrupt(format!("what was built: {e}")))?,
        };
        out.push((EffortId(r.get(0)?), build));
    }
    Ok(out)
}

fn planned(conn: &Connection, build: BuildId) -> Result<Vec<PlannedJob>, DbError> {
    let mut stmt =
        conn.prepare("SELECT task_id, area_id FROM build_jobs WHERE build_id = ?1 ORDER BY id")?;
    let rows = stmt.query_map([build.0], |r| {
        Ok(PlannedJob {
            task: TaskId(r.get(0)?),
            area: AreaId(r.get(1)?),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Stores the planned jobs of `build`, unless they are stored so already.
fn save_planned(conn: &Connection, build: BuildId, jobs: &[PlannedJob]) -> Result<(), DbError> {
    if planned(conn, build)? == jobs {
        return Ok(());
    }
    conn.execute("DELETE FROM build_jobs WHERE build_id = ?1", [build.0])?;
    for job in jobs {
        conn.execute(
            "INSERT INTO build_jobs (build_id, task_id, area_id) VALUES (?1, ?2, ?3)",
            params![build.0, job.task.0, job.area.0],
        )?;
    }
    Ok(())
}

fn built(build: &Build) -> Result<Option<String>, DbError> {
    let text = build.built.as_ref().map(serde_json::to_string);
    text.transpose()
        .map_err(|e| DbError::Corrupt(e.to_string()))
}

fn stages(build: &Build) -> Result<String, DbError> {
    serde_json::to_string(&build.stages).map_err(|e| DbError::Corrupt(e.to_string()))
}

/// Stores a new build of `effort` (its `id` is ignored). Resolves to the effort.
pub(crate) fn insert(
    conn: &mut Connection,
    effort: EffortId,
    build: &Build,
    now_ms: i64,
) -> Result<Effort, DbError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO builds (effort_id, branch, place, size, plan, stage, try_first, to_try, \
         asked, created_ms, updated_ms, repo_id, built, started, stages, tried) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            effort.0,
            build.branch,
            build.place,
            build.size.as_str(),
            build.plan,
            to_text(&build.stage)?,
            build.try_first,
            build.to_try,
            build.asked,
            now_ms,
            build.repo.map(|r| r.0),
            built(build)?,
            build.started,
            stages(build)?,
            build.tried,
        ],
    )?;
    save_planned(&tx, BuildId(tx.last_insert_rowid()), &build.jobs)?;
    tx.commit()?;
    load_effort(conn, effort)
}

/// Stores how a build is now. Resolves to its effort.
pub(crate) fn save(conn: &mut Connection, build: &Build, now_ms: i64) -> Result<Effort, DbError> {
    let tx = conn.transaction()?;
    let effort = tx.query_row(
        "UPDATE builds SET branch = ?2, place = ?3, size = ?4, plan = ?5, stage = ?6, \
         try_first = ?7, to_try = ?8, asked = ?9, updated_ms = ?10, repo_id = ?11, \
         built = ?12, started = ?13, stages = ?14, tried = ?15 WHERE id = ?1 \
         RETURNING effort_id",
        params![
            build.id.0,
            build.branch,
            build.place,
            build.size.as_str(),
            build.plan,
            to_text(&build.stage)?,
            build.try_first,
            build.to_try,
            build.asked,
            now_ms,
            build.repo.map(|r| r.0),
            built(build)?,
            build.started,
            stages(build)?,
            build.tried,
        ],
        |r| r.get(0),
    )?;
    save_planned(&tx, build.id, &build.jobs)?;
    tx.commit()?;
    load_effort(conn, EffortId(effort))
}

/// Whether a build that is not finished is on `task`.
pub(super) fn is_open_on(conn: &Connection, task: TaskId) -> Result<bool, DbError> {
    let done = to_text(&BuildStage::Done)?;
    let mut stmt = conn.prepare(
        "SELECT 1 FROM builds b JOIN build_jobs j ON j.build_id = b.id \
         WHERE j.task_id = ?1 AND b.stage != ?2",
    )?;
    Ok(stmt.exists(params![task.0, done])?)
}

/// Whether `effort` has a build that is not finished.
pub(super) fn is_open_in(conn: &Connection, effort: EffortId) -> Result<bool, DbError> {
    let done = to_text(&BuildStage::Done)?;
    let mut stmt = conn.prepare("SELECT 1 FROM builds WHERE effort_id = ?1 AND stage != ?2")?;
    Ok(stmt.exists(params![effort.0, done])?)
}
