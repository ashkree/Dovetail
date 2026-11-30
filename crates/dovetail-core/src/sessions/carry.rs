//! Per-folder agent state follows a path change (ADR 0033 point 3, ADR 0034): a worktree
//! migration now, a repo move or a project id rename later.
//!
//! Claude Code keeps two things per working folder, both keyed by the folder's absolute path:
//! the folder `<claude home>/projects/<encoded path>/` (transcripts, subagent transcripts,
//! memory), and the entry `projects["<path>"]` in `.claude.json` (trust, allowed tools).
//! [`carry_claude_state`] moves the first and copies the second. [`rewrite_agent_paths`] then
//! re-points the paths Dovetail stores. agy resumes by conversation id, so nothing of its state
//! is carried.
//!
//! Nothing is ever overwritten: where the new folder already holds an entry of the same name,
//! the old one stays where it is and is listed as a clash.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde_json::Value;

use crate::sessions::launch::claude_project_folder;

/// Errors from carrying state over.
#[derive(Debug, thiserror::Error)]
pub enum CarryError {
    /// A file or folder could not be read, moved or written.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The cause.
        source: std::io::Error,
    },
    /// `.claude.json` is not JSON, or not an object where one was expected.
    #[error("{}: {message}", .path.display())]
    Json {
        /// The file.
        path: PathBuf,
        /// What was wrong.
        message: String,
    },
}

fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> CarryError {
    let context = context.into();
    move |source| CarryError::Io { context, source }
}

/// What happened to the Claude project folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderCarry {
    /// There was no folder for the old path: nothing to do.
    Absent,
    /// The folder was renamed as a whole.
    Renamed,
    /// The new folder existed; entries were moved into it one by one.
    Merged,
}

/// What happened to the `.claude.json` entry of the old path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryCarry {
    /// No `.claude.json`, or no entry for the old path: nothing to do.
    Absent,
    /// The entry was copied to the new path; the old one is kept.
    Copied,
    /// The new path had an entry already; it was left as it was.
    Kept,
}

/// The result of [`carry_claude_state`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarryReport {
    /// The old project folder, `<home>/projects/<encoded old path>`.
    pub from: PathBuf,
    /// The new project folder.
    pub to: PathBuf,
    /// What happened to the folder.
    pub folder: FolderCarry,
    /// Entries moved, relative to the folders (only filled for [`FolderCarry::Merged`]; a rename
    /// moves everything).
    pub moved: Vec<PathBuf>,
    /// Files left in the old folder because the new one has a file of the same name.
    pub clashes: Vec<PathBuf>,
    /// What happened to the `.claude.json` entry.
    pub entry: EntryCarry,
}

impl CarryReport {
    /// Where `file`, a path under the old folder, is now: under the new folder when it was
    /// carried, `None` when it stayed (a clash) or was never under the old folder.
    pub fn carried(&self, file: &Path) -> Option<PathBuf> {
        let rel = file.strip_prefix(&self.from).ok()?;
        let moved = match self.folder {
            FolderCarry::Absent => false,
            FolderCarry::Renamed => true,
            FolderCarry::Merged => self.moved.iter().any(|m| rel.starts_with(m)),
        };
        moved.then(|| self.to.join(rel))
    }
}

/// The `.claude.json` that goes with Claude home `home`: `<home>/.claude.json` for a profile
/// folder (`CLAUDE_CONFIG_DIR`), `~/.claude.json` for the default `~/.claude` unless that folder
/// has its own.
pub fn claude_json(home: &Path) -> PathBuf {
    let inside = home.join(".claude.json");
    let user_home = crate::paths::home_dir();
    if !inside.exists() && !user_home.as_os_str().is_empty() && home == user_home.join(".claude") {
        user_home.join(".claude.json")
    } else {
        inside
    }
}

/// Carries Claude Code's per-folder state from `old_cwd` to `new_cwd` under Claude home `home`:
/// renames the project folder (or merges into an existing one, file by file, never overwriting),
/// and copies the `.claude.json` entry to the new path when it has none, keeping the old entry.
/// Missing pieces are no-ops. Run it only while no session of either folder is running.
pub fn carry_claude_state(
    home: &Path,
    old_cwd: &Path,
    new_cwd: &Path,
) -> Result<CarryReport, CarryError> {
    carry_with_json(home, &claude_json(home), old_cwd, new_cwd)
}

/// Copies only the `.claude.json` entry of `old_cwd` to `new_cwd` (trust, allowed tools), when
/// the new path has none, keeping the old one: for a session still running, whose project
/// folder must wait for [`carry_session`] at its next start.
pub fn carry_claude_entry(
    home: &Path,
    old_cwd: &Path,
    new_cwd: &Path,
) -> Result<EntryCarry, CarryError> {
    copy_entry(&claude_json(home), old_cwd, new_cwd)
}

/// Moves one session's files, `<session>.jsonl` and its `<session>/` folder (subagent
/// transcripts, tool results), from project folder `from` to `to`, never overwriting: a name
/// `to` has already stays in `from` and is listed as a clash. The rest of `from` stays: other
/// sessions may still write there. Missing files are no-ops.
pub fn carry_session(from: &Path, to: &Path, session: &str) -> Result<CarryReport, CarryError> {
    let mut report = CarryReport {
        from: from.to_owned(),
        to: to.to_owned(),
        folder: FolderCarry::Absent,
        moved: Vec::new(),
        clashes: Vec::new(),
        entry: EntryCarry::Absent,
    };
    if from == to {
        return Ok(report);
    }
    for name in [format!("{session}.jsonl"), session.to_owned()] {
        let (src, dst) = (from.join(&name), to.join(&name));
        if fs::symlink_metadata(&src).is_err() {
            continue;
        }
        if fs::symlink_metadata(&dst).is_ok() {
            report.clashes.push(PathBuf::from(name));
            continue;
        }
        fs::create_dir_all(to).map_err(io(format!("creating {}", to.display())))?;
        fs::rename(&src, &dst).map_err(io(format!(
            "moving {} to {}",
            src.display(),
            dst.display()
        )))?;
        report.moved.push(PathBuf::from(name));
        report.folder = FolderCarry::Merged;
    }
    Ok(report)
}

/// [`carry_claude_state`] with the `.claude.json` path given.
fn carry_with_json(
    home: &Path,
    json: &Path,
    old_cwd: &Path,
    new_cwd: &Path,
) -> Result<CarryReport, CarryError> {
    let mut report = carry_folder(
        &claude_project_folder(home, old_cwd),
        &claude_project_folder(home, new_cwd),
    )?;
    report.entry = copy_entry(json, old_cwd, new_cwd)?;
    Ok(report)
}

/// Moves folder `from` to `to`: renamed as a whole when `to` is absent, else merged into it file
/// by file, never overwriting (a file both have stays in `from` and is listed as a clash). A
/// missing `from` is a no-op. The report's `entry` is always [`EntryCarry::Absent`]. Also used
/// for Claude Code's `tasks/<list id>/` folders when a task-list id changes (ADR 0033 M5).
pub fn carry_folder(from: &Path, to: &Path) -> Result<CarryReport, CarryError> {
    let mut report = CarryReport {
        from: from.to_owned(),
        to: to.to_owned(),
        folder: FolderCarry::Absent,
        moved: Vec::new(),
        clashes: Vec::new(),
        entry: EntryCarry::Absent,
    };
    if from != to && from.is_dir() {
        if fs::symlink_metadata(to).is_err() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(io(format!("creating {}", parent.display())))?;
            }
            fs::rename(from, to).map_err(io(format!(
                "renaming {} to {}",
                from.display(),
                to.display()
            )))?;
            report.folder = FolderCarry::Renamed;
        } else {
            merge_into(from, to, Path::new(""), &mut report)?;
            report.folder = FolderCarry::Merged;
        }
    }
    Ok(report)
}

/// The `tasks/<list>` folders of a task-list rename that exist: for each Claude home in `homes`
/// and each `(old, new)` list id, `(<home>/tasks/<old>, <home>/tasks/<new>)` when the old folder
/// is there. Reads only.
pub fn task_list_folders(homes: &[PathBuf], lists: &[(String, String)]) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    for home in homes {
        let tasks = home.join("tasks");
        for (old, new) in lists {
            let from = tasks.join(old);
            if from.is_dir() {
                out.push((from, tasks.join(new)));
            }
        }
    }
    out
}

/// Moves every entry of `from/rel` into `to/rel`: an entry the target lacks is renamed over as a
/// whole; a folder both have is merged; a file both have stays (a clash). Folders left empty are
/// removed.
fn merge_into(
    from: &Path,
    to: &Path,
    rel: &Path,
    report: &mut CarryReport,
) -> Result<(), CarryError> {
    let src_dir = from.join(rel);
    let mut names: Vec<OsString> = fs::read_dir(&src_dir)
        .map_err(io(format!("reading {}", src_dir.display())))?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<Result<_, _>>()
        .map_err(io(format!("reading {}", src_dir.display())))?;
    names.sort();
    for name in names {
        let rel = rel.join(&name);
        let src = from.join(&rel);
        let dst = to.join(&rel);
        match fs::symlink_metadata(&dst) {
            Err(_) => {
                fs::rename(&src, &dst).map_err(io(format!(
                    "moving {} to {}",
                    src.display(),
                    dst.display()
                )))?;
                report.moved.push(rel);
            }
            Ok(dm) if dm.is_dir() && fs::symlink_metadata(&src).is_ok_and(|m| m.is_dir()) => {
                merge_into(from, to, &rel, report)?;
            }
            Ok(_) => report.clashes.push(rel),
        }
    }
    // Only an empty folder goes; one that still holds a clash stays.
    let _ = fs::remove_dir(&src_dir);
    Ok(())
}

/// Copies `projects["<old>"]` to `projects["<new>"]` in `json` when the new key is absent,
/// writing atomically and leaving every other value as it was.
fn copy_entry(json: &Path, old: &Path, new: &Path) -> Result<EntryCarry, CarryError> {
    let text = match fs::read_to_string(json) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(EntryCarry::Absent),
        Err(e) => return Err(io(format!("reading {}", json.display()))(e)),
    };
    let bad = |message: &str| CarryError::Json {
        path: json.to_owned(),
        message: message.to_owned(),
    };
    let mut doc: Value = serde_json::from_str(&text).map_err(|e| bad(&e.to_string()))?;
    let Some(projects) = doc.get_mut("projects") else {
        return Ok(EntryCarry::Absent);
    };
    let projects = projects
        .as_object_mut()
        .ok_or_else(|| bad("`projects` is not an object"))?;
    let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
    let Some(entry) = projects.get(old.as_ref()).cloned() else {
        return Ok(EntryCarry::Absent);
    };
    if projects.contains_key(new.as_ref()) {
        return Ok(EntryCarry::Kept);
    }
    projects.insert(new.into_owned(), entry);
    let out = serde_json::to_string_pretty(&doc).map_err(|e| bad(&e.to_string()))?;
    let tmp = json.with_extension("json.dovetail-tmp");
    fs::write(&tmp, out).map_err(io(format!("writing {}", tmp.display())))?;
    // Keep the file's mode (it may hold tokens): a fresh file would get the umask's.
    if let Ok(meta) = fs::metadata(json) {
        fs::set_permissions(&tmp, meta.permissions())
            .map_err(io(format!("setting the mode of {}", tmp.display())))?;
    }
    fs::rename(&tmp, json).map_err(io(format!("writing {}", json.display())))?;
    Ok(EntryCarry::Copied)
}

/// The files under `dir`, counted recursively; 0 when it is missing or unreadable. Reads only:
/// for `--dry-run` descriptions.
pub fn count_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => count_files(&e.path()),
            Ok(_) => 1,
            Err(_) => 0,
        })
        .sum()
}

/// Claude Code's memory folder for working folder `cwd` under Claude home `home`:
/// `<home>/projects/<encoded cwd>/memory`.
pub fn memory_folder(home: &Path, cwd: &Path) -> PathBuf {
    claude_project_folder(home, cwd).join("memory")
}

/// What [`copy_memory`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryCopy {
    /// The old memory folder.
    pub from: PathBuf,
    /// The new memory folder.
    pub to: PathBuf,
    /// Files copied, relative to the folders.
    pub copied: Vec<PathBuf>,
    /// Files not copied because the new folder has one of the same name (it is kept).
    pub clashes: Vec<PathBuf>,
}

/// Copies Claude Code's memory for `old_cwd` to `new_cwd` under Claude home `home`, file by file,
/// never overwriting: a name the new folder has already is kept and listed as a clash. The old
/// folder stays as it was (its session stays readable there), so this is safe while that session
/// runs. A missing old folder is a no-op. Used when the coordinator's folder changes (a working
/// directory set or cleared, ADR 0033).
pub fn copy_memory(home: &Path, old_cwd: &Path, new_cwd: &Path) -> Result<MemoryCopy, CarryError> {
    let mut report = MemoryCopy {
        from: memory_folder(home, old_cwd),
        to: memory_folder(home, new_cwd),
        ..MemoryCopy::default()
    };
    if report.from != report.to && report.from.is_dir() {
        let (from, to) = (report.from.clone(), report.to.clone());
        copy_into(&from, &to, Path::new(""), &mut report)?;
    }
    Ok(report)
}

fn copy_into(
    from: &Path,
    to: &Path,
    rel: &Path,
    report: &mut MemoryCopy,
) -> Result<(), CarryError> {
    let src_dir = from.join(rel);
    let dst_dir = to.join(rel);
    fs::create_dir_all(&dst_dir).map_err(io(format!("creating {}", dst_dir.display())))?;
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(&src_dir)
        .map_err(io(format!("reading {}", src_dir.display())))?
        .collect::<Result<_, _>>()
        .map_err(io(format!("reading {}", src_dir.display())))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let rel = rel.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(io(format!("reading {}", entry.path().display())))?;
        if kind.is_dir() {
            copy_into(from, to, &rel, report)?;
            continue;
        }
        let dst = to.join(&rel);
        if fs::symlink_metadata(&dst).is_ok() {
            report.clashes.push(rel);
            continue;
        }
        fs::copy(entry.path(), &dst).map_err(io(format!(
            "copying {} to {}",
            entry.path().display(),
            dst.display()
        )))?;
        report.copied.push(rel);
    }
    Ok(())
}

/// `path` with `old` replaced by `new` when `old` is `path` or one of its parent folders (a
/// component boundary: `/a/b` is a prefix of `/a/b/c`, not of `/a/bc`).
pub fn rebase(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    Some(if rest.as_os_str().is_empty() {
        new.to_owned()
    } else {
        new.join(rest)
    })
}

/// How many stored paths [`rewrite_agent_paths`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rewritten {
    /// `agents.worktree_path` values.
    pub worktrees: usize,
    /// `agents.transcript_path` values.
    pub transcripts: usize,
    /// `kept_worktrees.path` values.
    pub kept: usize,
}

/// Re-points the paths stored in a project's `state.db` after `old_prefix` became `new_prefix`:
/// `agents.worktree_path` and `kept_worktrees.path` at or under it, and `agents.transcript_path`
/// only where one of `carried` moved the transcript (a clash leaves it where it was). Runs in one
/// transaction. Called on the DB thread ([`crate::db::Db::rewrite_agent_paths`]).
pub fn rewrite_agent_paths(
    conn: &mut Connection,
    old_prefix: &Path,
    new_prefix: &Path,
    carried: &[CarryReport],
) -> rusqlite::Result<Rewritten> {
    let tx = conn.transaction()?;
    let mut done = Rewritten::default();
    let rows: Vec<(String, Option<String>, Option<String>)> = {
        let mut stmt = tx.prepare("SELECT id, worktree_path, transcript_path FROM agents")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?
    };
    for (id, worktree, transcript) in rows {
        if let Some(new) = worktree.and_then(|w| rebase(Path::new(&w), old_prefix, new_prefix)) {
            tx.execute(
                "UPDATE agents SET worktree_path = ?2 WHERE id = ?1",
                params![id, new.to_string_lossy()],
            )?;
            done.worktrees += 1;
        }
        let moved = transcript.and_then(|t| carried.iter().find_map(|c| c.carried(Path::new(&t))));
        if let Some(new) = moved {
            tx.execute(
                "UPDATE agents SET transcript_path = ?2 WHERE id = ?1",
                params![id, new.to_string_lossy()],
            )?;
            done.transcripts += 1;
        }
    }
    let kept: Vec<String> = {
        let mut stmt = tx.prepare("SELECT path FROM kept_worktrees")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };
    for path in kept {
        if let Some(new) = rebase(Path::new(&path), old_prefix, new_prefix) {
            // A kept path already recorded at the new place wins; the old row goes.
            tx.execute(
                "INSERT OR IGNORE INTO kept_worktrees (path, kept_ms) \
                 SELECT ?2, kept_ms FROM kept_worktrees WHERE path = ?1",
                params![path, new.to_string_lossy()],
            )?;
            tx.execute("DELETE FROM kept_worktrees WHERE path = ?1", params![path])?;
            done.kept += 1;
        }
    }
    tx.commit()?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        fs::write(path, text).expect("write");
    }

    #[test]
    fn one_session_moves_and_the_rest_of_its_folder_stays() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (from, to) = (dir.path().join("old"), dir.path().join("new"));
        write(&from.join("s1.jsonl"), "mine");
        write(&from.join("s1/subagents/a.jsonl"), "sub");
        write(&from.join("s2.jsonl"), "another session");
        let report = carry_session(&from, &to, "s1").expect("carry");
        assert_eq!(fs::read_to_string(to.join("s1.jsonl")).unwrap(), "mine");
        assert!(to.join("s1/subagents/a.jsonl").exists());
        assert!(from.join("s2.jsonl").exists(), "other sessions stay");
        assert_eq!(
            report.carried(&from.join("s1/subagents/a.jsonl")),
            Some(to.join("s1/subagents/a.jsonl"))
        );
        assert_eq!(report.carried(&from.join("s2.jsonl")), None);
    }

    #[test]
    fn a_session_the_new_folder_has_already_stays() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (from, to) = (dir.path().join("old"), dir.path().join("new"));
        write(&from.join("s1.jsonl"), "old");
        write(&to.join("s1.jsonl"), "new");
        let report = carry_session(&from, &to, "s1").expect("carry");
        assert_eq!(report.clashes, vec![PathBuf::from("s1.jsonl")]);
        assert_eq!(fs::read_to_string(from.join("s1.jsonl")).unwrap(), "old");
        assert_eq!(fs::read_to_string(to.join("s1.jsonl")).unwrap(), "new");
    }

    #[test]
    fn a_folder_is_renamed_when_the_new_one_is_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("claude");
        let (old, new) = (Path::new("/w/data/wt/s"), Path::new("/w/repo/.worktrees/s"));
        let from = claude_project_folder(&home, old);
        write(&from.join("abc.jsonl"), "t");
        write(&from.join("memory/notes.md"), "m");
        let json = home.join(".claude.json");
        let report = carry_with_json(&home, &json, old, new).expect("carry");
        assert_eq!(report.folder, FolderCarry::Renamed);
        assert!(!from.exists());
        let to = claude_project_folder(&home, new);
        assert_eq!(to, home.join("projects/-w-repo--worktrees-s"));
        assert!(to.join("abc.jsonl").exists() && to.join("memory/notes.md").exists());
        assert_eq!(
            report.carried(&from.join("abc.jsonl")),
            Some(to.join("abc.jsonl"))
        );
        assert_eq!(report.entry, EntryCarry::Absent);
    }

    #[test]
    fn an_existing_folder_is_merged_file_by_file_and_clashes_stay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("claude");
        let (old, new) = (Path::new("/old/s"), Path::new("/new/s"));
        let from = claude_project_folder(&home, old);
        let to = claude_project_folder(&home, new);
        write(&from.join("a.jsonl"), "old a");
        write(&from.join("same.jsonl"), "old same");
        write(&from.join("memory/old.md"), "old memory");
        write(&from.join("memory/both.md"), "old both");
        write(&to.join("same.jsonl"), "new same");
        write(&to.join("memory/both.md"), "new both");
        let report = carry_with_json(&home, &home.join(".claude.json"), old, new).expect("carry");
        assert_eq!(report.folder, FolderCarry::Merged);
        assert_eq!(
            report.clashes,
            vec![PathBuf::from("memory/both.md"), PathBuf::from("same.jsonl")]
        );
        assert_eq!(fs::read_to_string(to.join("a.jsonl")).expect("a"), "old a");
        assert_eq!(
            fs::read_to_string(to.join("same.jsonl")).expect("s"),
            "new same"
        );
        assert_eq!(
            fs::read_to_string(to.join("memory/both.md")).expect("b"),
            "new both"
        );
        assert!(to.join("memory/old.md").exists());
        // The clashes are still where they were; nothing else is.
        assert_eq!(
            fs::read_to_string(from.join("same.jsonl")).expect("s"),
            "old same"
        );
        assert!(!from.join("a.jsonl").exists() && !from.join("memory/old.md").exists());
        assert_eq!(
            report.carried(&from.join("a.jsonl")),
            Some(to.join("a.jsonl"))
        );
        assert_eq!(report.carried(&from.join("same.jsonl")), None);
    }

    #[test]
    fn the_claude_json_entry_is_copied_once_and_the_rest_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("claude");
        let json = home.join(".claude.json");
        write(
            &json,
            r#"{"numStartups": 7, "oauthAccount": {"x": [1, 2]},
               "projects": {"/old/s": {"hasTrustDialogAccepted": true, "allowedTools": ["Bash"]},
                            "/other": {"hasTrustDialogAccepted": false}}}"#,
        );
        let (old, new) = (Path::new("/old/s"), Path::new("/new/s"));
        let report = carry_with_json(&home, &json, old, new).expect("carry");
        assert_eq!(report.folder, FolderCarry::Absent);
        assert_eq!(report.entry, EntryCarry::Copied);
        let doc: Value =
            serde_json::from_str(&fs::read_to_string(&json).expect("read")).expect("json");
        assert_eq!(doc["projects"]["/new/s"], doc["projects"]["/old/s"]);
        assert_eq!(doc["projects"]["/new/s"]["allowedTools"][0], "Bash");
        assert_eq!(doc["projects"]["/other"]["hasTrustDialogAccepted"], false);
        assert_eq!(doc["numStartups"], 7);
        assert_eq!(doc["oauthAccount"]["x"][1], 2);
        // A second run finds the new entry and leaves it.
        let again = carry_with_json(&home, &json, old, new).expect("again");
        assert_eq!(again.entry, EntryCarry::Kept);
        assert!(!json.with_extension("json.dovetail-tmp").exists());
    }

    #[test]
    fn memory_is_copied_into_an_empty_folder_and_the_old_one_stays() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("claude");
        let (old, new) = (Path::new("/data/p/home"), Path::new("/work/p"));
        let src = memory_folder(&home, old);
        write(&src.join("MEMORY.md"), "- [a](a.md)");
        write(&src.join("a.md"), "a");
        fs::create_dir_all(memory_folder(&home, new)).unwrap();

        let report = copy_memory(&home, old, new).unwrap();

        assert_eq!(
            report.copied,
            [PathBuf::from("MEMORY.md"), PathBuf::from("a.md")]
        );
        assert!(report.clashes.is_empty());
        let dst = memory_folder(&home, new);
        assert_eq!(fs::read_to_string(dst.join("a.md")).unwrap(), "a");
        assert_eq!(fs::read_to_string(src.join("a.md")).unwrap(), "a");
        assert_eq!(count_files(&claude_project_folder(&home, old)), 2);
    }

    #[test]
    fn a_memory_file_the_new_folder_has_is_kept_and_listed() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("claude");
        let (old, new) = (Path::new("/data/p/home"), Path::new("/work/p"));
        write(&memory_folder(&home, old).join("MEMORY.md"), "old index");
        write(&memory_folder(&home, old).join("b.md"), "b");
        write(&memory_folder(&home, new).join("MEMORY.md"), "new index");

        let report = copy_memory(&home, old, new).unwrap();

        assert_eq!(report.copied, [PathBuf::from("b.md")]);
        assert_eq!(report.clashes, [PathBuf::from("MEMORY.md")]);
        let dst = memory_folder(&home, new);
        assert_eq!(
            fs::read_to_string(dst.join("MEMORY.md")).unwrap(),
            "new index"
        );
        // No memory at all: nothing to do, nothing created.
        let none = copy_memory(&home, Path::new("/nowhere"), Path::new("/else")).unwrap();
        assert!(none.copied.is_empty() && !none.to.exists());
    }

    #[test]
    fn nothing_there_is_a_no_op() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("claude");
        let report = carry_claude_state(&home, Path::new("/a"), Path::new("/b")).expect("carry");
        assert_eq!(report.folder, FolderCarry::Absent);
        assert_eq!(report.entry, EntryCarry::Absent);
        assert!(!home.exists());
    }

    #[test]
    fn rebasing_stops_at_component_boundaries() {
        let (old, new) = (Path::new("/a/b"), Path::new("/x"));
        assert_eq!(
            rebase(Path::new("/a/b"), old, new),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            rebase(Path::new("/a/b/c"), old, new),
            Some(PathBuf::from("/x/c"))
        );
        assert_eq!(rebase(Path::new("/a/bc"), old, new), None);
        assert_eq!(rebase(Path::new("/a"), old, new), None);
    }

    fn state_db(dir: &Path) -> Connection {
        let paths = crate::paths::Paths {
            data: dir.join("data"),
            config: dir.join("config"),
            state: dir.join("state"),
            runtime: dir.join("run"),
        };
        // Migrated by the real code, so the test sees the real schema.
        drop(crate::db::Db::open(&paths, Some("p")).expect("db"));
        Connection::open(paths.state_db("p")).expect("open")
    }

    #[test]
    fn stored_paths_are_rewritten_only_under_the_prefix() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = state_db(dir.path());
        let insert = |conn: &Connection, id: &str, wt: &str, transcript: Option<&str>| {
            conn.execute(
                "INSERT INTO agents (id, kind, name, worktree_path, transcript_path, status, \
                 permission_mode, cost_usd, created_ms, last_activity_ms) \
                 VALUES (?1, 'slice', ?1, ?2, ?3, 'idle', 'auto', 0, 0, 0)",
                params![id, wt, transcript],
            )
            .expect("insert");
        };
        let home = dir.path().join("claude");
        let from = claude_project_folder(&home, Path::new("/a/b/s"));
        let to = claude_project_folder(&home, Path::new("/r/.worktrees/s"));
        let carried = CarryReport {
            from: from.clone(),
            to: to.clone(),
            folder: FolderCarry::Merged,
            moved: vec![PathBuf::from("t1.jsonl")],
            clashes: vec![PathBuf::from("t2.jsonl")],
            entry: EntryCarry::Absent,
        };
        let t1 = from.join("t1.jsonl").to_string_lossy().into_owned();
        let t2 = from.join("t2.jsonl").to_string_lossy().into_owned();
        insert(&conn, "s", "/a/b/s", Some(&t1));
        insert(&conn, "clash", "/a/b/c", Some(&t2));
        insert(&conn, "near", "/a/bc/s", None);
        conn.execute(
            "INSERT INTO kept_worktrees (path, kept_ms) VALUES ('/a/b/k', 5), ('/a/bk', 6)",
            [],
        )
        .expect("kept");
        let done = rewrite_agent_paths(
            &mut conn,
            Path::new("/a/b"),
            Path::new("/r/.worktrees"),
            &[carried],
        )
        .expect("rewrite");
        assert_eq!(
            done,
            Rewritten {
                worktrees: 2,
                transcripts: 1,
                kept: 1
            }
        );
        let get = |id: &str| -> (String, Option<String>) {
            conn.query_row(
                "SELECT worktree_path, transcript_path FROM agents WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("row")
        };
        let t1_new = to.join("t1.jsonl").to_string_lossy().into_owned();
        assert_eq!(get("s"), ("/r/.worktrees/s".into(), Some(t1_new)));
        assert_eq!(get("clash"), ("/r/.worktrees/c".into(), Some(t2)));
        assert_eq!(get("near"), ("/a/bc/s".into(), None));
        let mut kept: Vec<String> = conn
            .prepare("SELECT path FROM kept_worktrees ORDER BY path")
            .expect("prepare")
            .query_map([], |r| r.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        kept.sort();
        assert_eq!(kept, vec!["/a/bk".to_owned(), "/r/.worktrees/k".to_owned()]);
    }
}
