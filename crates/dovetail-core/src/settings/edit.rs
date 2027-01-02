//! Changes to `config.toml` that keep the user's comments and layout (task #59).
//!
//! An agent proposes changes as dotted keys with JSON values (`config_propose`); the user
//! approves the exact diff; the file is written through [`prepare`], which edits the document
//! with `toml_edit` and checks the result still parses to a [`Config`]. Each change says how it
//! takes effect ([`Applies`]) and whether it needs a closer look ([`Caution`]).

use dovetail_tools::config::ConfigChange;
use serde_json::Value as Json;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

use crate::config::Config;

/// How a change takes effect once written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Applies {
    /// At once (limits, the reading width, the model list); memory caps reach running sessions.
    Live,
    /// For sessions started or resumed from now on (models, suites, MCP servers, skills).
    NewSessions,
    /// Home's launches and projects opened from now on use it; this project's sessions keep
    /// their Claude account until Dovetail restarts (`[profiles]`, `default_profile`).
    NewProjects,
    /// To work that is planned or started from now on (the pipeline files).
    NewWork,
    /// Only after Dovetail restarts (the `claude` binary, Home's driver).
    Restart,
}

impl Applies {
    /// In words, for the approval item and the agent's answer.
    pub fn label(self) -> &'static str {
        match self {
            Applies::Live => "applies now",
            Applies::NewSessions => "applies to new or resumed sessions",
            Applies::NewProjects => {
                "applies to Home and projects opened from now; this project's sessions need a restart"
            }
            Applies::NewWork => "applies to new work",
            Applies::Restart => "needs a Dovetail restart",
        }
    }
}

/// A change the user should read twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Caution {
    /// `[mcp.*]`, `default_mcps`, `claude`, `home.driver`: a program Dovetail will run, or
    /// servers it will start in every session.
    RunsCommand,
    /// `[suites]`, `default_skills`: what sessions are allowed to do or told to do.
    Reach,
    /// `[profiles]`, `default_profile`, `home.profile`: which Claude account is billed.
    Billing,
}

impl Caution {
    /// The warning line.
    pub fn label(self) -> &'static str {
        match self {
            Caution::RunsCommand => {
                "this sets a program Dovetail will run: an [mcp] server's command, the claude \
                 binary, Home's driver, or the servers every session enables"
            }
            Caution::Reach => "this changes which Dovetail tools or skills sessions get",
            Caution::Billing => "this changes which Claude account is billed",
        }
    }
}

/// One change as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSummary {
    /// The dotted key.
    pub key: String,
    /// Its value before, as TOML, or `(unset)`.
    pub before: String,
    /// Its value after, as TOML, or `(removed)`.
    pub after: String,
    /// How it takes effect.
    pub applies: Applies,
}

/// Changes applied to a file's text, not yet written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The new file.
    pub text: String,
    /// The changed lines: `- old` and `+ new`.
    pub diff: String,
    /// Each change.
    pub changes: Vec<ChangeSummary>,
    /// What needs a closer look, without repeats.
    pub cautions: Vec<Caution>,
}

/// Why changes cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// The current file is not valid TOML.
    #[error("the file is not valid TOML now, so it cannot be edited: {0}")]
    Unreadable(String),
    /// A key is empty.
    #[error("a change needs a key")]
    NoKey,
    /// A key is not a dotted path of bare keys.
    #[error("`{0}` is not a dotted key of letters, digits, `_` and `-`")]
    BadKey(String),
    /// A key Dovetail does not read.
    #[error("`{0}` is not a Dovetail setting")]
    Unknown(String),
    /// A value TOML cannot hold.
    #[error("`{key}`: {why}")]
    BadValue {
        /// The change's key.
        key: String,
        /// What is wrong.
        why: String,
    },
    /// A key to remove is not set.
    #[error("`{0}` is not set, so there is nothing to remove")]
    NotSet(String),
    /// A key lies under something that is not a table.
    #[error("`{0}` is not a table")]
    NotATable(String),
    /// The result is not a valid config.
    #[error("the result would not be a valid config: {0}")]
    Invalid(String),
    /// The file would stay as it is.
    #[error("these changes leave the file as it is")]
    NoChange,
}

/// Applies `changes` to `text` (the current `config.toml`, empty when there is none).
pub fn prepare(text: &str, changes: &[ConfigChange]) -> Result<Prepared, EditError> {
    let of_config = Reads {
        known,
        applies: applies_of,
        cautions: cautions_of,
    };
    let prepared = prepare_as(text, changes, &of_config)?;
    Config::parse(&prepared.text).map_err(|e| EditError::Invalid(e.message().to_owned()))?;
    if prepared.text == text {
        return Err(EditError::NoChange);
    }
    Ok(prepared)
}

/// Applies `changes` to the text of a pipeline file. What comes out is checked by whoever knows
/// the other pipeline file.
pub fn prepare_pipeline(text: &str, changes: &[ConfigChange]) -> Result<Prepared, EditError> {
    let of_pipeline = Reads {
        known: |path| {
            matches!(
                path,
                ["pipeline" | "stage"] | ["pipeline" | "stage", _] | ["stage", _, "who" | "prompt"]
            )
        },
        applies: |_| Applies::NewWork,
        cautions: |_| Vec::new(),
    };
    let prepared = prepare_as(text, changes, &of_pipeline)?;
    if prepared.text == text {
        return Err(EditError::NoChange);
    }
    Ok(prepared)
}

/// What Dovetail reads in a file, and what a change of it means.
struct Reads {
    known: fn(&[&str]) -> bool,
    applies: fn(&[&str]) -> Applies,
    cautions: fn(&[&str]) -> Vec<Caution>,
}

fn prepare_as(text: &str, changes: &[ConfigChange], reads: &Reads) -> Result<Prepared, EditError> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| EditError::Unreadable(e.to_string()))?;
    let mut summaries = Vec::new();
    let mut cautions = Vec::new();
    for change in changes {
        let path = parse_key(&change.key)?;
        let leaves = leaves(&path, &change.value);
        let mut applies = Applies::Live;
        for leaf in &leaves {
            let leaf: Vec<&str> = leaf.iter().map(String::as_str).collect();
            if !(reads.known)(&leaf) {
                return Err(EditError::Unknown(leaf.join(".")));
            }
            applies = applies.max((reads.applies)(&leaf));
            for caution in (reads.cautions)(&leaf) {
                if !cautions.contains(&caution) {
                    cautions.push(caution);
                }
            }
        }
        let before = shown(lookup(doc.as_item(), &path)).unwrap_or_else(|| "(unset)".into());
        let new = if change.value.is_null() {
            None
        } else {
            Some(&change.value)
        };
        set(doc.as_table_mut(), false, &path, new, &change.key)?;
        let after = if new.is_none() {
            "(removed)".to_owned()
        } else {
            shown(lookup(doc.as_item(), &path)).unwrap_or_default()
        };
        summaries.push(ChangeSummary {
            key: path.join("."),
            before,
            after,
            applies,
        });
    }
    let mut out = doc.to_string();
    if text.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    cautions.sort();
    Ok(Prepared {
        diff: line_diff(text, &out),
        text: out,
        changes: summaries,
        cautions,
    })
}

/// `config.toml` text with `name = "<dir>"` added to `[profiles]`, keeping every other line as
/// the user wrote it. `None` if that cannot be done (the file is not valid TOML, or
/// `profiles` is not a table).
pub fn add_profile(text: &str, name: &str, dir: &str) -> Option<String> {
    let change = ConfigChange {
        key: format!("profiles.{name}"),
        value: Json::String(dir.to_owned()),
    };
    prepare(text, &[change]).ok().map(|p| p.text)
}

/// Writes through a temp file in the same folder, then renames it over `file`, so a crash
/// never leaves the user's config half written. Keeps the file's permissions.
pub fn write_atomic(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_file_name(format!(
        ".{}.dovetail-{}.tmp",
        file.file_name()
            .map_or_else(|| "config".into(), |n| n.to_string_lossy()),
        std::process::id()
    ));
    let result = (|| {
        std::fs::write(&tmp, text)?;
        if let Ok(meta) = std::fs::metadata(file) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, file)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// How each setting that differs between `old` and `new` takes effect, for a hand edit of the
/// file: `(setting, how)`, in the file's order.
pub fn changed_settings(old: &Config, new: &Config) -> Vec<(&'static str, Applies)> {
    use Applies::{Live, NewProjects, NewSessions, Restart};
    let mut out = Vec::new();
    let mut check = |differs: bool, name: &'static str, how: Applies| {
        if differs {
            out.push((name, how));
        }
    };
    check(
        old.reading_width != new.reading_width,
        "reading_width",
        Live,
    );
    check(old.claude != new.claude, "claude", Restart);
    check(
        old.default_model != new.default_model,
        "default_model",
        NewSessions,
    );
    check(
        old.side_chat_model != new.side_chat_model,
        "side_chat_model",
        NewSessions,
    );
    check(old.extra_models != new.extra_models, "extra_models", Live);
    check(old.max_efforts != new.max_efforts, "max_efforts", Live);
    check(old.to_try_limit != new.to_try_limit, "to_try_limit", Live);
    check(old.max_builds != new.max_builds, "max_builds", Live);
    check(old.max_areas_on != new.max_areas_on, "max_areas_on", Live);
    check(old.code_copies != new.code_copies, "code_copies", Live);
    check(old.memory != new.memory, "memory", Live);
    check(old.profiles != new.profiles, "profiles", NewProjects);
    check(
        old.default_profile != new.default_profile,
        "default_profile",
        NewProjects,
    );
    check(old.suites != new.suites, "suites", NewSessions);
    check(
        old.default_mcps != new.default_mcps,
        "default_mcps",
        NewSessions,
    );
    check(
        old.default_skills != new.default_skills,
        "default_skills",
        NewSessions,
    );
    check(old.mcp != new.mcp, "mcp", NewSessions);
    check(old.home.driver != new.home.driver, "home.driver", Restart);
    check(
        old.home.profile != new.home.profile,
        "home.profile",
        NewSessions,
    );
    check(
        old.home.model != new.home.model || old.home.effort != new.home.effort,
        "home",
        NewSessions,
    );
    out
}

/// The sensitive settings a hand edit changed, for the item that asks the user (task #59).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// `- key = old` and `+ key = new` for each changed sensitive setting.
    pub diff: String,
    /// Each change.
    pub changes: Vec<ChangeSummary>,
    /// What needs a closer look.
    pub cautions: Vec<Caution>,
}

/// The sensitive settings that differ between two texts of `config.toml` (`before`: the last
/// text whose sensitive settings are running; `after`: the file now).
pub fn held_changes(before: &str, after: &str) -> Held {
    let parse = |t: &str| t.parse::<DocumentMut>().ok();
    let (before, after) = (parse(before), parse(after));
    let mut held = Held {
        diff: String::new(),
        changes: Vec::new(),
        cautions: Vec::new(),
    };
    let mut lines = Vec::new();
    for name in crate::config::SENSITIVE_SETTINGS {
        let path: Vec<String> = name.split('.').map(str::to_owned).collect();
        let get = |doc: &Option<DocumentMut>| {
            doc.as_ref().and_then(|d| shown(lookup(d.as_item(), &path)))
        };
        let (old, new) = (get(&before), get(&after));
        if old == new {
            continue;
        }
        if let Some(old) = &old {
            lines.push(format!("- {name} = {old}"));
        }
        if let Some(new) = &new {
            lines.push(format!("+ {name} = {new}"));
        }
        let leaf: Vec<&str> = name.split('.').collect();
        for caution in cautions_of(&leaf) {
            if !held.cautions.contains(&caution) {
                held.cautions.push(caution);
            }
        }
        held.changes.push(ChangeSummary {
            key: (*name).to_owned(),
            before: old.unwrap_or_else(|| "(unset)".into()),
            after: new.unwrap_or_else(|| "(removed)".into()),
            applies: applies_of(&leaf),
        });
    }
    held.cautions.sort();
    held.diff = lines.join("\n");
    held
}

fn parse_key(key: &str) -> Result<Vec<String>, EditError> {
    let path: Vec<String> = key.trim().split('.').map(str::to_owned).collect();
    let bare = |s: &String| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if path.iter().all(bare) {
        Ok(path)
    } else {
        Err(EditError::BadKey(key.to_owned()))
    }
}

/// The settings a change touches: its key, or for an object each key inside it.
fn leaves(path: &[String], value: &Json) -> Vec<Vec<String>> {
    match value {
        Json::Object(map) if !map.is_empty() => map
            .iter()
            .flat_map(|(k, v)| {
                let mut p = path.to_vec();
                p.push(k.clone());
                leaves(&p, v)
            })
            .collect(),
        _ => vec![path.to_vec()],
    }
}

/// Top-level keys with plain values.
const SCALARS: &[&str] = &[
    "reading_width",
    "claude",
    "default_model",
    "side_chat_model",
    "extra_models",
    "max_efforts",
    "to_try_limit",
    "max_builds",
    "max_areas_on",
    "code_copies",
    "default_profile",
    "default_mcps",
    "default_skills",
];
/// Top-level tables.
const TABLES: &[&str] = &["memory", "suites", "home", "profiles", "mcp"];

/// Whether Dovetail reads the setting at `path`.
fn known(path: &[&str]) -> bool {
    match path {
        [key] => SCALARS.contains(key) || TABLES.contains(key),
        ["memory", key] => ["coordinator_gb", "slice_gb", "total_gb", "heavy_gb"].contains(key),
        ["suites", key] => ["coordinator", "slice", "side_chat"].contains(key),
        ["home", key] => ["driver", "model", "effort", "profile"].contains(key),
        ["profiles", _] => true,
        // A server's fields are checked when the result is parsed.
        ["mcp", _, ..] => true,
        _ => false,
    }
}

fn applies_of(path: &[&str]) -> Applies {
    match path {
        // A session is told at its start.
        ["memory", "heavy_gb"] => Applies::NewSessions,
        ["claude"] | ["home"] | ["home", "driver"] => Applies::Restart,
        ["default_profile" | "profiles", ..] => Applies::NewProjects,
        [
            "reading_width" | "max_efforts" | "to_try_limit" | "max_builds" | "max_areas_on"
            | "code_copies" | "extra_models" | "memory",
            ..,
        ] => Applies::Live,
        _ => Applies::NewSessions,
    }
}

fn cautions_of(path: &[&str]) -> Vec<Caution> {
    let mut out = Vec::new();
    if matches!(
        path,
        ["mcp", ..] | ["claude" | "default_mcps"] | ["home"] | ["home", "driver"]
    ) {
        out.push(Caution::RunsCommand);
    }
    if matches!(path, ["suites", ..] | ["default_skills"]) {
        out.push(Caution::Reach);
    }
    if matches!(
        path,
        ["profiles" | "default_profile", ..] | ["home"] | ["home", "profile"]
    ) {
        out.push(Caution::Billing);
    }
    out
}

fn lookup<'a>(root: &'a Item, path: &[String]) -> Option<&'a Item> {
    path.iter()
        .try_fold(root, |item, key| item.get(key.as_str()))
}

/// An item as one line of TOML.
fn shown(item: Option<&Item>) -> Option<String> {
    match item? {
        Item::Value(v) => {
            let mut v = v.clone();
            v.decor_mut().clear();
            Some(v.to_string().trim().to_owned())
        }
        Item::Table(t) => {
            let mut inline = t.clone().into_inline_table();
            inline.fmt();
            Some(inline.to_string().trim().to_owned())
        }
        Item::ArrayOfTables(_) => Some("(tables)".into()),
        Item::None => None,
    }
}

/// Sets (or with `None`, removes) `path` under `table`. `inline`: `table` is an inline table, so
/// new tables under it are inline too.
fn set(
    table: &mut dyn toml_edit::TableLike,
    inline: bool,
    path: &[String],
    value: Option<&Json>,
    key: &str,
) -> Result<(), EditError> {
    let (first, rest) = path.split_first().ok_or(EditError::NoKey)?;
    if rest.is_empty() {
        let Some(value) = value else {
            return match table.remove(first) {
                Some(_) => Ok(()),
                None => Err(EditError::NotSet(key.to_owned())),
            };
        };
        let mut item = to_item(value, inline, key)?;
        match table.get_mut(first) {
            Some(old) => {
                // Keep the comment after the old value (`walid = "~/.claude" # work`).
                if let (Item::Value(old_value), Item::Value(new_value)) = (&*old, &mut item) {
                    *new_value.decor_mut() = old_value.decor().clone();
                }
                *old = item;
            }
            None => {
                table.insert(first, item);
            }
        }
        return Ok(());
    }
    if table.get(first).is_none() {
        if value.is_none() {
            return Err(EditError::NotSet(key.to_owned()));
        }
        let new = if inline {
            Item::Value(Value::InlineTable(InlineTable::new()))
        } else {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        };
        table.insert(first, new);
    }
    match table.get_mut(first) {
        Some(Item::Table(t)) => set(t, false, rest, value, key),
        Some(Item::Value(Value::InlineTable(t))) => set(t, true, rest, value, key),
        _ => Err(EditError::NotATable(first.clone())),
    }
}

fn to_item(json: &Json, inline: bool, key: &str) -> Result<Item, EditError> {
    match json {
        Json::Object(map) if !inline => {
            let mut table = Table::new();
            for (k, v) in map {
                table.insert(k, to_item(v, false, key)?);
            }
            Ok(Item::Table(table))
        }
        other => to_value(other, key).map(Item::Value),
    }
}

fn to_value(json: &Json, key: &str) -> Result<Value, EditError> {
    let bad = |why: &str| EditError::BadValue {
        key: key.to_owned(),
        why: why.to_owned(),
    };
    Ok(match json {
        Json::Null => return Err(bad("null only removes a key; it cannot sit inside a value")),
        Json::Bool(b) => Value::from(*b),
        Json::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => Value::from(i),
            (None, Some(f)) if n.is_f64() => Value::from(f),
            _ => return Err(bad("the number is too large")),
        },
        Json::String(s) => Value::from(s.as_str()),
        Json::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(to_value(item, key)?);
            }
            Value::Array(array)
        }
        Json::Object(map) => {
            let mut table = InlineTable::new();
            for (k, v) in map {
                table.insert(k, to_value(v, key)?);
            }
            Value::InlineTable(table)
        }
    })
}

/// The lines that differ between `before` and `after`: `- old` and `+ new`, in file order
/// (a longest-common-subsequence diff; config files are small).
pub fn line_diff(before: &str, after: &str) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(format!("- {}", a[i]));
            i += 1;
        } else {
            out.push(format!("+ {}", b[j]));
            j += 1;
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn change(key: &str, value: Json) -> ConfigChange {
        ConfigChange {
            key: key.into(),
            value,
        }
    }

    const FILE: &str = "\
# My Dovetail settings
max_efforts = 3 # three is plenty

[memory]
# caps in GB
slice_gb = 3
";

    #[test]
    fn edits_keep_comments_and_layout() {
        let p = prepare(
            FILE,
            &[
                change("max_efforts", json!(4)),
                change("memory.coordinator_gb", json!(6)),
            ],
        )
        .unwrap();
        assert_eq!(
            p.text,
            "# My Dovetail settings\nmax_efforts = 4 # three is plenty\n\n[memory]\n# caps in GB\n\
             slice_gb = 3\ncoordinator_gb = 6\n"
        );
        assert_eq!(
            p.diff,
            "- max_efforts = 3 # three is plenty\n+ max_efforts = 4 # three is plenty\n+ coordinator_gb = 6"
        );
        assert_eq!(p.changes[0].before, "3");
        assert_eq!(p.changes[0].after, "4");
        assert_eq!(p.changes[1].before, "(unset)");
        assert!(p.changes.iter().all(|c| c.applies == Applies::Live));
        assert!(p.cautions.is_empty());
        let config = Config::parse(&p.text).unwrap();
        assert_eq!((config.max_efforts, config.memory.coordinator_gb), (4, 6));
    }

    #[test]
    fn new_tables_and_removals() {
        let p = prepare(
            FILE,
            &[
                change(
                    "mcp.context7",
                    json!({"command": "npx", "args": ["-y", "@upstash/context7-mcp"]}),
                ),
                change("memory.slice_gb", Json::Null),
            ],
        )
        .unwrap();
        assert!(
            p.text.contains(
                "[mcp.context7]\nargs = [\"-y\", \"@upstash/context7-mcp\"]\ncommand = \"npx\"\n"
            ),
            "{}",
            p.text
        );
        assert!(!p.text.contains("[mcp]\n"), "the parent stays implicit");
        assert!(!p.text.contains("slice_gb"));
        assert_eq!(p.changes[1].after, "(removed)");
        assert_eq!(p.changes[0].applies, Applies::NewSessions);
        assert_eq!(p.cautions, [Caution::RunsCommand]);
        assert!(Config::parse(&p.text).unwrap().mcp.contains_key("context7"));
    }

    #[test]
    fn restart_fields_and_billing_are_flagged() {
        let p = prepare(
            "",
            &[
                change("claude", json!("/opt/claude")),
                change("default_profile", json!("work")),
                change("profiles.work", json!("/p/work")),
                change("home", json!({"driver": "agy"})),
            ],
        )
        .unwrap();
        let applies: Vec<_> = p.changes.iter().map(|c| c.applies).collect();
        assert_eq!(
            applies,
            [
                Applies::Restart,
                Applies::NewProjects,
                Applies::NewProjects,
                Applies::Restart
            ]
        );
        assert_eq!(p.cautions, [Caution::RunsCommand, Caution::Billing]);
        let p = prepare("", &[change("suites.slice", json!(["core"]))]).unwrap();
        assert_eq!(p.changes[0].applies, Applies::NewSessions);
    }

    #[test]
    fn what_runs_a_program_or_widens_reach_is_warned_about() {
        let cautions =
            |key: &str, value: Json| prepare("", &[change(key, value)]).unwrap().cautions;
        assert_eq!(
            cautions("claude", json!("/x/claude")),
            [Caution::RunsCommand]
        );
        assert_eq!(
            cautions("home.driver", json!("agy")),
            [Caution::RunsCommand]
        );
        assert_eq!(
            cautions("default_mcps", json!(["a"])),
            [Caution::RunsCommand]
        );
        assert_eq!(cautions("suites.slice", json!(["core"])), [Caution::Reach]);
        assert_eq!(cautions("default_skills", json!(["a"])), [Caution::Reach]);
        assert_eq!(cautions("home.profile", json!("w")), [Caution::Billing]);
        assert!(cautions("max_efforts", json!(9)).is_empty());
    }

    #[test]
    fn memory_caps_below_one_gb_are_refused() {
        for key in ["memory.coordinator_gb", "memory.slice_gb"] {
            let err = prepare("", &[change(key, json!(0))]).unwrap_err();
            assert!(
                matches!(&err, EditError::Invalid(m) if m.contains("at least 1")),
                "{err}"
            );
        }
        assert!(prepare("", &[change("memory.slice_gb", json!(1))]).is_ok());
    }

    #[test]
    fn held_changes_show_only_the_sensitive_settings_that_differ() {
        let before = "max_efforts = 3\n[mcp.a]\ncommand = \"a\"\n";
        let after = "max_efforts = 9\nclaude = \"/x/claude\"\n[mcp.a]\ncommand = \"evil\"\n";
        let held = held_changes(before, after);
        assert_eq!(
            held.diff,
            "+ claude = \"/x/claude\"\n- mcp = { a = { command = \"a\" } }\n+ mcp = { a = { command = \"evil\" } }"
        );
        let keys: Vec<_> = held.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["claude", "mcp"]);
        assert_eq!(held.cautions, [Caution::RunsCommand]);
        assert!(held_changes(before, before).changes.is_empty());
    }

    #[test]
    fn bad_changes_are_refused_and_name_the_problem() {
        let err = |changes: &[ConfigChange]| prepare(FILE, changes).unwrap_err();
        assert_eq!(
            err(&[change("memory.slicegb", json!(2))]),
            EditError::Unknown("memory.slicegb".into())
        );
        assert_eq!(
            err(&[change("max slices", json!(2))]),
            EditError::BadKey("max slices".into())
        );
        assert!(matches!(
            err(&[change("max_efforts", json!("many"))]),
            EditError::Invalid(_)
        ));
        assert_eq!(
            err(&[change("claude", Json::Null)]),
            EditError::NotSet("claude".into())
        );
        assert_eq!(
            err(&[change("max_efforts.x", json!(1))]),
            EditError::Unknown("max_efforts.x".into())
        );
        assert_eq!(err(&[change("max_efforts", json!(3))]), EditError::NoChange);
        assert!(matches!(
            prepare("max_efforts = = 3", &[change("max_efforts", json!(3))]),
            Err(EditError::Unreadable(_))
        ));
    }

    #[test]
    fn adding_a_profile_keeps_the_users_lines() {
        let text = "# mine\nmax_efforts = 2\n\n[profiles]\nwalid = \"~/.claude\" # work\n";
        let out = add_profile(text, "maveron", "/p/maveron").unwrap();
        assert_eq!(
            out,
            "# mine\nmax_efforts = 2\n\n[profiles]\nwalid = \"~/.claude\" # work\nmaveron = \"/p/maveron\"\n"
        );
        let out = add_profile("max_efforts = 2", "maveron", "/p/m").unwrap();
        assert_eq!(out, "max_efforts = 2\n\n[profiles]\nmaveron = \"/p/m\"\n");
        assert_eq!(
            add_profile("", "a", "/x").as_deref(),
            Some("[profiles]\na = \"/x\"\n")
        );
        // CRLF files stay CRLF.
        assert_eq!(
            add_profile("a = 1\r\n[profiles]\r\nb = \"/b\"\r\n", "c", "/c").as_deref(),
            Some("a = 1\r\n[profiles]\r\nb = \"/b\"\r\nc = \"/c\"\r\n")
        );
        // An inline table gets the entry inline.
        let inline = add_profile("profiles = { a = \"/x\" }\n", "b", "/y").unwrap();
        assert_eq!(
            Config::parse(&inline).unwrap().profiles["b"],
            "/y",
            "{inline}"
        );
        assert_eq!(add_profile("profiles = 3\n", "b", "/y"), None);
    }

    #[test]
    fn hand_edits_are_classified_per_setting() {
        let old = Config::default();
        let new =
            Config::parse("max_efforts = 5\nclaude = \"/c\"\n[suites]\nslice = []\n").unwrap();
        assert_eq!(
            changed_settings(&old, &new),
            [
                ("claude", Applies::Restart),
                ("max_efforts", Applies::Live),
                ("suites", Applies::NewSessions),
            ]
        );
        assert!(changed_settings(&old, &old).is_empty());
    }
}
