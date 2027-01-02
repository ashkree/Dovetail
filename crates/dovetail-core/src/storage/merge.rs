//! Merging one project's `state.db` into another's (ADR 0033 point 4, plan M5).
//!
//! The *into* database is the base and keeps its numbers. Every row of the *from* database is
//! imported with new ids, by the per-table rules in [`RULES`]: each column is kept, renumbered
//! (the table's own integer id), remapped (an id of another table) or rewritten by a named
//! function (agent ids, task-list ids, ids inside JSON or text). The merge walks `from`'s
//! `sqlite_master` and refuses any table or column without a rule, so a table a later migration
//! adds cannot be dropped silently (the plan's Risk 1).
//!
//! It runs with the apps closed (decision 9), on its own connections like [`super::live_attachments`]:
//! both files are migrated to the latest schema, `from` is attached read-only, and the import runs
//! in one transaction on `into`. Before commit the row counts are checked per table, and so are
//! foreign keys; any mismatch, and any error, rolls back. A dry run does everything, then rolls
//! back. Storage only: the registry, project folders and research files are the caller's.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use dovetail_api::research::{Evidence, FindingId, SourceId};
use dovetail_api::tracking::{effort::UNSORTED_EFFORT, task::TaskId};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, types::Value};

use super::{DbError, STATE_MIGRATIONS, USER, now_ms, open_connection};
use crate::sessions::{task_list_prefix, task_list_safe};

/// What the merge is told about the two projects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOptions {
    /// The from project's id. Its task lists are named `dovetail-<id>-…` and its agent ids get
    /// `<id>.` in front, so they never meet the into project's.
    pub from_project: String,
    /// The into project's id: the new prefix of the imported task lists.
    pub into_project: String,
    /// Added to the name of every imported coordinator, e.g. `(ssgit, before merge)`; also put in
    /// front of the from coordinator's held notes.
    pub coordinator_suffix: String,
    /// The from project's repos are detached rather than moved (`--drop-repos`): every imported
    /// `agents.repo_id`, which names one of them, becomes NULL so nothing points at a repo the
    /// registry no longer has.
    pub drop_repo_ids: bool,
    /// Run everything and build the report, then roll back.
    pub dry_run: bool,
}

/// What a merge did, or would do (a dry run).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// The report of a dry run: nothing was written.
    pub dry_run: bool,
    /// Per table, in import order.
    pub tables: Vec<TableCount>,
    /// The from project's task numbers and their new ones, by old number.
    pub tasks: Vec<(TaskId, TaskId)>,
    /// Rows that were not imported, and why.
    pub excluded: Vec<Excluded>,
    /// Rows that changed on the way in beyond their ids, in words.
    pub notes: Vec<String>,
    /// The from project's task-list ids (`agents.task_list_id`, `todo_items.list_id`) that
    /// changed, old to new, sorted: Claude Code's `tasks/<id>/` folders follow them.
    pub task_lists: Vec<(String, String)>,
}

/// The rows of one table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCount {
    /// The table.
    pub table: &'static str,
    /// Rows in the from database.
    pub source: u64,
    /// Rows inserted into the into database.
    pub imported: u64,
    /// Rows the into database already had (the Unsorted effort, a shared source, a kept
    /// worktree): the existing row stands for them.
    pub merged: u64,
    /// Rows left out on purpose (see [`MergeReport::excluded`]).
    pub excluded: u64,
}

/// A row left out of the merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excluded {
    /// Its table.
    pub table: &'static str,
    /// The row, in a few words.
    pub row: String,
    /// Why it was left out.
    pub reason: &'static str,
}

/// Why a merge refused or failed. Nothing was written in any case.
#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    /// Opening or migrating a database failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// SQLite failed during the import.
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A database file does not exist.
    #[error("{0} does not exist")]
    Missing(PathBuf),
    /// Both paths name the same file.
    #[error("{0} cannot be merged into itself")]
    SameDatabase(PathBuf),
    /// The from database has a table this build has no rule for.
    #[error("table {0} has no merge rule (storage/merge.rs RULES); refusing to drop its rows")]
    NoRule(String),
    /// A table has a column its rule does not mention.
    #[error("column {table}.{column} has no merge rule (storage/merge.rs RULES)")]
    NoColumnRule {
        /// The table.
        table: String,
        /// The column.
        column: String,
    },
    /// A rule names a table or column the schema does not have.
    #[error("the merge rule for {table} names {column:?}, which the schema does not have")]
    StaleRule {
        /// The table.
        table: &'static str,
        /// The column, or empty for the whole table.
        column: &'static str,
    },
    /// An id points at no row of the from database.
    #[error("{table}.{column} = {value} points at no row of {target}")]
    Dangling {
        /// The table.
        table: &'static str,
        /// The column.
        column: &'static str,
        /// The id.
        value: String,
        /// The table it should be in.
        target: &'static str,
    },
    /// A value did not look like Dovetail wrote it.
    #[error("{table}.{column}: {what}")]
    Corrupt {
        /// The table.
        table: &'static str,
        /// The column.
        column: &'static str,
        /// What was wrong.
        what: String,
    },
    /// The rows that arrived are not the rows that were sent.
    #[error("{table}: expected {expected} new rows, found {found}")]
    CountMismatch {
        /// The table.
        table: &'static str,
        /// Rows inserted.
        expected: u64,
        /// Rows the table grew by.
        found: u64,
    },
    /// The import left rows pointing at nothing.
    #[error("the import breaks foreign keys in {0:?}")]
    ForeignKeys(Vec<String>),
}

/// How a column comes over.
#[derive(Clone, Copy)]
enum Col {
    /// As it is.
    Keep,
    /// The table's own integer id: renumbered after the into table's highest id, in id order.
    Id,
    /// The id of a row of the named table, remapped; NULL stays NULL.
    Ref(&'static str),
    /// Rewritten by a function of the context, the whole row and the value.
    With(Rewrite),
}

type Rewrite = fn(&Ctx, &Row<'_>, &Value) -> Result<Value, MergeError>;

/// Which rows come over.
#[derive(Clone, Copy)]
enum Rows {
    /// Every row, as a new row.
    Import,
    /// A row equal to an into row on these columns is not inserted; the into row stands for it.
    SameAs(&'static [&'static str]),
    /// The from project's Unsorted effort folds into the into project's; the rest are imported.
    FoldUnsorted,
    /// No row comes over, for this reason; they are listed in the report.
    Exclude(&'static str),
}

struct TableRule {
    table: &'static str,
    rows: Rows,
    columns: &'static [(&'static str, Col)],
}

use Col::{Id, Keep, Ref, With};

/// Every table of `state.db` and how it is merged, parents before children. Prose (chat,
/// decisions, notes, briefs, finding bodies) is history and keeps the numbers it was written
/// with; ids that code reads back (columns, JSON fields, task-list ids, `[F3]` citations,
/// unfiled file names) are rewritten.
const RULES: &[TableRule] = &[
    // The from Unsorted folds into the into Unsorted; a name the into project already uses gets
    // `-<from>` added (names are unique).
    TableRule {
        table: "efforts",
        rows: Rows::FoldUnsorted,
        columns: &[
            ("id", Id),
            ("name", With(new_name)),
            ("kind", Keep),
            ("question_or_goal", Keep),
            ("status", Keep),
            ("where_was_i", Keep),
            ("created_ms", Keep),
            ("updated_ms", Keep),
        ],
    },
    TableRule {
        table: "criteria",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("effort_id", Ref("efforts")),
            ("text", Keep),
            ("state", Keep),
            ("evidence", Keep),
            ("created_ms", Keep),
            ("claim_title", Keep),
            ("claimed_ms", Keep),
        ],
    },
    // `sort_order` is moved past the into project's, so imported tasks sort after its own.
    TableRule {
        table: "tasks",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("title", Keep),
            ("status", Keep),
            ("p_level", Keep),
            ("bucket", Keep),
            ("sort_order", With(task_sort_order)),
            ("notes", Keep),
            ("pr", Keep),
            ("follow_up_of", Ref("tasks")),
            ("coordinator_created", Keep),
            ("created_ms", Keep),
            ("updated_ms", Keep),
            ("research_kind", Keep),
            ("altitude", Keep),
            ("effort_id", Ref("efforts")),
            ("criterion_id", Ref("criteria")),
        ],
    },
    TableRule {
        table: "task_deps",
        rows: Rows::Import,
        columns: &[("task_id", Ref("tasks")), ("depends_on", Ref("tasks"))],
    },
    // New ids keep the old order, so `a < b` still holds.
    TableRule {
        table: "task_related",
        rows: Rows::Import,
        columns: &[("a", Ref("tasks")), ("b", Ref("tasks"))],
    },
    TableRule {
        table: "decisions",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("task_id", Ref("tasks")),
            ("at_ms", Keep),
            ("author", With(agent_id)),
            ("text", Keep),
            ("why", Keep),
            ("alternatives", Keep),
            ("supersedes", Ref("decisions")),
        ],
    },
    // Imported archived (`closed_ms` set): readable, never resumed (decision 7). Coordinators
    // get the suffix. `repo_id` is a registry id: it stays when the caller moves the from
    // project's repos, and becomes NULL when it drops them.
    TableRule {
        table: "agents",
        rows: Rows::Import,
        columns: &[
            ("id", With(agent_id)),
            ("kind", Keep),
            ("name", With(agent_name)),
            ("parent_id", With(agent_id)),
            ("task_id", Ref("tasks")),
            ("session_id", Keep),
            ("transcript_path", Keep),
            ("task_list_id", With(task_list)),
            ("worktree_path", Keep),
            ("branch", Keep),
            ("setup_state", Keep),
            ("status", Keep),
            ("status_line", Keep),
            ("permission_mode", Keep),
            ("cost_usd", Keep),
            ("tool_use_id", Keep),
            ("output_file", Keep),
            ("created_ms", Keep),
            ("last_activity_ms", Keep),
            ("closed_ms", With(closed_now)),
            ("progress", Keep),
            ("subagent_tokens", Keep),
            ("claude_home", Keep),
            ("takeover", Keep),
            ("chosen_model", Keep),
            ("chosen_effort", Keep),
            ("repo_id", With(repo_id)),
            ("driver", Keep),
            ("effort_id", Ref("efforts")),
        ],
    },
    TableRule {
        table: "conversation_entries",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("agent_id", With(agent_id)),
            ("turn", Keep),
            ("at_ms", Keep),
            ("kind", Keep),
            ("text", Keep),
            ("attachments", Keep),
            ("effort_id", Ref("efforts")),
        ],
    },
    // Open items of archived agents expire at the merge, as a restart expires them, except an
    // unfiled finding, which still waits to be filed. Payload ids (a proposal's task and
    // evidence, an unfiled finding's id) are remapped.
    TableRule {
        table: "inbox_items",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("agent_id", With(agent_id)),
            ("kind", Keep),
            ("payload", With(inbox_payload)),
            ("blocking", Keep),
            ("created_ms", Keep),
            ("resolved_ms", With(inbox_resolved_ms)),
            ("answer", With(inbox_answer)),
            ("title", Keep),
        ],
    },
    TableRule {
        table: "activity",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("at_ms", Keep),
            ("kind", Keep),
            ("agent_id", With(agent_id)),
            ("text", Keep),
        ],
    },
    TableRule {
        table: "messages",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("at_ms", Keep),
            ("from_agent", With(agent_id)),
            ("to_agent", With(agent_id)),
            ("text", Keep),
            ("msg_id", Keep),
        ],
    },
    // Every area comes over, also when that makes more than a project may make: no new one can
    // be made until some are closed.
    TableRule {
        table: "areas",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("name", With(new_name)),
            ("paths", Keep),
            ("notes", Keep),
            ("colour", Keep),
            ("created_ms", Keep),
            ("last_on_ms", Keep),
            ("closed_ms", Keep),
            // Its job ends here, so it is closed when the project opens (`Core::restore_jobs`).
            ("helper", Keep),
        ],
    },
    // A build whose job ends here is put right when the project opens (`Core::settle_builds`).
    TableRule {
        table: "builds",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("effort_id", Ref("efforts")),
            ("repo_id", With(repo_id)),
            ("size", Keep),
            ("plan", Keep),
            ("stage", Keep),
            ("try_first", Keep),
            ("to_try", Keep),
            ("built", Keep),
            ("asked", Keep),
            ("created_ms", Keep),
            ("updated_ms", Keep),
            ("branch", Keep),
            ("place", Keep),
            ("started", Keep),
            ("stages", Keep),
            ("tried", Keep),
        ],
    },
    TableRule {
        table: "build_jobs",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("build_id", Ref("builds")),
            ("task_id", Ref("tasks")),
            ("area_id", Ref("areas")),
        ],
    },
    // A job that was not finished ends: its session is archived, and its branch stays.
    TableRule {
        table: "jobs",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("area_id", Ref("areas")),
            ("task_id", Ref("tasks")),
            ("repo_id", With(repo_id)),
            ("brief", Keep),
            ("model", Keep),
            ("effort", Keep),
            ("state", With(job_state)),
            ("stages", Keep),
            ("stage", With(job_stage)),
            ("branch", Keep),
            ("base", Keep),
            ("pending", With(job_stage)),
            ("summary", Keep),
            ("created_ms", Keep),
            ("finished_ms", With(closed_now)),
            ("build_id", Ref("builds")),
            ("from_commit", Keep),
            ("merge", Keep),
            ("to_try", Keep),
            ("placed", Keep),
            ("driver", Keep),
        ],
    },
    TableRule {
        table: "passed_stages",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("job_id", Ref("jobs")),
            ("stage", Keep),
            ("result", Keep),
            ("why", Keep),
            ("page", Keep),
            ("commit_id", Keep),
            ("at_ms", Keep),
        ],
    },
    // An open idea is closed at the merge, with its chat. Its page is kept
    // (`agents::ideas::keep_pages`).
    TableRule {
        table: "ideas",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("title", Keep),
            ("words", Keep),
            ("file", Keep),
            ("sent", Keep),
            ("sent_ms", Keep),
            ("created_ms", Keep),
            ("closed_ms", With(closed_now)),
        ],
    },
    TableRule {
        table: "slice_queue",
        rows: Rows::Exclude(
            "a queued slice start belongs to the from coordinator, which is archived; ask the \
             into coordinator to start it again if still wanted",
        ),
        columns: &[
            ("id", Keep),
            ("task_id", Keep),
            ("name", Keep),
            ("brief", Keep),
            ("by_coordinator", Keep),
            ("created_ms", Keep),
            ("repo", Keep),
            ("model", Keep),
            ("effort", Keep),
            ("driver", Keep),
        ],
    },
    // Held for the from coordinator; the into coordinator gets them, marked as from before the
    // merge.
    TableRule {
        table: "coordinator_notes",
        rows: Rows::Import,
        columns: &[("id", Id), ("text", With(note_text)), ("created_ms", Keep)],
    },
    TableRule {
        table: "kept_worktrees",
        rows: Rows::SameAs(&["path"]),
        columns: &[("path", Keep), ("kept_ms", Keep)],
    },
    TableRule {
        table: "todo_items",
        rows: Rows::Import,
        columns: &[
            ("list_id", With(task_list)),
            ("item_id", Keep),
            ("agent_id", With(agent_id)),
        ],
    },
    // Legacy rows (ADR 0032 §1 leaves them in place). Map ids get `<from>.` in front.
    TableRule {
        table: "maps",
        rows: Rows::Import,
        columns: &[
            ("id", With(map_id)),
            ("task_id", Ref("tasks")),
            ("title", Keep),
            ("type", Keep),
            ("current_version", Keep),
            ("drawn_by", With(agent_id)),
            ("created_ms", Keep),
            ("updated_ms", Keep),
        ],
    },
    TableRule {
        table: "map_versions",
        rows: Rows::Import,
        columns: &[
            ("map_id", With(map_id)),
            ("version", Keep),
            ("model", Keep),
            ("drawn_by", With(agent_id)),
            ("created_ms", Keep),
        ],
    },
    // An open or queued round is closed: its research agent is archived, and the into project
    // may have its own open round.
    TableRule {
        table: "research_rounds",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("task_id", Ref("tasks")),
            ("n", Keep),
            ("opened_ms", Keep),
            ("closed_ms", With(closed_now)),
            ("brief", Keep),
            ("dir", Keep),
            ("queued", With(round_queued)),
        ],
    },
    // `path` is relative to the task's research folder, so it stays.
    TableRule {
        table: "findings",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("task_id", Ref("tasks")),
            ("round_id", Ref("research_rounds")),
            ("n", Keep),
            ("agent_id", With(agent_id)),
            ("label", Keep),
            ("description", Keep),
            ("path", Keep),
            ("body", Keep),
            ("body_from", Keep),
            ("subagent_type", Keep),
            ("started_ms", Keep),
            ("created_ms", Keep),
            ("tokens", Keep),
        ],
    },
    // A source the into project already has (same locator and content) is shared, as the core
    // shares it within a project.
    TableRule {
        table: "sources",
        rows: Rows::SameAs(&["locator", "content_hash"]),
        columns: &[
            ("id", Id),
            ("kind", Keep),
            ("locator", Keep),
            ("tool", Keep),
            ("query", Keep),
            ("content", Keep),
            ("cached", Keep),
            ("is_error", Keep),
            ("content_hash", Keep),
            ("fetched_ms", Keep),
        ],
    },
    TableRule {
        table: "finding_sources",
        rows: Rows::Import,
        columns: &[
            ("finding_id", Ref("findings")),
            ("source_id", Ref("sources")),
            ("tool_use_id", Keep),
        ],
    },
    // `[F3]` and `[S12]` citations in the body are remapped: the reader resolves them.
    TableRule {
        table: "reports",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("task_id", Ref("tasks")),
            ("round_id", Ref("research_rounds")),
            ("at_ms", Keep),
            ("body", With(report_body)),
            ("uncited", Keep),
            ("unlabelled_figures", Keep),
        ],
    },
    // `ref_id` is a finding's or a source's id, by `kind`.
    TableRule {
        table: "decision_evidence",
        rows: Rows::Import,
        columns: &[
            ("decision_id", Ref("decisions")),
            ("kind", Keep),
            ("ref_id", With(evidence_ref)),
        ],
    },
    // `path` (`findings/<id>-<label>.md`) carries the id and is rewritten with the new one.
    TableRule {
        table: "unfiled_findings",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("agent_id", With(agent_id)),
            ("label", Keep),
            ("description", Keep),
            ("path", With(unfiled_path)),
            ("body", Keep),
            ("body_from", Keep),
            ("subagent_type", Keep),
            ("started_ms", Keep),
            ("created_ms", Keep),
            ("tokens", Keep),
        ],
    },
    TableRule {
        table: "unfiled_finding_sources",
        rows: Rows::Import,
        columns: &[
            ("finding_id", Ref("unfiled_findings")),
            ("source_id", Ref("sources")),
            ("tool_use_id", Keep),
        ],
    },
    TableRule {
        table: "blocks",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("effort_id", Ref("efforts")),
            ("title", Keep),
            ("layout", Keep),
            ("x", Keep),
            ("y", Keep),
            ("created_ms", Keep),
        ],
    },
    // `ref_id` points at a finding, source, decision, task or map, by `ref_kind`.
    TableRule {
        table: "cards",
        rows: Rows::Import,
        columns: &[
            ("id", Id),
            ("effort_id", Ref("efforts")),
            ("block_id", Ref("blocks")),
            ("kind", Keep),
            ("x", Keep),
            ("y", Keep),
            ("ref_kind", Keep),
            ("ref_id", With(card_ref)),
            ("text", Keep),
            ("added_by", With(agent_id)),
            ("created_ms", Keep),
            ("seen", Keep),
        ],
    },
    TableRule {
        table: "card_links",
        rows: Rows::Import,
        columns: &[
            ("from_card", Ref("cards")),
            ("to_card", Ref("cards")),
            ("label", Keep),
        ],
    },
    TableRule {
        table: "design_variants",
        rows: Rows::Import,
        columns: &[
            ("agent_id", With(agent_id)),
            ("slots", Keep),
            ("selection", Keep),
        ],
    },
];

/// What the rewrites need: the projects, the time, and every id map.
struct Ctx {
    from: String,
    from_list: String,
    into_list: String,
    suffix: String,
    drop_repo_ids: bool,
    now: i64,
    /// Per table with an integer id: from id → into id (new, or the existing row's).
    ids: HashMap<&'static str, HashMap<i64, i64>>,
    /// Imported efforts' and areas' names, by table and from id.
    names: HashMap<(&'static str, i64), String>,
    /// Added to every imported task's `sort_order`.
    sort_base: i64,
}

impl Ctx {
    fn id(&self, table: &'static str, old: i64) -> Option<i64> {
        self.ids.get(table).and_then(|m| m.get(&old)).copied()
    }
}

/// A table's from rule, its rows, and for each the into row that stands for it (see
/// [`existing`]).
type Table<'a> = (&'a TableRule, Vec<Row<'a>>, Vec<Option<Option<i64>>>);

/// One from row, its values in its rule's column order.
struct Row<'a> {
    rule: &'a TableRule,
    values: Vec<Value>,
}

impl Row<'_> {
    fn get(&self, column: &str) -> &Value {
        self.rule
            .columns
            .iter()
            .position(|(name, _)| *name == column)
            .map_or(&Value::Null, |i| &self.values[i])
    }

    fn int(&self, column: &str) -> Option<i64> {
        match self.get(column) {
            Value::Integer(n) => Some(*n),
            _ => None,
        }
    }

    fn text(&self, column: &str) -> Option<&str> {
        match self.get(column) {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    /// The row in a few words, for the report.
    fn describe(&self) -> String {
        match (self.text("name"), self.int("id")) {
            (Some(name), _) => name.to_owned(),
            (None, Some(id)) => format!("id {id}"),
            (None, None) => "a row".to_owned(),
        }
    }
}

/// Merges the `state.db` at `from` into the one at `into` (see the module docs). Both are
/// migrated to the latest schema first, even on a dry run.
pub fn merge_state(
    into: &Path,
    from: &Path,
    opts: &MergeOptions,
) -> Result<MergeReport, MergeError> {
    for path in [into, from] {
        if !path.is_file() {
            return Err(MergeError::Missing(path.to_owned()));
        }
    }
    let canonical = |p: &Path| {
        p.canonicalize().map_err(|source| DbError::Io {
            path: p.to_owned(),
            source,
        })
    };
    let from_abs = canonical(from)?;
    if canonical(into)? == from_abs {
        return Err(MergeError::SameDatabase(from_abs));
    }
    drop(open_connection(from, STATE_MIGRATIONS)?);
    let mut conn = open_connection(into, STATE_MIGRATIONS)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        [format!("file:{}?mode=ro", uri_path(&from_abs))],
    )?;
    let result = import(&mut conn, opts);
    // Detach even on failure; the connection is dropped right after either way.
    let _ = conn.execute("DETACH DATABASE src", []);
    result
}

fn import(conn: &mut Connection, opts: &MergeOptions) -> Result<MergeReport, MergeError> {
    check_rules(conn, "src")?;
    check_rules(conn, "main")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Foreign keys are checked at commit, so the order rows go in does not matter to SQLite.
    tx.pragma_update(None, "defer_foreign_keys", true)?;
    let broken_before = foreign_key_violations(&tx)?;

    // Read every from row, and which of them an into row stands for.
    let mut data: Vec<Table> = Vec::new();
    for rule in RULES {
        let rows = read_rows(&tx, rule)?;
        let matched = rows
            .iter()
            .map(|row| existing(&tx, row))
            .collect::<Result<Vec<_>, _>>()?;
        data.push((rule, rows, matched));
    }

    let mut ctx = Ctx {
        from: opts.from_project.clone(),
        from_list: task_list_safe(&opts.from_project),
        into_list: task_list_safe(&opts.into_project),
        suffix: opts.coordinator_suffix.clone(),
        drop_repo_ids: opts.drop_repo_ids,
        now: now_ms(),
        ids: HashMap::new(),
        names: HashMap::new(),
        sort_base: tx.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM main.tasks",
            [],
            |r| r.get(0),
        )?,
    };
    for (rule, rows, matched) in &data {
        let Some(id_col) = id_column(rule) else {
            continue;
        };
        let mut next: i64 = tx.query_row(
            &format!(
                "SELECT COALESCE(MAX(\"{id_col}\"), 0) FROM main.\"{}\"",
                rule.table
            ),
            [],
            |r| r.get(0),
        )?;
        let mut map = HashMap::new();
        for (row, matched) in rows.iter().zip(matched) {
            let Some(old) = row.int(id_col) else {
                return Err(corrupt(rule.table, id_col, "an id that is not an integer"));
            };
            let new = match matched {
                Some(Some(existing)) => *existing,
                _ => {
                    next += 1;
                    next
                }
            };
            map.insert(old, new);
        }
        ctx.ids.insert(rule.table, map);
    }
    let mut notes = Vec::new();
    for named in [("efforts", "effort"), ("areas", "area")] {
        name_rows(&tx, &mut ctx, &data, named, &mut notes)?;
    }

    let mut report = MergeReport {
        dry_run: opts.dry_run,
        ..MergeReport::default()
    };
    for (rule, rows, matched) in &data {
        let before = count(&tx, "main", rule.table)?;
        let mut tally = TableCount {
            table: rule.table,
            source: rows.len() as u64,
            imported: 0,
            merged: 0,
            excluded: 0,
        };
        if let Rows::Exclude(reason) = rule.rows {
            tally.excluded = tally.source;
            report.excluded.extend(rows.iter().map(|row| Excluded {
                table: rule.table,
                row: row.describe(),
                reason,
            }));
        } else {
            let names: Vec<String> = rule
                .columns
                .iter()
                .map(|(c, _)| format!("\"{c}\""))
                .collect();
            let marks: Vec<String> = (1..=names.len()).map(|i| format!("?{i}")).collect();
            let mut insert = tx.prepare(&format!(
                "INSERT INTO main.\"{}\" ({}) VALUES ({})",
                rule.table,
                names.join(", "),
                marks.join(", ")
            ))?;
            for (row, matched) in rows.iter().zip(matched) {
                if matched.is_some() {
                    tally.merged += 1;
                    continue;
                }
                let values = convert(&ctx, row)?;
                insert.execute(rusqlite::params_from_iter(values))?;
                tally.imported += 1;
            }
        }
        let grew = count(&tx, "main", rule.table)?.saturating_sub(before);
        if grew != tally.imported
            || tally.imported + tally.merged + tally.excluded != tally.source
            || tally.source != count(&tx, "src", rule.table)?
        {
            return Err(MergeError::CountMismatch {
                table: rule.table,
                expected: tally.imported,
                found: grew,
            });
        }
        report.tables.push(tally);
    }

    let broken_after = foreign_key_violations(&tx)?;
    let broken: Vec<String> = broken_after
        .into_iter()
        .filter(|(table, n)| broken_before.get(table).is_none_or(|b| n > b))
        .map(|(table, _)| table)
        .collect();
    if !broken.is_empty() {
        return Err(MergeError::ForeignKeys(broken));
    }

    let mut tasks: Vec<(TaskId, TaskId)> = ctx
        .ids
        .get("tasks")
        .into_iter()
        .flatten()
        .map(|(old, new)| (TaskId(*old), TaskId(*new)))
        .collect();
    tasks.sort();
    report.tasks = tasks;
    report.task_lists = changed_task_lists(&tx, &ctx)?;
    // Counted by the import itself: once the rows are in, every from source matches one.
    let shared = report
        .tables
        .iter()
        .find(|t| t.table == "sources")
        .map_or(0, |t| t.merged);
    describe_changes(&tx, &ctx, shared, &mut notes)?;
    report.notes = notes;

    if opts.dry_run {
        tx.rollback()?;
    } else {
        tx.commit()?;
    }
    Ok(report)
}

/// Every table of `schema` has a rule and every rule matches the schema, column by column.
fn check_rules(conn: &Connection, schema: &str) -> Result<(), MergeError> {
    let tables: Vec<String> = conn
        .prepare(&format!(
            "SELECT name FROM {schema}.sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
        ))?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for table in &tables {
        let Some(rule) = RULES.iter().find(|r| r.table == table) else {
            return Err(MergeError::NoRule(table.clone()));
        };
        let columns: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info(?1, ?2)")?
            .query_map([table.as_str(), schema], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if let Some(column) = columns
            .iter()
            .find(|c| !rule.columns.iter().any(|(name, _)| name == c))
        {
            return Err(MergeError::NoColumnRule {
                table: table.clone(),
                column: column.clone(),
            });
        }
        if let Some((column, _)) = rule
            .columns
            .iter()
            .find(|(name, _)| !columns.iter().any(|c| c == name))
        {
            return Err(MergeError::StaleRule {
                table: rule.table,
                column,
            });
        }
    }
    if let Some(rule) = RULES.iter().find(|r| !tables.iter().any(|t| t == r.table)) {
        return Err(MergeError::StaleRule {
            table: rule.table,
            column: "",
        });
    }
    Ok(())
}

fn id_column(rule: &TableRule) -> Option<&'static str> {
    rule.columns
        .iter()
        .find(|(_, col)| matches!(col, Id))
        .map(|(name, _)| *name)
}

fn read_rows<'a>(conn: &Connection, rule: &'a TableRule) -> Result<Vec<Row<'a>>, MergeError> {
    let names: Vec<String> = rule
        .columns
        .iter()
        .map(|(c, _)| format!("\"{c}\""))
        .collect();
    let order = if names.is_empty() {
        ""
    } else {
        " ORDER BY rowid"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM src.\"{}\"{order}",
        names.join(", "),
        rule.table
    ))?;
    let rows = stmt
        .query_map([], |r| {
            (0..rule.columns.len())
                .map(|i| r.get::<_, Value>(i))
                .collect::<Result<Vec<_>, _>>()
        })?
        .map(|values| values.map(|values| Row { rule, values }))
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// The into row that stands for `row`, by its rule: `Some(id)` (`Some(None)` for a table with no
/// integer id), or `None` when it is imported.
fn existing(conn: &Connection, row: &Row) -> Result<Option<Option<i64>>, MergeError> {
    let rule = row.rule;
    match rule.rows {
        Rows::Import | Rows::Exclude(_) => Ok(None),
        Rows::FoldUnsorted => {
            Ok((row.int("id") == Some(UNSORTED_EFFORT.0)).then_some(Some(UNSORTED_EFFORT.0)))
        }
        Rows::SameAs(keys) => {
            let select = id_column(rule).map_or("1".to_owned(), |c| format!("\"{c}\""));
            let wheres: Vec<String> = keys
                .iter()
                .enumerate()
                .map(|(i, k)| format!("\"{k}\" IS ?{}", i + 1))
                .collect();
            let found: Option<Option<i64>> = conn
                .query_row(
                    &format!(
                        "SELECT {select} FROM main.\"{}\" WHERE {}",
                        rule.table,
                        wheres.join(" AND ")
                    ),
                    rusqlite::params_from_iter(keys.iter().map(|k| row.get(k))),
                    |r| r.get::<_, Value>(0),
                )
                .optional()?
                .map(|v| match v {
                    Value::Integer(n) if id_column(rule).is_some() => Some(n),
                    _ => None,
                });
            Ok(found)
        }
    }
}

/// The row's values as they go into the into table.
fn convert(ctx: &Ctx, row: &Row) -> Result<Vec<Value>, MergeError> {
    row.rule
        .columns
        .iter()
        .zip(&row.values)
        .map(|((column, col), value)| match col {
            Keep => Ok(value.clone()),
            Id => remap(ctx, row.rule.table, column, row.rule.table, value),
            Ref(target) => remap(ctx, row.rule.table, column, target, value),
            With(rewrite) => rewrite(ctx, row, value),
        })
        .collect()
}

fn remap(
    ctx: &Ctx,
    table: &'static str,
    column: &'static str,
    target: &'static str,
    value: &Value,
) -> Result<Value, MergeError> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::Integer(old) => {
            ctx.id(target, *old)
                .map(Value::Integer)
                .ok_or_else(|| MergeError::Dangling {
                    table,
                    column,
                    value: old.to_string(),
                    target,
                })
        }
        _ => Err(corrupt(table, column, "an id that is not an integer")),
    }
}

fn corrupt(table: &'static str, column: &'static str, what: impl Into<String>) -> MergeError {
    MergeError::Corrupt {
        table,
        column,
        what: what.into(),
    }
}

fn count(conn: &Connection, schema: &str, table: &str) -> Result<u64, MergeError> {
    let n: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM {schema}.\"{table}\""),
        [],
        |r| r.get(0),
    )?;
    Ok(n.max(0) as u64)
}

/// Rows of the into database whose foreign keys point at nothing, per table.
fn foreign_key_violations(conn: &Connection) -> Result<BTreeMap<String, u64>, MergeError> {
    let mut out = BTreeMap::new();
    let mut stmt = conn.prepare("PRAGMA main.foreign_key_check")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        *out.entry(row.get::<_, String>(0)?).or_default() += 1;
    }
    Ok(out)
}

/// Names every imported row of `table` (one `what` each), adding `-<from>` (then a number) to a
/// name the into project has. A closed area's name is free.
fn name_rows(
    conn: &Connection,
    ctx: &mut Ctx,
    data: &[Table],
    (table, what): (&'static str, &str),
    notes: &mut Vec<String>,
) -> Result<(), MergeError> {
    let open = if table == "areas" {
        "WHERE closed_ms IS NULL"
    } else {
        ""
    };
    let mut taken: HashSet<String> = conn
        .prepare(&format!("SELECT name FROM main.{table} {open}"))?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let Some((_, rows, matched)) = data.iter().find(|(rule, ..)| rule.table == table) else {
        return Ok(());
    };
    for (row, matched) in rows.iter().zip(matched) {
        let (Some(id), Some(name)) = (row.int("id"), row.text("name")) else {
            return Err(corrupt(
                table,
                "name",
                format!("an {what} with no id or name"),
            ));
        };
        if matched.is_some() || (table == "areas" && row.int("closed_ms").is_some()) {
            continue;
        }
        let mut new = name.to_owned();
        let mut n = 1;
        while taken.contains(&new) {
            new = if n == 1 {
                format!("{name}-{}", ctx.from_list)
            } else {
                format!("{name}-{}-{n}", ctx.from_list)
            };
            n += 1;
        }
        if new != name {
            notes.push(format!(
                "{what} {name} is named {new}: the into project has an {what} called {name}"
            ));
        }
        taken.insert(new.clone());
        ctx.names.insert((table, id), new);
    }
    Ok(())
}

/// The report's notes on what changed beyond ids, counted from the from rows.
fn describe_changes(
    conn: &Connection,
    ctx: &Ctx,
    shared: u64,
    notes: &mut Vec<String>,
) -> Result<(), MergeError> {
    let n = |sql: &str| -> Result<i64, MergeError> { Ok(conn.query_row(sql, [], |r| r.get(0))?) };
    let agents = n("SELECT COUNT(*) FROM src.agents")?;
    if agents > 0 {
        let open = n("SELECT COUNT(*) FROM src.agents WHERE closed_ms IS NULL")?;
        notes.push(format!(
            "{agents} agents imported archived ({open} were open); their ids start with {}.",
            ctx.from
        ));
    }
    let coordinators: Vec<String> = conn
        .prepare("SELECT name FROM src.agents WHERE kind = 'coordinator' ORDER BY created_ms, id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for name in coordinators {
        notes.push(format!(
            "coordinator {name} is now \"{name} {}\"",
            ctx.suffix
        ));
    }
    if n("SELECT COUNT(*) FROM src.efforts WHERE id = 1")? > 0 {
        notes.push("the from Unsorted effort folded into the into Unsorted".to_owned());
    }
    let rounds = n("SELECT COUNT(*) FROM src.research_rounds WHERE closed_ms IS NULL")?;
    if rounds > 0 {
        notes.push(format!(
            "{rounds} open or queued research rounds closed at the merge"
        ));
    }
    let expired = n("SELECT COUNT(*) FROM src.inbox_items \
         WHERE resolved_ms IS NULL AND kind != 'unfiled_finding'")?;
    if expired > 0 {
        notes.push(format!(
            "{expired} open inbox items expired at the merge (their agents are archived)"
        ));
    }
    if shared > 0 {
        notes.push(format!(
            "{shared} sources the into project already had are shared"
        ));
    }
    let held = n("SELECT COUNT(*) FROM src.coordinator_notes")?;
    if held > 0 {
        notes.push(format!(
            "{held} notes held for the from coordinator go to the into coordinator, marked {}",
            ctx.suffix
        ));
    }
    let with_repo = n("SELECT COUNT(*) FROM src.agents WHERE repo_id IS NOT NULL")?;
    if with_repo > 0 && ctx.drop_repo_ids {
        notes.push(format!(
            "{with_repo} agents lose their repo (the from project's repos are dropped)"
        ));
    } else if with_repo > 0 {
        notes.push(format!(
            "{with_repo} agents keep their registry repo ids (the repos come along)"
        ));
    }
    Ok(())
}

/// `path` as the path part of an SQLite `file:` URI.
fn uri_path(path: &Path) -> String {
    let mut out = String::new();
    for b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~".contains(b) {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// The rewrites named in RULES.

/// An agent id gets `<from>.` in front, so `coordinator` and slice names never meet the into
/// project's; `user` (an author, a card's adder) stays.
fn agent_id(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match value {
        Value::Text(id) if id != USER => Value::Text(format!("{}.{id}", ctx.from)),
        other => other.clone(),
    })
}

/// `dovetail-<from>-task-<n>` becomes `dovetail-<into>-task-<new n>`, the id the core gives that
/// task's list; other lists of the from project (`-coordinator`, `-slice-<name>`) become
/// `dovetail-<into>-merged-<from>-…`, so they never meet the into project's own.
fn task_list(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    let Value::Text(list) = value else {
        return Ok(value.clone());
    };
    let Some(rest) = list.strip_prefix(&task_list_prefix(&ctx.from_list)) else {
        return Ok(value.clone());
    };
    let task = rest
        .strip_prefix("task-")
        .and_then(|n| n.parse::<i64>().ok())
        .and_then(|n| ctx.id("tasks", n));
    Ok(Value::Text(match task {
        Some(new) => format!("{}task-{new}", task_list_prefix(&ctx.into_list)),
        None => format!(
            "{}merged-{}-{rest}",
            task_list_prefix(&ctx.into_list),
            ctx.from_list
        ),
    }))
}

/// The from project's task-list ids that the merge renames, old to new, sorted.
fn changed_task_lists(conn: &Connection, ctx: &Ctx) -> Result<Vec<(String, String)>, MergeError> {
    let lists: Vec<String> = conn
        .prepare(
            "SELECT task_list_id FROM src.agents WHERE task_list_id IS NOT NULL \
             UNION SELECT list_id FROM src.todo_items ORDER BY 1",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for old in lists {
        // `task_list` reads no other column of the row.
        let row = Row {
            rule: &RULES[0],
            values: Vec::new(),
        };
        if let Value::Text(new) = task_list(ctx, &row, &Value::Text(old.clone()))?
            && new != old
        {
            out.push((old, new));
        }
    }
    Ok(out)
}

/// NULL when the from project's repos are dropped; kept otherwise.
fn repo_id(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(if ctx.drop_repo_ids {
        Value::Null
    } else {
        value.clone()
    })
}

fn agent_name(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match (row.text("kind"), value) {
        (Some("coordinator"), Value::Text(name)) => Value::Text(format!("{name} {}", ctx.suffix)),
        (_, other) => other.clone(),
    })
}

/// NULL (still open) becomes the merge's time.
fn closed_now(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match value {
        Value::Null => Value::Integer(ctx.now),
        other => other.clone(),
    })
}

/// An unfinished job is given up at the merge.
fn job_state(_: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match row.get("finished_ms") {
        Value::Null => Value::Text("dropped".into()),
        _ => value.clone(),
    })
}

/// A job that is over is in no stage and has nothing to be told.
fn job_stage(_: &Ctx, _: &Row, _: &Value) -> Result<Value, MergeError> {
    Ok(Value::Null)
}

fn round_queued(_: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match row.get("closed_ms") {
        Value::Null => Value::Integer(0),
        _ => value.clone(),
    })
}

fn new_name(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(row
        .int("id")
        .and_then(|id| ctx.names.get(&(row.rule.table, id)))
        .map_or_else(|| value.clone(), |name| Value::Text(name.clone())))
}

fn task_sort_order(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match value {
        Value::Integer(n) => Value::Integer(n + ctx.sort_base),
        other => other.clone(),
    })
}

fn note_text(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match value {
        Value::Text(text) => Value::Text(format!("{} {text}", ctx.suffix)),
        other => other.clone(),
    })
}

fn map_id(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(match value {
        Value::Text(id) => Value::Text(format!("{}.{id}", ctx.from)),
        other => other.clone(),
    })
}

/// Whether an inbox row expires at the merge: open, and not an unfiled finding.
fn expires(row: &Row) -> bool {
    matches!(row.get("resolved_ms"), Value::Null) && row.text("kind") != Some("unfiled_finding")
}

fn inbox_resolved_ms(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(if expires(row) {
        Value::Integer(ctx.now)
    } else {
        value.clone()
    })
}

fn inbox_answer(_: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    Ok(if expires(row) {
        Value::Text("expired at merge".into())
    } else {
        value.clone()
    })
}

/// The ids inside an inbox payload (`dovetail_api::inbox::InboxKind` as JSON): a proposal's task
/// and evidence, an unfiled finding's id. A resolved item's payload is history, so an id it names
/// that no longer exists stays as written.
fn inbox_payload(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    const T: &str = "inbox_items";
    const C: &str = "payload";
    let Value::Text(text) = value else {
        return Err(corrupt(T, C, "a payload that is not text"));
    };
    let mut json: serde_json::Value =
        serde_json::from_str(text).map_err(|e| corrupt(T, C, e.to_string()))?;
    let strict = matches!(row.get("resolved_ms"), Value::Null);
    let swap = |table: &'static str, old: i64| -> Result<i64, MergeError> {
        match ctx.id(table, old) {
            Some(new) => Ok(new),
            None if !strict => Ok(old),
            None => Err(MergeError::Dangling {
                table: T,
                column: C,
                value: old.to_string(),
                target: table,
            }),
        }
    };
    if let Some(proposal) = json.get_mut("proposal") {
        if let Some(task) = proposal.get_mut("task")
            && let Some(old) = task.as_i64()
        {
            *task = swap("tasks", old)?.into();
        }
        if let Some(evidence) = proposal.get_mut("evidence").and_then(|e| e.as_array_mut()) {
            for item in evidence {
                let Some(old) = item.as_str().and_then(Evidence::parse) else {
                    return Err(corrupt(T, C, format!("evidence {item}")));
                };
                *item = String::from(remap_evidence(old, &swap)?).into();
            }
        }
    }
    if let Some(unfiled) = json.get_mut("unfiled_finding")
        && let Some(finding) = unfiled.get_mut("finding")
        && let Some(old) = finding.as_i64()
    {
        *finding = swap("unfiled_findings", old)?.into();
    }
    serde_json::to_string(&json)
        .map(Value::Text)
        .map_err(|e| corrupt(T, C, e.to_string()))
}

fn remap_evidence(
    old: Evidence,
    swap: &impl Fn(&'static str, i64) -> Result<i64, MergeError>,
) -> Result<Evidence, MergeError> {
    Ok(match old {
        Evidence::Finding(FindingId(id)) => Evidence::Finding(FindingId(swap("findings", id)?)),
        Evidence::Source(SourceId(id)) => Evidence::Source(SourceId(swap("sources", id)?)),
    })
}

/// `[F3]` and `[S12]` markers get the new ids; a marker naming no from row stays as written.
fn report_body(ctx: &Ctx, _: &Row, value: &Value) -> Result<Value, MergeError> {
    let Value::Text(body) = value else {
        return Ok(value.clone());
    };
    Ok(Value::Text(rewrite_citations(body, |letter, id| {
        ctx.id(if letter == 'F' { "findings" } else { "sources" }, id)
    })))
}

/// `text` with each `[F<n>]` / `[S<n>]` marker's number replaced by `new(letter, n)`, where it
/// gives one.
fn rewrite_citations(text: &str, new: impl Fn(char, i64) -> Option<i64>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let marker = rest[1..].chars().next().filter(|c| matches!(c, 'F' | 'S'));
        let digits = rest
            .get(2..)
            .map_or(0, |d| d.bytes().take_while(u8::is_ascii_digit).count());
        if let Some(letter) = marker
            && digits > 0
            && rest.as_bytes().get(2 + digits) == Some(&b']')
            && let Some(id) = rest[2..2 + digits]
                .parse()
                .ok()
                .and_then(|n| new(letter, n))
        {
            out.push_str(&format!("[{letter}{id}]"));
            rest = &rest[3 + digits..];
        } else {
            out.push('[');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn evidence_ref(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    let target = match row.text("kind") {
        Some("finding") => "findings",
        Some("source") => "sources",
        other => {
            return Err(corrupt(
                "decision_evidence",
                "kind",
                format!("evidence kind {other:?}"),
            ));
        }
    };
    remap(ctx, "decision_evidence", "ref_id", target, value)
}

/// A card's `ref_id` (text) by its `ref_kind`: an integer id of a finding, source, decision or
/// task, or a map's text id.
fn card_ref(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    const T: &str = "cards";
    const C: &str = "ref_id";
    let target = match row.text("ref_kind") {
        None => return Ok(value.clone()),
        Some("map") => return map_id(ctx, row, value),
        Some("finding") => "findings",
        Some("source") => "sources",
        Some("decision") => "decisions",
        Some("task") => "tasks",
        Some(other) => return Err(corrupt(T, "ref_kind", format!("ref kind {other:?}"))),
    };
    let Value::Text(text) = value else {
        return Err(corrupt(T, C, "a reference that is not text"));
    };
    let old: i64 = text
        .parse()
        .map_err(|_| corrupt(T, C, format!("{target} id {text:?}")))?;
    match remap(ctx, T, C, target, &Value::Integer(old))? {
        Value::Integer(new) => Ok(Value::Text(new.to_string())),
        other => Ok(other),
    }
}

/// `findings/<id>-<label>.md`, the unfiled finding's file under the research root, with the new
/// id; any other path stays.
fn unfiled_path(ctx: &Ctx, row: &Row, value: &Value) -> Result<Value, MergeError> {
    let (Value::Text(path), Some(old), Some(label)) = (value, row.int("id"), row.text("label"))
    else {
        return Ok(value.clone());
    };
    if *path != format!("findings/{old:02}-{label}.md") {
        return Ok(value.clone());
    }
    Ok(ctx.id("unfiled_findings", old).map_or_else(
        || value.clone(),
        |new| Value::Text(format!("findings/{new:02}-{label}.md")),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        drop(open_connection(&path, STATE_MIGRATIONS).unwrap());
        path
    }

    fn opts() -> MergeOptions {
        MergeOptions {
            from_project: "from".into(),
            into_project: "into".into(),
            coordinator_suffix: "(from, before merge)".into(),
            drop_repo_ids: false,
            dry_run: false,
        }
    }

    /// Risk 1 of the plan: a migration that adds a table or a column fails this test until
    /// RULES says how the merge brings it over (or why it does not).
    #[test]
    fn every_table_and_column_of_the_latest_schema_has_a_merge_rule() {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(fresh(dir.path(), "state.db")).unwrap();
        check_rules(&conn, "main").unwrap();
        // Every remapped reference names a table whose ids are mapped.
        for rule in RULES {
            for (column, col) in rule.columns {
                if let Ref(target) = col {
                    let target_rule = RULES.iter().find(|r| r.table == *target);
                    assert!(
                        target_rule.is_some_and(
                            |r| id_column(r).is_some() && !matches!(r.rows, Rows::Exclude(_))
                        ),
                        "{}.{column} refers to {target}, which has no id map",
                        rule.table
                    );
                }
            }
        }
    }

    #[test]
    fn a_table_with_no_rule_is_refused_and_nothing_changes() {
        let dir = tempfile::tempdir().unwrap();
        let into = fresh(dir.path(), "into.db");
        let from = fresh(dir.path(), "from.db");
        Connection::open(&from)
            .unwrap()
            .execute_batch(
                "CREATE TABLE later_table (id INTEGER PRIMARY KEY); \
                 INSERT INTO tasks (title, status) VALUES ('t', 'todo');",
            )
            .unwrap();
        let err = merge_state(&into, &from, &opts()).unwrap_err();
        assert!(
            matches!(&err, MergeError::NoRule(t) if t == "later_table"),
            "{err}"
        );
        let tasks: i64 = Connection::open(&into)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tasks, 0);
    }

    #[test]
    fn a_column_with_no_rule_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let into = fresh(dir.path(), "into.db");
        let from = fresh(dir.path(), "from.db");
        Connection::open(&from)
            .unwrap()
            .execute_batch("ALTER TABLE tasks ADD COLUMN later INTEGER")
            .unwrap();
        let err = merge_state(&into, &from, &opts()).unwrap_err();
        assert!(
            matches!(&err, MergeError::NoColumnRule { table, column }
                if table == "tasks" && column == "later"),
            "{err}"
        );
    }

    #[test]
    fn a_database_is_not_merged_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        let db = fresh(dir.path(), "state.db");
        assert!(matches!(
            merge_state(&db, &db, &opts()),
            Err(MergeError::SameDatabase(_))
        ));
        assert!(matches!(
            merge_state(&db, &dir.path().join("none.db"), &opts()),
            Err(MergeError::Missing(_))
        ));
        assert!(!dir.path().join("none.db").exists());
    }

    #[test]
    fn citations_get_new_ids_and_other_brackets_stay() {
        let new = |letter: char, id: i64| match (letter, id) {
            ('F', 1) => Some(11),
            ('S', 2) => Some(22),
            _ => None,
        };
        assert_eq!(
            rewrite_citations("a [F1], b [S2][F1] c [S9] [x] [F] [F1 é]", new),
            "a [F11], b [S22][F11] c [S9] [x] [F] [F1 é]"
        );
        assert_eq!(rewrite_citations("trailing [", new), "trailing [");
        assert_eq!(rewrite_citations("[S2", new), "[S2");
    }

    fn ctx() -> Ctx {
        let mut ids = HashMap::new();
        ids.insert("tasks", HashMap::from([(3, 103)]));
        Ctx {
            from: "old-p".into(),
            from_list: task_list_safe("old-p"),
            into_list: task_list_safe("base"),
            suffix: "(old-p, before merge)".into(),
            drop_repo_ids: false,
            now: 7,
            ids,
            names: HashMap::new(),
            sort_base: 0,
        }
    }

    #[test]
    fn task_lists_and_agent_ids_move_to_the_into_project() {
        let ctx = ctx();
        let row = Row {
            rule: &RULES[0],
            values: Vec::new(),
        };
        let list = |s: &str| match task_list(&ctx, &row, &Value::Text(s.into())).unwrap() {
            Value::Text(t) => t,
            other => panic!("{other:?}"),
        };
        assert_eq!(list("dovetail-old-p-task-3"), "dovetail-base-task-103");
        assert_eq!(
            list("dovetail-old-p-coordinator"),
            "dovetail-base-merged-old-p-coordinator"
        );
        assert_eq!(
            list("dovetail-old-p-task-9"),
            "dovetail-base-merged-old-p-task-9"
        );
        assert_eq!(list("dovetail-new-123-task-3"), "dovetail-new-123-task-3");
        assert_eq!(
            agent_id(&ctx, &row, &Value::Text("coordinator:toolu_1".into())).unwrap(),
            Value::Text("old-p.coordinator:toolu_1".into())
        );
        assert_eq!(
            agent_id(&ctx, &row, &Value::Text(USER.into())).unwrap(),
            Value::Text(USER.into())
        );
        assert_eq!(agent_id(&ctx, &row, &Value::Null).unwrap(), Value::Null);
    }

    #[test]
    fn uri_paths_escape_what_sqlite_would_read() {
        assert_eq!(
            uri_path(Path::new("/a b/c?d#e%f.db")),
            "/a%20b/c%3Fd%23e%25f.db"
        );
    }
}
