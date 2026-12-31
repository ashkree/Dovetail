//! Queries on a project's `state.db`: the builds of its efforts (ADR 0040).

use dovetail_api::area::AreaId;
use dovetail_api::project::RepoId;
use dovetail_api::tracking::effort::{Build, BuildId, BuildStage, Effort, EffortId};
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
        "SELECT effort_id, id, task_id, area_id, size, plan, stage, try_first, to_try, asked, \
         repo_id, built FROM builds WHERE id IN (SELECT MAX(id) FROM builds GROUP BY effort_id) \
         AND (?1 IS NULL OR effort_id = ?1)",
    )?;
    let mut rows = stmt.query([only])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let build = Build {
            id: BuildId(r.get(1)?),
            task: TaskId(r.get(2)?),
            area: AreaId(r.get(3)?),
            repo: r.get::<_, Option<i64>>(10)?.map(RepoId),
            size: from_text("build size", &r.get::<_, String>(4)?)?,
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

fn built(build: &Build) -> Result<Option<String>, DbError> {
    let text = build.built.as_ref().map(serde_json::to_string);
    text.transpose()
        .map_err(|e| DbError::Corrupt(e.to_string()))
}

/// Stores a new build of `effort` (its `id` is ignored). Resolves to the effort.
pub(crate) fn insert(
    conn: &Connection,
    effort: EffortId,
    build: &Build,
    now_ms: i64,
) -> Result<Effort, DbError> {
    conn.execute(
        "INSERT INTO builds (effort_id, task_id, area_id, size, plan, stage, try_first, to_try, \
         asked, created_ms, updated_ms, repo_id, built) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11, ?12)",
        params![
            effort.0,
            build.task.0,
            build.area.0,
            to_text(&build.size)?,
            build.plan,
            to_text(&build.stage)?,
            build.try_first,
            build.to_try,
            build.asked,
            now_ms,
            build.repo.map(|r| r.0),
            built(build)?,
        ],
    )?;
    load_effort(conn, effort)
}

/// Stores how a build is now. Resolves to its effort.
pub(crate) fn save(conn: &Connection, build: &Build, now_ms: i64) -> Result<Effort, DbError> {
    let effort = conn.query_row(
        "UPDATE builds SET task_id = ?2, area_id = ?3, size = ?4, plan = ?5, stage = ?6, \
         try_first = ?7, to_try = ?8, asked = ?9, updated_ms = ?10, repo_id = ?11, \
         built = ?12 WHERE id = ?1 \
         RETURNING effort_id",
        params![
            build.id.0,
            build.task.0,
            build.area.0,
            to_text(&build.size)?,
            build.plan,
            to_text(&build.stage)?,
            build.try_first,
            build.to_try,
            build.asked,
            now_ms,
            build.repo.map(|r| r.0),
            built(build)?,
        ],
        |r| r.get(0),
    )?;
    load_effort(conn, EffortId(effort))
}

/// Whether a build that is not finished is on `task`.
pub(super) fn is_open_on(conn: &Connection, task: TaskId) -> Result<bool, DbError> {
    let done = to_text(&BuildStage::Done)?;
    let mut stmt = conn.prepare("SELECT 1 FROM builds WHERE task_id = ?1 AND stage != ?2")?;
    Ok(stmt.exists(params![task.0, done])?)
}

/// Whether `effort` has a build that is not finished.
pub(super) fn is_open_in(conn: &Connection, effort: EffortId) -> Result<bool, DbError> {
    let done = to_text(&BuildStage::Done)?;
    let mut stmt = conn.prepare("SELECT 1 FROM builds WHERE effort_id = ?1 AND stage != ?2")?;
    Ok(stmt.exists(params![effort.0, done])?)
}
