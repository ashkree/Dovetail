//! `usage.db`: what the Claude and Gemini limits go to, for every project and Home
//! (`docs/plan/logging-and-usage.md`). It holds numbers and names, never message or error text.
//!
//! The file is opened on first use, so a command that records nothing never makes one. One that
//! cannot be opened, or that a newer Dovetail wrote, turns recording off for this [`Db`]: the
//! app says so once at start ([`Db::open_usage`]) and every write after that does nothing.

use std::path::PathBuf;

use dovetail_api::agents::{
    agent::{AgentId, AgentKind},
    model::DriverKind,
};
use dovetail_driver::ModelUsage;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{
    Db, DbError, Pending, USAGE_MIGRATIONS, open_connection, open_read_only,
    sessions::{kind_from_text, kind_to_text},
};
use crate::paths::Paths;

const MINUTE_MS: i64 = 60_000;

/// How long problems are kept.
pub const KEEP_PROBLEMS_DAYS: u32 = 30;
const KEEP_PROBLEMS_MS: i64 = KEEP_PROBLEMS_DAYS as i64 * 24 * 60 * MINUTE_MS;

/// The DB thread's connection to `usage.db`.
pub(super) enum Usage {
    /// Not needed yet.
    Unopened(PathBuf),
    Open(Connection),
    /// It could not be opened: nothing is recorded.
    Off,
}

impl Usage {
    /// Opens the file if that was not tried yet. Only the first failure is returned.
    fn open(&mut self) -> Result<(), DbError> {
        if let Usage::Unopened(path) = self {
            let opened = open_connection(path, USAGE_MIGRATIONS);
            *self = Usage::Off;
            *self = Usage::Open(opened?);
        }
        Ok(())
    }

    fn write(
        &mut self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        self.open()?;
        let Usage::Open(conn) = self else {
            return Ok(());
        };
        // Immediate: another window writes here too, and a limit is read before it is written.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        f(&tx)?;
        Ok(tx.commit()?)
    }

    /// Files all of project `from`'s rows under `into`. A failure is only logged: the projects
    /// themselves have changed already, and these rows are not needed to use them.
    pub(super) fn move_project(&mut self, from: &str, into: &str) {
        if let Usage::Unopened(path) = self
            && !path.exists()
        {
            return;
        }
        let moved = self.write(|tx| {
            tx.execute(
                "UPDATE turns SET project = ?2 WHERE project = ?1",
                [from, into],
            )?;
            tx.execute(
                "UPDATE problems SET project = ?2 WHERE project = ?1",
                [from, into],
            )?;
            // `into` may have used the same feature on the same day.
            tx.execute(
                "INSERT INTO features (day, project, source, name, count) \
                 SELECT day, ?2, source, name, count FROM features WHERE project = ?1 \
                 ON CONFLICT DO UPDATE SET count = count + excluded.count",
                [from, into],
            )?;
            tx.execute("DELETE FROM features WHERE project = ?1", [from])?;
            Ok(())
        });
        if let Err(e) = moved {
            tracing::warn!("usage.db still has project {from}'s rows under that id: {e}");
        }
    }
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    /// The agent finished it.
    Ok,
    /// The user or Dovetail stopped it.
    Interrupted,
    /// It failed.
    Error,
}

impl TurnEnd {
    fn as_str(self) -> &'static str {
        match self {
            TurnEnd::Ok => "ok",
            TurnEnd::Interrupted => "interrupted",
            TurnEnd::Error => "error",
        }
    }
}

/// A finished turn, as saved.
#[derive(Debug, Clone)]
pub struct TurnRecord {
    /// The project's id, or `home`.
    pub project: String,
    /// The agent.
    pub agent: AgentId,
    /// The agent's kind, saved as its role.
    pub kind: AgentKind,
    /// What ran it.
    pub driver: DriverKind,
    /// The profile's name, or `default`.
    pub account: String,
    /// What the turn used, per model: one row each.
    pub models: Vec<ModelUsage>,
    /// How it ended.
    pub ended: TurnEnd,
}

/// One usage limit as a driver reported it.
#[derive(Debug, Clone)]
pub struct LimitRecord {
    /// The driver it belongs to.
    pub driver: DriverKind,
    /// The profile's name, or `default`.
    pub account: String,
    /// The limit's name.
    pub name: String,
    /// How much is used, 0–1.
    pub used_fraction: f64,
    /// When it resets, in Unix milliseconds.
    pub resets_at_ms: Option<i64>,
}

/// Who used a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeatureSource {
    /// The user, with a command.
    Command,
    /// An agent, with one of Dovetail's tools.
    Tool,
}

impl FeatureSource {
    fn as_str(self) -> &'static str {
        match self {
            FeatureSource::Command => "command",
            FeatureSource::Tool => "tool",
        }
    }
}

/// How often a feature was used since the last write.
#[derive(Debug, Clone)]
pub struct FeatureCount {
    /// The project's id, or `home`.
    pub project: String,
    /// Who used it.
    pub source: FeatureSource,
    /// The command's or tool's name, from a list in the code.
    pub name: &'static str,
    /// How often.
    pub count: u32,
}

/// What can go wrong, as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// A session ended unexpectedly.
    Crashed,
    /// A session, or a process it ran, was killed for memory.
    OutOfMemory,
    /// A session or its worktree could not be started.
    FailedToStart,
    /// A turn ended with an error.
    TurnFailed,
    /// A turn failed because the account is over a limit.
    LimitReached,
    /// A tool call was not allowed.
    ToolRefused,
    /// `:upgrade` could not build.
    UpgradeFailed,
}

impl ProblemKind {
    const ALL: [ProblemKind; 7] = [
        ProblemKind::Crashed,
        ProblemKind::OutOfMemory,
        ProblemKind::FailedToStart,
        ProblemKind::TurnFailed,
        ProblemKind::LimitReached,
        ProblemKind::ToolRefused,
        ProblemKind::UpgradeFailed,
    ];

    fn as_str(self) -> &'static str {
        match self {
            ProblemKind::Crashed => "crashed",
            ProblemKind::OutOfMemory => "out_of_memory",
            ProblemKind::FailedToStart => "failed_to_start",
            ProblemKind::TurnFailed => "turn_failed",
            ProblemKind::LimitReached => "limit_reached",
            ProblemKind::ToolRefused => "tool_refused",
            ProblemKind::UpgradeFailed => "upgrade_failed",
        }
    }
}

/// A problem, as saved. It has no text: an error can quote a chat.
#[derive(Debug, Clone)]
pub struct ProblemRecord {
    /// The project's id, or `home`.
    pub project: String,
    /// The agent; `None` for the app itself.
    pub agent: Option<AgentId>,
    /// What went wrong.
    pub kind: ProblemKind,
    /// The exit code, when a process ended with one.
    pub code: Option<i32>,
    /// The signal, when one ended a process.
    pub signal: Option<i32>,
}

/// The days a report covers, in the time zone it was asked for.
#[derive(Debug, Clone)]
pub struct Period {
    /// The start of its first day, in Unix milliseconds.
    pub since_ms: i64,
    /// Its first day, as `features` saves days.
    first_day: String,
}

impl Period {
    /// The last `days` days up to `now`, today included.
    pub fn last_days(days: u32, now: &jiff::Zoned) -> Period {
        let before = jiff::Span::new().days(i64::from(days.saturating_sub(1)));
        // A period from before the calendar begins, or a day without a midnight: count from now.
        let first = now.checked_sub(before).unwrap_or_else(|_| now.clone());
        let first = first.start_of_day().unwrap_or(first);
        Period {
            since_ms: first.timestamp().as_millisecond(),
            first_day: first.date().to_string(),
        }
    }
}

/// What a report's shares are grouped by, within each project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    /// The agent's kind.
    Role,
    /// The agent.
    Agent,
    /// The model.
    Model,
}

/// Who or what a [`Share`] is for, as [`GroupBy`] asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsedBy {
    /// Every agent of a kind.
    Role(AgentKind),
    /// One agent.
    Agent(AgentId),
    /// One model, by its full name.
    Model(String),
}

/// What one group used in a period.
#[derive(Debug, Clone)]
pub struct Share {
    /// What ran it.
    pub driver: DriverKind,
    /// The account it counts towards.
    pub account: String,
    /// The project's id, or `home`.
    pub project: String,
    /// Who used it.
    pub by: UsedBy,
    /// Every token: read, written, and read from or saved to the cache.
    pub tokens: i64,
    /// The driver's cost estimate; 0 when it gives none.
    pub cost_usd: f64,
}

/// A limit as it was last saved.
#[derive(Debug, Clone)]
pub struct LimitSeen {
    /// The driver it belongs to.
    pub driver: DriverKind,
    /// The account it belongs to.
    pub account: String,
    /// The limit's name.
    pub name: String,
    /// Whole percent used.
    pub used_percent: i64,
    /// When it resets, in Unix milliseconds. In the past: the percentage is of a window that is
    /// over.
    pub resets_at_ms: Option<i64>,
    /// When it was saved. A limit is saved when it changes, so it may have stood at this
    /// percentage for longer.
    pub at_ms: i64,
}

/// A saved problem.
#[derive(Debug, Clone)]
pub struct ProblemSeen {
    /// When it happened.
    pub at_ms: i64,
    /// The project's id, or `home`.
    pub project: String,
    /// The agent; `None` for the app itself.
    pub agent: Option<AgentId>,
    /// What went wrong.
    pub kind: ProblemKind,
}

/// What was used in a period, and what went wrong.
#[derive(Debug, Clone)]
pub struct UsageReport {
    /// When the first turn or limit was recorded; `None` before that.
    pub recording_since_ms: Option<i64>,
    /// Who used what, in no order.
    pub shares: Vec<Share>,
    /// Every limit ever seen, as it was last saved.
    pub limits: Vec<LimitSeen>,
    /// The problems, newest first.
    pub problems: Vec<ProblemSeen>,
}

/// How often a feature was used in a period, over all projects.
#[derive(Debug, Clone)]
pub struct FeatureUse {
    /// Who used it.
    pub source: FeatureSource,
    /// The command's or tool's name.
    pub name: String,
    /// How often.
    pub count: i64,
}

/// `usage.db` for reading only. `None` when there is no file, or one that is just being made.
fn open_for_reading(paths: &Paths) -> Result<Option<Connection>, DbError> {
    match open_read_only(&paths.usage_db(), USAGE_MIGRATIONS) {
        Err(DbError::SchemaTooOld { found: 0, .. }) => Ok(None),
        opened => opened,
    }
}

/// Reads what was used in `period` and what went wrong, beside any running app. `None` when
/// nothing was ever recorded on this computer; no file is made.
pub fn read_usage(
    paths: &Paths,
    period: &Period,
    by: GroupBy,
) -> Result<Option<UsageReport>, DbError> {
    let Some(mut conn) = open_for_reading(paths)? else {
        return Ok(None);
    };
    // One transaction: every part is of the same moment.
    let tx = conn.transaction()?;
    Ok(Some(UsageReport {
        recording_since_ms: tx.query_row(
            "SELECT min(at_ms) FROM (SELECT min(at_ms) AS at_ms FROM turns \
             UNION ALL SELECT min(at_ms) FROM limits)",
            [],
            |r| r.get(0),
        )?,
        shares: shares(&tx, period, by)?,
        limits: last_limits(&tx)?,
        problems: problems(&tx, period)?,
    }))
}

/// Reads how often each feature was used in `period`, most used first. `None` as for
/// [`read_usage`].
pub fn read_features(paths: &Paths, period: &Period) -> Result<Option<Vec<FeatureUse>>, DbError> {
    let Some(conn) = open_for_reading(paths)? else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT source, name, sum(count) AS uses FROM features WHERE day >= ?1 \
         GROUP BY source, name ORDER BY uses DESC, name",
    )?;
    let mut rows = stmt.query([&period.first_day])?;
    let mut features = Vec::new();
    while let Some(r) = rows.next()? {
        let source: String = r.get(0)?;
        features.push(FeatureUse {
            source: [FeatureSource::Command, FeatureSource::Tool]
                .into_iter()
                .find(|s| s.as_str() == source)
                .ok_or_else(|| DbError::Corrupt(format!("feature source {source:?}")))?,
            name: r.get(1)?,
            count: r.get(2)?,
        });
    }
    Ok(Some(features))
}

fn shares(conn: &Connection, period: &Period, by: GroupBy) -> Result<Vec<Share>, DbError> {
    let column = match by {
        GroupBy::Role => "role",
        GroupBy::Agent => "agent",
        GroupBy::Model => "model",
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT driver, account, project, {column}, sum(input_tokens + output_tokens + \
         cache_read_tokens + cache_creation_tokens), total(cost_usd) \
         FROM turns WHERE at_ms >= ?1 GROUP BY 1, 2, 3, 4"
    ))?;
    let mut rows = stmt.query([period.since_ms])?;
    let mut shares = Vec::new();
    while let Some(r) = rows.next()? {
        let used_by: String = r.get(3)?;
        shares.push(Share {
            driver: driver(&r.get::<_, String>(0)?)?,
            account: r.get(1)?,
            project: r.get(2)?,
            by: match by {
                GroupBy::Role => UsedBy::Role(kind_from_text(&used_by)?),
                GroupBy::Agent => UsedBy::Agent(AgentId(used_by)),
                GroupBy::Model => UsedBy::Model(used_by),
            },
            tokens: r.get(4)?,
            cost_usd: r.get(5)?,
        });
    }
    Ok(shares)
}

fn last_limits(conn: &Connection) -> Result<Vec<LimitSeen>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT driver, account, name, used_percent, resets_at_ms, at_ms FROM limits \
         WHERE id IN (SELECT max(id) FROM limits GROUP BY driver, account, name)",
    )?;
    let mut rows = stmt.query([])?;
    let mut limits = Vec::new();
    while let Some(r) = rows.next()? {
        limits.push(LimitSeen {
            driver: driver(&r.get::<_, String>(0)?)?,
            account: r.get(1)?,
            name: r.get(2)?,
            used_percent: r.get(3)?,
            resets_at_ms: r.get(4)?,
            at_ms: r.get(5)?,
        });
    }
    Ok(limits)
}

fn problems(conn: &Connection, period: &Period) -> Result<Vec<ProblemSeen>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT at_ms, project, agent, kind FROM problems WHERE at_ms >= ?1 \
         ORDER BY at_ms DESC, id DESC",
    )?;
    let mut rows = stmt.query([period.since_ms])?;
    let mut problems = Vec::new();
    while let Some(r) = rows.next()? {
        let kind: String = r.get(3)?;
        problems.push(ProblemSeen {
            at_ms: r.get(0)?,
            project: r.get(1)?,
            agent: r.get::<_, Option<String>>(2)?.map(AgentId),
            kind: ProblemKind::ALL
                .into_iter()
                .find(|k| k.as_str() == kind)
                .ok_or_else(|| DbError::Corrupt(format!("problem kind {kind:?}")))?,
        });
    }
    Ok(problems)
}

fn driver(text: &str) -> Result<DriverKind, DbError> {
    DriverKind::parse(text).ok_or_else(|| DbError::Corrupt(format!("driver {text:?}")))
}

impl Db {
    /// Opens `usage.db` now, to learn at start whether usage can be recorded, and deletes the
    /// problems older than 30 days.
    pub fn open_usage(&self) -> Pending<()> {
        self.run(|c, now| {
            c.usage.write(|tx| {
                tx.execute(
                    "DELETE FROM problems WHERE at_ms < ?1",
                    [now - KEEP_PROBLEMS_MS],
                )?;
                Ok(())
            })
        })
    }

    /// Adds to today's feature counts.
    pub fn count_features(&self, counts: Vec<FeatureCount>) -> Pending<()> {
        self.run(move |c, now| {
            c.usage
                .write(|tx| counts.iter().try_for_each(|f| add_feature(tx, f, now)))
        })
    }

    /// Saves a problem.
    pub fn record_problem(&self, problem: ProblemRecord) -> Pending<()> {
        self.run(move |c, now| {
            c.usage.write(|tx| {
                tx.execute(
                    "INSERT INTO problems (at_ms, project, agent, kind, code, signal) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        now,
                        problem.project,
                        problem.agent.as_ref().map(|a| &a.0),
                        problem.kind.as_str(),
                        problem.code,
                        problem.signal,
                    ],
                )?;
                Ok(())
            })
        })
    }

    /// Makes `agent`'s last recorded crash an out-of-memory kill: the kernel's count came after
    /// the exit was handled.
    pub fn crash_was_oom(&self, project: String, agent: AgentId) -> Pending<()> {
        self.run(move |c, _| {
            c.usage.write(|tx| {
                tx.execute(
                    "UPDATE problems SET kind = ?3 WHERE id = (SELECT max(id) FROM problems \
                     WHERE project = ?1 AND agent = ?2 AND kind = ?4)",
                    params![
                        project,
                        agent.0,
                        ProblemKind::OutOfMemory.as_str(),
                        ProblemKind::Crashed.as_str(),
                    ],
                )?;
                Ok(())
            })
        })
    }

    /// Saves a finished turn.
    pub fn record_turn(&self, turn: TurnRecord) -> Pending<()> {
        self.run(move |c, now| c.usage.write(|tx| insert_turn(tx, &turn, now)))
    }

    /// Saves the limits that changed since they were last saved, by this app or another.
    pub fn record_limits(&self, limits: Vec<LimitRecord>) -> Pending<()> {
        self.run(move |c, now| {
            c.usage
                .write(|tx| limits.iter().try_for_each(|l| insert_limit(tx, l, now)))
        })
    }

    /// Files what was saved under project id `from` under `into`: a folder that has just become
    /// a project.
    pub fn move_usage(&self, from: String, into: String) -> Pending<()> {
        self.run(move |c, _| {
            c.usage.move_project(&from, &into);
            Ok(())
        })
    }
}

fn insert_turn(conn: &Connection, turn: &TurnRecord, now: i64) -> Result<(), DbError> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO turns (at_ms, project, agent, role, driver, model, account, input_tokens, \
         output_tokens, cache_read_tokens, cache_creation_tokens, cost_usd, ended) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for m in &turn.models {
        insert.execute(params![
            now,
            turn.project,
            turn.agent.0,
            kind_to_text(turn.kind),
            turn.driver.as_str(),
            m.model,
            turn.account,
            m.input_tokens as i64,
            m.output_tokens as i64,
            m.cache_read_tokens as i64,
            m.cache_creation_tokens as i64,
            m.cost_usd,
            turn.ended.as_str(),
        ])?;
    }
    Ok(())
}

fn add_feature(conn: &Connection, feature: &FeatureCount, now: i64) -> Result<(), DbError> {
    conn.prepare_cached(
        "INSERT INTO features (day, project, source, name, count) \
         VALUES (date(?1 / 1000, 'unixepoch', 'localtime'), ?2, ?3, ?4, ?5) \
         ON CONFLICT DO UPDATE SET count = count + excluded.count",
    )?
    .execute(params![
        now,
        feature.project,
        feature.source.as_str(),
        feature.name,
        feature.count
    ])?;
    Ok(())
}

fn insert_limit(conn: &Connection, limit: &LimitRecord, now: i64) -> Result<(), DbError> {
    let percent = (limit.used_fraction * 100.0).round() as i64;
    // Claude Code gives one reset as 14:00:00 in a turn and as 13:59:59.79 to `:usage`.
    let resets = limit
        .resets_at_ms
        .map(|ms| (ms + MINUTE_MS / 2).div_euclid(MINUTE_MS) * MINUTE_MS);
    let driver = limit.driver.as_str();
    let last: Option<(i64, Option<i64>)> = conn
        .prepare_cached(
            "SELECT used_percent, resets_at_ms FROM limits \
             WHERE driver = ?1 AND account = ?2 AND name = ?3 ORDER BY id DESC LIMIT 1",
        )?
        .query_row(params![driver, limit.account, limit.name], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    if let Some((last_percent, last_resets)) = last
        && last_percent == percent
        // An unused limit's reset moves on with the clock (agy: always a full window from now).
        && (percent == 0 || resets.is_none() || resets == last_resets)
    {
        return Ok(());
    }
    conn.prepare_cached(
        "INSERT INTO limits (at_ms, driver, account, name, used_percent, resets_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        now,
        driver,
        limit.account,
        limit.name,
        percent,
        resets
    ])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(dir: &std::path::Path) -> Paths {
        Paths {
            data: dir.join("data"),
            config: dir.join("config"),
            state: dir.join("state"),
            runtime: dir.join("run"),
        }
    }

    fn turn(project: &str) -> TurnRecord {
        TurnRecord {
            project: project.into(),
            agent: AgentId("coordinator".into()),
            kind: AgentKind::Coordinator,
            driver: DriverKind::Claude,
            account: "default".into(),
            models: vec![ModelUsage {
                model: "m".into(),
                context_window: None,
                max_output_tokens: None,
                cost_usd: Some(0.5),
                input_tokens: 1,
                output_tokens: 2,
                cache_read_tokens: 3,
                cache_creation_tokens: 4,
            }],
            ended: TurnEnd::Ok,
        }
    }

    fn limit(used_fraction: f64, resets_at_ms: Option<i64>) -> LimitRecord {
        LimitRecord {
            driver: DriverKind::Claude,
            account: "default".into(),
            name: "5-hour".into(),
            used_fraction,
            resets_at_ms,
        }
    }

    fn count(paths: &Paths, table: &str) -> i64 {
        Connection::open(paths.usage_db())
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_limit_is_saved_when_its_percent_or_its_reset_changes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        let hour = 60 * MINUTE_MS;
        let save = |db: &Db, used, resets| {
            db.record_limits(vec![limit(used, resets)]).wait().unwrap();
            count(&paths, "limits")
        };
        let db = Db::open(&paths, None).unwrap();
        assert_eq!(save(&db, 0.29, Some(hour)), 1);
        assert_eq!(save(&db, 0.29, Some(hour)), 1, "nothing changed");
        assert_eq!(save(&db, 0.292, Some(hour)), 1, "less than a percent");
        assert_eq!(save(&db, 0.29, Some(hour - 210)), 1, "the same reset");
        assert_eq!(save(&db, 0.29, None), 1, "no reset given is no change");
        let other = Db::open(&paths, None).unwrap();
        assert_eq!(save(&other, 0.29, Some(hour)), 1, "saved by another app");
        assert_eq!(save(&db, 0.30, Some(hour)), 2);
        assert_eq!(save(&db, 0.30, Some(2 * hour)), 3, "a new window");
        assert_eq!(save(&db, 0.0, Some(3 * hour)), 4);
        assert_eq!(
            save(&db, 0.0, Some(4 * hour)),
            4,
            "unused: it only moves on"
        );
    }

    #[test]
    fn two_open_apps_write_at_once_and_lose_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        // Both start on a machine without the file, so they race to create it too. Nothing after the
        // barrier waits for the other, so a failure in one cannot hang the test.
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for project in ["a", "b"] {
                let (paths, start) = (&paths, &start);
                s.spawn(move || {
                    start.wait();
                    let db = Db::open(paths, None).unwrap();
                    let pending: Vec<_> = (0..200).map(|_| db.record_turn(turn(project))).collect();
                    for p in pending {
                        p.wait().unwrap();
                    }
                });
            }
        });
        assert_eq!(count(&paths, "turns WHERE project = 'a'"), 200);
        assert_eq!(count(&paths, "turns WHERE project = 'b'"), 200);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_reported_once_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let newer = paths(dir.path());
        std::fs::create_dir_all(&newer.data).unwrap();
        Connection::open(newer.usage_db())
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        let db = Db::open(&newer, None).expect("the app still opens");
        assert!(matches!(
            db.open_usage().wait(),
            Err(DbError::SchemaTooNew { found: 99, .. })
        ));
        db.record_turn(turn("a")).wait().expect("does nothing");
        db.record_limits(vec![limit(0.5, None)]).wait().unwrap();

        let broken = paths(&dir.path().join("broken"));
        std::fs::create_dir_all(broken.usage_db()).unwrap();
        let db = Db::open(&broken, None).expect("the app still opens");
        assert!(db.open_usage().wait().is_err());
        db.record_turn(turn("a")).wait().expect("does nothing");
    }

    #[test]
    fn moving_a_project_makes_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        let db = Db::open(&paths, None).unwrap();
        db.move_usage("a".into(), "b".into()).wait().unwrap();
        assert!(!paths.usage_db().exists());
    }
}
