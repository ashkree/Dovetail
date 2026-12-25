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

use super::{Db, DbError, Pending, USAGE_MIGRATIONS, open_connection, sessions::kind_to_text};

const MINUTE_MS: i64 = 60_000;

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

    /// Files project `from`'s turns under `into`. A failure is only logged: the projects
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
            Ok(())
        });
        if let Err(e) = moved {
            tracing::warn!("usage.db still has project {from}'s turns under that id: {e}");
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

impl Db {
    /// Opens `usage.db` now, to learn at start whether usage can be recorded.
    pub fn open_usage(&self) -> Pending<()> {
        self.run(|c, _| c.usage.open())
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

    /// Files the turns saved under project id `from` under `into`: a folder that has just become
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
    use crate::paths::Paths;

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
