//! Queries on `registry.db`: projects and their repos (ADR 0021).

use std::path::{Path, PathBuf};

use dovetail_api::agents::tangent::TANGENTS_PROJECT;
use dovetail_api::tracking::project::RepoId;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::DbError;
use crate::code::fingerprint::Fingerprint;
use crate::projects::{Project, Repo};

/// The model list saved for `driver`.
pub(crate) fn driver_models(conn: &Connection, driver: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT models FROM driver_models WHERE driver = ?1",
            [driver],
            |r| r.get(0),
        )
        .optional()?)
}

/// Saves (or replaces) the model list of `driver`.
pub(crate) fn save_driver_models(
    conn: &Connection,
    driver: &str,
    models: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO driver_models (driver, models, saved_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT(driver) DO UPDATE SET models = ?2, saved_ms = ?3",
        params![driver, models, now],
    )?;
    Ok(())
}

const COLUMNS: &str = "id, name, account, working_dir, last_opened_ms";
const REPO_COLUMNS: &str = "id, name, path, git_common_dir, root_commits, remotes";

/// Tangents' display name.
pub(crate) const TANGENTS_NAME: &str = "Tangents";

fn row_to_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        account: row.get(2)?,
        working_dir: row.get::<_, Option<String>>(3)?.map(PathBuf::from),
        repos: Vec::new(),
        last_opened_ms: row.get(4)?,
    })
}

fn row_to_repo(row: &Row<'_>) -> rusqlite::Result<Repo> {
    Ok(Repo {
        id: RepoId(row.get(0)?),
        name: row.get(1)?,
        path: PathBuf::from(row.get::<_, String>(2)?),
        git_common_dir: PathBuf::from(row.get::<_, String>(3)?),
        fingerprint: Fingerprint::from_columns(row.get(4)?, row.get(5)?),
    })
}

/// `project` with its repos filled in, in the order they were added.
fn with_repos(conn: &Connection, mut project: Project) -> Result<Project, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {REPO_COLUMNS} FROM repos WHERE project_id = ?1 ORDER BY id"
    ))?;
    project.repos = stmt
        .query_map([&project.id], row_to_repo)?
        .collect::<Result<_, _>>()?;
    Ok(project)
}

/// The project that owns the repo matching `filter` (an SQL condition on `repos`, with `?1`).
fn by_repo(conn: &Connection, filter: &str, value: &str) -> Result<Option<Project>, DbError> {
    let id: Option<String> = conn
        .query_row(
            &format!("SELECT project_id FROM repos WHERE {filter}"),
            [value],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => get(conn, &id),
        None => Ok(None),
    }
}

/// The project with a repo whose git common dir is `git_common_dir`.
pub(super) fn find(conn: &Connection, git_common_dir: &Path) -> Result<Option<Project>, DbError> {
    by_repo(
        conn,
        "git_common_dir = ?1",
        &git_common_dir.to_string_lossy(),
    )
}

/// The project whose `working_dir` is `path`.
pub(super) fn find_by_working_dir(
    conn: &Connection,
    path: &Path,
) -> Result<Option<Project>, DbError> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM projects WHERE working_dir = ?1",
            [path.to_string_lossy().as_ref()],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => get(conn, &id),
        None => Ok(None),
    }
}

/// The project with this id.
pub(super) fn get(conn: &Connection, id: &str) -> Result<Option<Project>, DbError> {
    let project = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM projects WHERE id = ?1"),
            [id],
            row_to_project,
        )
        .optional()?;
    project.map(|p| with_repos(conn, p)).transpose()
}

/// The project with this id, or [`DbError::NotFound`].
fn require(conn: &Connection, id: &str) -> Result<Project, DbError> {
    get(conn, id)?.ok_or_else(|| DbError::NotFound(format!("no project {id}")))
}

pub(super) fn list(conn: &Connection) -> Result<Vec<Project>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM projects ORDER BY COALESCE(last_opened_ms, 0) DESC, id"
    ))?;
    let projects: Vec<Project> = stmt
        .query_map([], row_to_project)?
        .collect::<Result<_, _>>()?;
    projects.into_iter().map(|p| with_repos(conn, p)).collect()
}

/// `slug`, numbered (`slug-2`, ...) when another project has it. Tangents' id is reserved
/// (ADR 0017): a project of the user's never gets it, even before Tangents is created.
fn free_id(conn: &Connection, slug: &str) -> Result<String, DbError> {
    let mut id = slug.to_owned();
    let mut n = 2;
    while id == TANGENTS_PROJECT
        || conn
            .query_row("SELECT 1 FROM projects WHERE id = ?1", [&id], |_| Ok(()))
            .optional()?
            .is_some()
    {
        id = format!("{slug}-{n}");
        n += 1;
    }
    Ok(id)
}

fn insert_project(
    conn: &Connection,
    id: &str,
    name: &str,
    account: Option<&str>,
    working_dir: Option<&Path>,
    now_ms: i64,
) -> Result<(), DbError> {
    if let Some(dir) = working_dir
        && let Some(owner) = find_by_working_dir(conn, dir)?
    {
        return Err(DbError::Refused(format!(
            "{} is already the working directory of project {}",
            dir.display(),
            owner.id
        )));
    }
    conn.execute(
        &format!("INSERT INTO projects ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
        params![
            id,
            name,
            account,
            working_dir.map(|d| d.to_string_lossy().into_owned()),
            now_ms
        ],
    )?;
    Ok(())
}

/// A repo to add: what [`add_repo`] stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRepo {
    /// Lower kebab case, unique in the project.
    pub name: String,
    /// The main checkout.
    pub path: PathBuf,
    /// The repo's git common dir.
    pub git_common_dir: PathBuf,
    /// Read by the caller (it runs git; the DB thread does not). `None` is filled in by the
    /// next project open.
    pub fingerprint: Option<Fingerprint>,
}

/// Adds `repo` to project `id` inside `conn`'s open transaction. Refused when another project
/// (or this one) has the same repo, or this project a repo of the same name or path.
fn insert_repo(conn: &Connection, id: &str, repo: &NewRepo, now_ms: i64) -> Result<(), DbError> {
    if let Some(owner) = find(conn, &repo.git_common_dir)? {
        return Err(DbError::Refused(format!(
            "{} is already a repo of project {}",
            repo.path.display(),
            owner.id
        )));
    }
    let taken = conn
        .query_row(
            "SELECT 1 FROM repos WHERE project_id = ?1 AND (name = ?2 OR path = ?3)",
            params![id, repo.name, repo.path.to_string_lossy()],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if taken {
        return Err(DbError::Refused(format!(
            "project {id} already has a repo named {} or at {}",
            repo.name,
            repo.path.display()
        )));
    }
    let print = repo.fingerprint.as_ref();
    conn.execute(
        "INSERT INTO repos (project_id, name, path, git_common_dir, added_ms, root_commits, remotes) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            repo.name,
            repo.path.to_string_lossy(),
            repo.git_common_dir.to_string_lossy(),
            now_ms,
            print.map(Fingerprint::roots_column),
            print.map(Fingerprint::remotes_column),
        ],
    )?;
    Ok(())
}

/// Saves the fingerprint of `repo`.
pub(super) fn set_repo_fingerprint(
    conn: &Connection,
    repo: RepoId,
    print: &Fingerprint,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE repos SET root_commits = ?2, remotes = ?3 WHERE id = ?1",
        params![repo.0, print.roots_column(), print.remotes_column()],
    )?;
    Ok(())
}

/// Every repo that has a fingerprint, with its project's id, in registry order.
pub(super) fn repos_with_fingerprints(conn: &Connection) -> Result<Vec<(String, Repo)>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT project_id, {REPO_COLUMNS} FROM repos \
         WHERE root_commits IS NOT NULL OR remotes IS NOT NULL ORDER BY id"
    ))?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Repo {
                id: RepoId(r.get(1)?),
                name: r.get(2)?,
                path: PathBuf::from(r.get::<_, String>(3)?),
                git_common_dir: PathBuf::from(r.get::<_, String>(4)?),
                fingerprint: Fingerprint::from_columns(r.get(5)?, r.get(6)?),
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Registers a folder as a project (`:project add`, `project_add`) with either one git repo
/// or a non-git `working_dir`, or returns the project that already owns it.
pub(super) fn register(
    conn: &mut Connection,
    slug: &str,
    name: &str,
    working_dir: Option<&Path>,
    repo: Option<&NewRepo>,
    now_ms: i64,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    let existing = match repo {
        Some(repo) => find(&tx, &repo.git_common_dir)?,
        None => match working_dir {
            Some(dir) => find_by_working_dir(&tx, dir)?,
            None => None,
        },
    };
    if let Some(existing) = existing {
        return Ok(existing);
    }
    let id = free_id(&tx, slug)?;
    insert_project(&tx, &id, name, None, working_dir, now_ms)?;
    if let Some(repo) = repo {
        insert_repo(&tx, &id, repo, now_ms)?;
    }
    let project = require(&tx, &id)?;
    tx.commit()?;
    Ok(project)
}

/// Creates a project from Home (ADR 0021, ADR 0031): a name, an account, an optional working
/// directory, and maybe a first repo.
pub(super) fn create(
    conn: &mut Connection,
    slug: &str,
    name: &str,
    account: Option<&str>,
    working_dir: Option<&Path>,
    repo: Option<&NewRepo>,
    now_ms: i64,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    let id = free_id(&tx, slug)?;
    insert_project(&tx, &id, name, account, working_dir, now_ms)?;
    if let Some(repo) = repo {
        insert_repo(&tx, &id, repo, now_ms)?;
    }
    let project = require(&tx, &id)?;
    tx.commit()?;
    Ok(project)
}

/// Registers a research project: no repos and no custom `working_dir`. `None` when a research-only
/// project of this name exists already.
pub(super) fn register_research(
    conn: &mut Connection,
    slug: &str,
    name: &str,
    now_ms: i64,
) -> Result<Option<Project>, DbError> {
    let tx = conn.transaction()?;
    let taken = tx
        .query_row(
            "SELECT 1 FROM projects p WHERE p.name = ?1 \
             AND p.working_dir IS NULL \
             AND NOT EXISTS (SELECT 1 FROM repos r WHERE r.project_id = p.id)",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if taken {
        return Ok(None);
    }
    let id = free_id(&tx, slug)?;
    insert_project(&tx, &id, name, None, None, now_ms)?;
    let project = require(&tx, &id)?;
    tx.commit()?;
    Ok(Some(project))
}

/// Tangents, the built-in research project (ADR 0017): registered under its reserved id when
/// missing, never touched when present. A project with repos under that id (registered before
/// the id was reserved) is refused, so tangents never write into a user's project.
pub(super) fn ensure_tangents(conn: &mut Connection, now_ms: i64) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    if get(&tx, TANGENTS_PROJECT)?.is_none() {
        insert_project(&tx, TANGENTS_PROJECT, TANGENTS_NAME, None, None, now_ms)?;
    }
    let project = require(&tx, TANGENTS_PROJECT)?;
    tx.commit()?;
    if let Some(repo) = project.repos.first() {
        return Err(DbError::Refused(format!(
            "the project `{TANGENTS_PROJECT}` is not Tangents (it is a code project in {}): \
             tangents are off until it is renamed",
            repo.path.display()
        )));
    }
    Ok(project)
}

/// Adds a repo to project `id`.
pub(super) fn add_repo(
    conn: &mut Connection,
    id: &str,
    repo: &NewRepo,
    now_ms: i64,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    require(&tx, id)?;
    insert_repo(&tx, id, repo, now_ms)?;
    let project = require(&tx, id)?;
    tx.commit()?;
    Ok(project)
}

/// Removes repo `repo` from project `id`. The caller has checked that no slice works in it.
pub(super) fn remove_repo(conn: &Connection, id: &str, repo: RepoId) -> Result<Project, DbError> {
    let removed = conn.execute(
        "DELETE FROM repos WHERE id = ?1 AND project_id = ?2",
        params![repo.0, id],
    )?;
    if removed == 0 {
        return Err(DbError::NotFound(format!(
            "project {id} has no repo {}",
            repo.0
        )));
    }
    require(conn, id)
}

/// Re-points repo `repo` of project `id` to where it was moved (ADR 0033): its path, git common
/// dir and fingerprint, and the project's working directory when `working_dir` is given, in one
/// transaction. Refused when another repo has the new common dir, or another project the
/// working directory.
pub(super) fn move_repo(
    conn: &mut Connection,
    id: &str,
    repo: RepoId,
    to: &NewRepo,
    working_dir: Option<&Path>,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    let owner: Option<(String, i64)> = tx
        .query_row(
            "SELECT project_id, id FROM repos WHERE git_common_dir = ?1",
            [to.git_common_dir.to_string_lossy()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((project, other)) = owner
        && other != repo.0
    {
        return Err(DbError::Refused(format!(
            "{} is already a repo of project {project}",
            to.path.display()
        )));
    }
    let print = to.fingerprint.as_ref();
    let changed = tx.execute(
        "UPDATE repos SET path = ?3, git_common_dir = ?4, \
         root_commits = COALESCE(?5, root_commits), remotes = COALESCE(?6, remotes) \
         WHERE id = ?1 AND project_id = ?2",
        params![
            repo.0,
            id,
            to.path.to_string_lossy(),
            to.git_common_dir.to_string_lossy(),
            print.map(Fingerprint::roots_column),
            print.map(Fingerprint::remotes_column),
        ],
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!(
            "project {id} has no repo {}",
            repo.0
        )));
    }
    if let Some(dir) = working_dir {
        set_working_dir(&tx, id, Some(dir))?;
    }
    let project = require(&tx, id)?;
    tx.commit()?;
    Ok(project)
}

/// Renames project `id`'s repo `old` to `new` (plan M6); its id, and so every slice's link to
/// it, stays. Refused when the project has no repo `old` or has one named `new` already.
pub(super) fn rename_repo(
    conn: &Connection,
    id: &str,
    old: &str,
    new: &str,
) -> Result<Project, DbError> {
    let project = require(conn, id)?;
    if project.repo_named(new).is_some() {
        return Err(DbError::Refused(format!(
            "project {id} already has a repo named {new}"
        )));
    }
    let changed = conn.execute(
        "UPDATE repos SET name = ?3 WHERE project_id = ?1 AND name = ?2",
        params![id, old, new],
    )?;
    if changed == 0 {
        return Err(DbError::NotFound(format!(
            "project {id} has no repo named {old}"
        )));
    }
    require(conn, id)
}

/// Renames project `id`; its id stays.
pub(super) fn rename(conn: &Connection, id: &str, name: &str) -> Result<Project, DbError> {
    conn.execute(
        "UPDATE projects SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    require(conn, id)
}

/// Sets or clears project `id`'s account.
pub(super) fn set_account(
    conn: &Connection,
    id: &str,
    account: Option<&str>,
) -> Result<Project, DbError> {
    conn.execute(
        "UPDATE projects SET account = ?2 WHERE id = ?1",
        params![id, account],
    )?;
    require(conn, id)
}

/// Sets or clears project `id`'s local working directory, enforcing uniqueness across projects.
pub(super) fn set_working_dir(
    conn: &Connection,
    id: &str,
    path: Option<&Path>,
) -> Result<Project, DbError> {
    require(conn, id)?;
    if let Some(dir) = path
        && let Some(owner) = find_by_working_dir(conn, dir)?
        && owner.id != id
    {
        return Err(DbError::Refused(format!(
            "{} is already the working directory of project {}",
            dir.display(),
            owner.id
        )));
    }
    conn.execute(
        "UPDATE projects SET working_dir = ?2 WHERE id = ?1",
        params![id, path.map(|d| d.to_string_lossy().into_owned())],
    )?;
    require(conn, id)
}

pub(super) fn touch(conn: &Connection, id: &str, now_ms: i64) -> Result<(), DbError> {
    conn.execute(
        "UPDATE projects SET last_opened_ms = ?2 WHERE id = ?1",
        params![id, now_ms],
    )?;
    Ok(())
}

/// Gives project `id` the id `new` (ADR 0033 point 5), and the display name `name` when given,
/// in one transaction: a new project row, its repos moved over, the old row deleted. Refused
/// when `new` is taken or reserved.
pub(super) fn rename_id(
    conn: &mut Connection,
    id: &str,
    new: &str,
    name: Option<&str>,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    let old = require(&tx, id)?;
    if new == TANGENTS_PROJECT || get(&tx, new)?.is_some() {
        return Err(DbError::Refused(format!("project id {new} is taken")));
    }
    tx.execute(
        &format!(
            "INSERT INTO projects ({COLUMNS}) \
             SELECT ?2, COALESCE(?3, name), account, working_dir, last_opened_ms \
             FROM projects WHERE id = ?1"
        ),
        params![id, new, name],
    )?;
    tx.execute(
        "UPDATE repos SET project_id = ?2 WHERE project_id = ?1",
        params![id, new],
    )?;
    tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;
    let project = require(&tx, new)?;
    if project.repos.len() != old.repos.len() {
        return Err(DbError::Corrupt(format!(
            "renaming {id} to {new}: {} repos became {}",
            old.repos.len(),
            project.repos.len()
        )));
    }
    tx.commit()?;
    Ok(project)
}

/// The registry half of merging project `from` into `into` (ADR 0033 point 4), in one
/// transaction: `from`'s repos move to `into` (keeping their ids, which agents store) or, with
/// `drop_repos`, are detached; then `from`'s row is deleted. Refused when a repo of `from` has
/// the name or path of one of `into`'s.
pub(super) fn finish_merge(
    conn: &mut Connection,
    from: &str,
    into: &str,
    drop_repos: bool,
) -> Result<Project, DbError> {
    let tx = conn.transaction()?;
    let source = require(&tx, from)?;
    let target = require(&tx, into)?;
    if drop_repos {
        tx.execute("DELETE FROM repos WHERE project_id = ?1", [from])?;
    } else {
        if let Some(clash) = repo_clash(&source, &target) {
            return Err(DbError::Refused(clash));
        }
        tx.execute(
            "UPDATE repos SET project_id = ?2 WHERE project_id = ?1",
            params![from, into],
        )?;
    }
    tx.execute("DELETE FROM projects WHERE id = ?1", [from])?;
    let project = require(&tx, into)?;
    tx.commit()?;
    Ok(project)
}

/// Why `from`'s repos cannot join `into`'s: a repo name or path both have. Repo names are unique
/// in a project.
pub(crate) fn repo_clash(from: &Project, into: &Project) -> Option<String> {
    from.repos.iter().find_map(|r| {
        into.repos.iter().find_map(|other| {
            if other.name == r.name {
                Some(format!(
                    "both projects have a repo named {}: remove it from one of them first, \
                     or merge with --drop-repos",
                    r.name
                ))
            } else if other.path == r.path {
                Some(format!(
                    "both projects have the repo at {}",
                    r.path.display()
                ))
            } else {
                None
            }
        })
    })
}
