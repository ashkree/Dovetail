//! What Home shows about a project, read from its `state.db` without migrating or writing it
//! (ADR 0021): a project that is not open may be on an older schema, or open in another process.

use std::path::Path;
use std::time::Duration;

use dovetail_api::activity::inbox::InboxKind;
use dovetail_api::tracking::{
    effort::UNSORTED_EFFORT,
    project::{CrossProjectNeedsYou, CrossProjectNeedsYouKind, ProjectCounts, ProjectId},
};
use rusqlite::{Connection, OpenFlags};

use super::DbError;

/// Short busy timeout for read-only cross-project scans so a concurrent WAL writer in another
/// window does not cause an instant `SQLITE_BUSY`.
const READ_ONLY_BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// Opens `path` read-only with a short busy timeout; `None` if the file does not exist.
fn open_ro(path: &Path) -> Result<Option<Connection>, DbError> {
    if !path.exists() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(READ_ONLY_BUSY_TIMEOUT)?;
    Ok(Some(conn))
}

/// The open slices, and the areas with a job, of the `state.db` at `path` that work in repo `repo`; `first`: it is the
/// project's first repo, which those with no repo stored (from before ADR 0021) use. A missing
/// file has none.
pub(super) fn slices_in_repo(path: &Path, repo: i64, first: bool) -> Result<Vec<String>, DbError> {
    let Some(conn) = open_ro(path)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT name FROM agents WHERE closed_ms IS NULL \
         AND (kind = 'slice' OR (kind = 'area' AND task_id IS NOT NULL)) \
         AND (repo_id = ?1 OR (repo_id IS NULL AND ?2)) ORDER BY name",
    )?;
    let names = stmt
        .query_map(rusqlite::params![repo, first], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

/// The counts of the `state.db` at `path`. A missing file is all zero; so is one too old to have
/// efforts (the caller logs the error and shows zero).
pub(super) fn read(path: &Path) -> Result<ProjectCounts, DbError> {
    let Some(conn) = open_ro(path)? else {
        return Ok(ProjectCounts::default());
    };
    let count = |sql: &str| -> Result<u32, DbError> {
        Ok(conn.query_row(sql, [UNSORTED_EFFORT.0], |r| r.get::<_, u32>(0))?)
    };
    Ok(ProjectCounts {
        efforts: count("SELECT COUNT(*) FROM efforts WHERE status = 'open' AND id != ?1")?,
        running: count(
            "SELECT COUNT(DISTINCT e.id) FROM efforts e \
             JOIN tasks t ON t.effort_id = e.id \
             JOIN agents a ON a.task_id = t.id \
             WHERE e.status = 'open' AND e.id != ?1 AND a.kind IN ('slice', 'area') \
             AND a.closed_ms IS NULL",
        )?,
        needs_you: count(
            "SELECT (SELECT COUNT(*) FROM inbox_items \
             WHERE resolved_ms IS NULL AND kind != 'finished_turn') \
             + (SELECT COUNT(*) FROM criteria WHERE state = 'claimed') + 0 * ?1",
        )?,
    })
}

/// One-line summary of an `inbox_items` row for Home's cross-project Needs you list.
fn inbox_summary(kind_col: &str, payload: &str) -> String {
    let first_line = |s: &str| -> String {
        s.lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().to_owned())
            .unwrap_or_default()
    };
    match serde_json::from_str::<InboxKind>(payload) {
        Ok(InboxKind::Permission { tool, reason, .. }) => reason
            .as_deref()
            .map(first_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Permission: {tool}")),
        Ok(InboxKind::Question { text }) => first_line(&text),
        Ok(InboxKind::Error { text }) => first_line(&text),
        Ok(InboxKind::UnfiledFinding { label, .. }) => format!("Unfiled finding: {label}"),
        Ok(InboxKind::NewTangents { count }) => format!("{count} new tangents"),
        Ok(InboxKind::Proposal { text, .. }) => first_line(&text),
        Ok(InboxKind::FinishedTurn { preview }) => first_line(&preview),
        Err(_) => kind_col.to_owned(),
    }
}

/// Scans `path` read-only (WAL-safe) for unresolved inbox items and claimed criteria. Missing,
/// unreadable, or older-schema databases are skipped gracefully without mutating them.
pub(super) fn scan_needs_you(
    path: &Path,
    project_id: &str,
    project_name: &str,
) -> Vec<CrossProjectNeedsYou> {
    let conn = match open_ro(path) {
        Ok(Some(conn)) => conn,
        Ok(None) => return Vec::new(),
        Err(e) => {
            tracing::warn!(project = project_id, "skipping unreadable state.db: {e}");
            return Vec::new();
        }
    };
    let mut items = Vec::new();
    let pid = ProjectId(project_id.to_owned());

    match conn.prepare(
        "SELECT kind, payload, created_ms FROM inbox_items \
         WHERE resolved_ms IS NULL AND kind != 'finished_turn'",
    ) {
        Ok(mut stmt) => {
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            });
            match rows {
                Ok(rows) => {
                    for row in rows.flatten() {
                        let (kind_col, payload, at_ms) = row;
                        items.push(CrossProjectNeedsYou {
                            project_id: pid.clone(),
                            project_name: project_name.to_owned(),
                            kind: CrossProjectNeedsYouKind::Inbox,
                            summary: inbox_summary(&kind_col, &payload),
                            at_ms,
                        });
                    }
                }
                Err(e) => {
                    tracing::warn!(project = project_id, "reading inbox_items: {e}");
                }
            }
        }
        Err(e) => {
            tracing::warn!(project = project_id, "preparing inbox_items scan: {e}");
        }
    }

    match conn.prepare("SELECT text, created_ms FROM criteria WHERE state = 'claimed'") {
        Ok(mut stmt) => {
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)));
            match rows {
                Ok(rows) => {
                    for row in rows.flatten() {
                        let (text, at_ms) = row;
                        items.push(CrossProjectNeedsYou {
                            project_id: pid.clone(),
                            project_name: project_name.to_owned(),
                            kind: CrossProjectNeedsYouKind::ClaimedCriterion,
                            summary: text,
                            at_ms,
                        });
                    }
                }
                Err(e) => {
                    tracing::warn!(project = project_id, "reading claimed criteria: {e}");
                }
            }
        }
        Err(e) => {
            // Projects not yet migrated past 0017 have no `criteria` table; skip quietly.
            tracing::debug!(project = project_id, "preparing criteria scan: {e}");
        }
    }

    items
}

/// Read-only per-project counts for `home_list_projects`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HomeProjectListCounts {
    /// Non-archived open tasks (`todo`, `in_progress`, `review`).
    pub(crate) open_tasks: u32,
    /// Unresolved inbox items (excluding `finished_turn`) plus claimed criteria.
    pub(crate) needs_you: u32,
}

/// One open effort read from another project's `state.db` for `home_project_summary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeEffortSummary {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) question_or_goal: String,
    pub(crate) where_was_i: dovetail_api::tracking::effort::WhereWasI,
}

/// One `Now` or `Next` task read from another project's `state.db` for `home_project_summary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeTaskSummary {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) bucket: String,
    pub(crate) status: String,
    pub(crate) p_level: Option<i64>,
}

/// Read-only summary of one project's `state.db` for `home_project_summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HomeProjectSummary {
    pub(crate) efforts: Vec<HomeEffortSummary>,
    pub(crate) tasks: Vec<HomeTaskSummary>,
    pub(crate) needs_you: Vec<CrossProjectNeedsYou>,
}

/// Reads open task and Needs you counts from `path` read-only. Missing, unreadable, or
/// older-schema databases degrade gracefully to zero without mutating them.
pub(super) fn read_home_list_counts(path: &Path) -> HomeProjectListCounts {
    let conn = match open_ro(path) {
        Ok(Some(conn)) => conn,
        Ok(None) => return HomeProjectListCounts::default(),
        Err(e) => {
            tracing::warn!(path = %path.display(), "skipping unreadable state.db: {e}");
            return HomeProjectListCounts::default();
        }
    };
    let open_tasks = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE status IN ('todo', 'in_progress', 'review')",
            [],
            |r| r.get::<_, u32>(0),
        )
        .unwrap_or(0);
    let inbox = conn
        .query_row(
            "SELECT COUNT(*) FROM inbox_items WHERE resolved_ms IS NULL AND kind != 'finished_turn'",
            [],
            |r| r.get::<_, u32>(0),
        )
        .unwrap_or(0);
    let claimed = conn
        .query_row(
            "SELECT COUNT(*) FROM criteria WHERE state = 'claimed'",
            [],
            |r| r.get::<_, u32>(0),
        )
        .unwrap_or(0);
    HomeProjectListCounts {
        open_tasks,
        needs_you: inbox.saturating_add(claimed),
    }
}

/// Reads open efforts, `Now`/`Next` open tasks, and unresolved Needs you items from `path`
/// read-only (WAL-safe, never migrates or writes).
pub(super) fn read_home_project_summary(
    path: &Path,
    project_id: &str,
    project_name: &str,
) -> Result<HomeProjectSummary, DbError> {
    let Some(conn) = open_ro(path)? else {
        return Ok(HomeProjectSummary::default());
    };
    let mut summary = HomeProjectSummary::default();

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, kind, question_or_goal, where_was_i FROM efforts \
         WHERE status = 'open' AND id != ?1 ORDER BY id",
    ) && let Ok(rows) = stmt.query_map([UNSORTED_EFFORT.0], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    }) {
        for row in rows.flatten() {
            let (id, name, kind, question_or_goal, where_json) = row;
            let where_was_i = serde_json::from_str(&where_json).unwrap_or_default();
            summary.efforts.push(HomeEffortSummary {
                id,
                name,
                kind,
                question_or_goal,
                where_was_i,
            });
        }
    }

    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, title, bucket, status, p_level FROM tasks \
         WHERE status IN ('todo', 'in_progress', 'review') AND bucket IN ('now', 'next') \
         ORDER BY CASE bucket WHEN 'now' THEN 0 ELSE 1 END, sort_order, id",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok(HomeTaskSummary {
            id: r.get(0)?,
            title: r.get(1)?,
            bucket: r.get(2)?,
            status: r.get(3)?,
            p_level: r.get(4)?,
        })
    }) {
        summary.tasks.extend(rows.flatten());
    }

    summary.needs_you = scan_needs_you(path, project_id, project_name);
    summary
        .needs_you
        .sort_by_key(|item| std::cmp::Reverse(item.at_ms));
    Ok(summary)
}
