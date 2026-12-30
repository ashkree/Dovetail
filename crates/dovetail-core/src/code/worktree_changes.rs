//! A worker's changes since its branch began ([`WorktreeCommand::LoadChanges`]).
//!
//! Read-only for the worktree. Untracked files take part in git's own diff (and its rename
//! detection) by being marked intent-to-add in a throwaway copy of the index, kept in
//! Dovetail's runtime folder. Nothing from the repo's config is run for the diff: no external
//! diff, textconv, hook or file system monitor.
//!
//! [`WorktreeCommand::LoadChanges`]: dovetail_api::code::worktree::WorktreeCommand::LoadChanges

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use dovetail_api::agents::agent::AgentId;
use dovetail_api::code::worktree::{
    ChangeKind, ChangesError, DiffLine, FileChange, FileContent, Hunk, LineKind, MAX_CHANGED_FILES,
    MAX_FILE_BYTES, MAX_FILE_LINES, MAX_LINE_BYTES, MAX_TOTAL_BYTES, MAX_TOTAL_LINES, WorktreeDiff,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader};

use crate::engine::{Core, Input};
use crate::worktree;
use crate::worktree_info::{Context, GIT_TIMEOUT, InfoError, Refresh, Target, run_bytes};

impl Core {
    /// Reads `agent`'s changes in the background; they arrive as [`Input::ChangesLoaded`].
    pub(crate) fn load_changes(&mut self, agent: AgentId) {
        let asker = self.screens.asker;
        let found = self.agents.rows.get(&agent).and_then(|r| {
            let wt = r.agent.worktree.as_ref()?;
            let repo = self.repo_of(&agent)?;
            let target = Target {
                agent: agent.clone(),
                name: r.agent.name.clone(),
                key: self.worktree_key(&r.agent),
                path: wt.path.clone(),
                branch: wt.branch.clone(),
            };
            Some((repo.path, target))
        });
        let paths = self.paths.clone();
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let changes = match found {
                None => Err(ChangesError::NoWorktree),
                Some((repo, target)) => {
                    let context = Context {
                        paths,
                        repo,
                        gh: PathBuf::new(),
                        ssh_command: None,
                    };
                    context.diff(&target).await.map_err(|e| {
                        tracing::warn!("changes of {}: {e}", target.name);
                        match e {
                            InfoError::NoWorktree(_) => ChangesError::NoWorktree,
                            e => ChangesError::Failed {
                                reason: e.to_string(),
                            },
                        }
                    })
                }
            };
            let _ = inputs.send(Input::ChangesLoaded {
                asker,
                agent,
                changes,
            });
        });
    }
}

/// Settings every git command here runs with, over the repo's and the user's.
const SAFE: [&str; 8] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "diff.suppressBlankEmpty=false",
    "-c",
    // So that git does not load a huge file to compare it.
    "core.bigFileThreshold=1m",
];

/// The options of both diffs: their files must come out alike and in the same order.
const DIFF: [&str; 7] = [
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--submodule=short",
    "--find-renames",
];

/// A file in the throwaway folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // It may never have been written.
        let _ = std::fs::remove_file(&self.0);
    }
}

fn io_error(source: std::io::Error) -> InfoError {
    InfoError::Io {
        program: "git".to_owned(),
        source,
    }
}

/// `git <SAFE> <args>` in `dir`, with the index at `index` if given.
async fn git(dir: &Path, index: Option<&Path>, args: &[&OsStr]) -> Result<Vec<u8>, InfoError> {
    let all: Vec<&OsStr> = SAFE
        .iter()
        .map(OsStr::new)
        .chain(args.iter().copied())
        .collect();
    run_bytes(dir, Path::new("git"), &all, &env(index), GIT_TIMEOUT)
        .await
        .map_err(|e| match e {
            // The message is for the user: without our own settings in it.
            InfoError::Failed {
                program, stderr, ..
            } => InfoError::Failed {
                program,
                args: args
                    .first()
                    .map_or_else(String::new, |a| a.to_string_lossy().into_owned()),
                // `merge-base` says nothing when there is none.
                stderr: if stderr.is_empty() {
                    "nothing found".to_owned()
                } else {
                    stderr
                },
            },
            e => e,
        })
}

fn env(index: Option<&Path>) -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("GIT_OPTIONAL_LOCKS", "0".to_owned()),
        ("GIT_LITERAL_PATHSPECS", "1".to_owned()),
    ];
    if let Some(index) = index {
        // Dovetail's own folder, so the path is its own too.
        env.push(("GIT_INDEX_FILE", index.to_string_lossy().into_owned()));
    }
    env
}

fn words<'a>(args: &[&'a str]) -> Vec<&'a OsStr> {
    args.iter().map(|a| OsStr::new(*a)).collect()
}

/// One line of output without its newline.
fn text(out: &[u8]) -> String {
    String::from_utf8_lossy(out.strip_suffix(b"\n").unwrap_or(out)).into_owned()
}

impl Context {
    /// What `target`'s worktree holds that the merge base with the base branch does not.
    pub(crate) async fn diff(&self, target: &Target) -> Result<WorktreeDiff, InfoError> {
        let dir = target.path.as_path();
        // Checked first, as for the worktree view: git cannot start in a missing folder.
        if !dir.join(".git").exists() {
            return Err(InfoError::NoWorktree(target.path.clone()));
        }
        let base = self.base(Refresh::Local).await;
        let head = text(&git(dir, None, &words(&["rev-parse", "--verify", "HEAD"])).await?);
        // In the main checkout, where a detached base's `HEAD` means its own.
        let args = words(&["merge-base", &base.name, &head]);
        let from = text(&git(&self.repo, None, &args).await?);

        let index = self.copy_index(dir).await?;
        self.add_untracked(target, &index.0).await?;

        let mut args = words(&DIFF);
        args.extend(words(&["--raw", "--numstat", "-z", &from, "--"]));
        let listed = parse_files(&git(dir, Some(&index.0), &args).await?)?;
        let added = listed.iter().map(|f| f.added.unwrap_or(0)).sum();
        let removed = listed.iter().map(|f| f.removed.unwrap_or(0)).sum();
        let files_omitted = listed.len().saturating_sub(MAX_CHANGED_FILES) as u32;

        let mut files: Vec<FileChange> = Vec::new();
        // How many sections of the patch each listed file has.
        let mut sections = Vec::new();
        for file in listed.into_iter().take(MAX_CHANGED_FILES) {
            let content = match file.added {
                Some(_) => FileContent::Omitted,
                None => {
                    let on_disk = dir.join(OsStr::from_bytes(&file.path));
                    match std::fs::symlink_metadata(on_disk) {
                        Ok(m) if m.len() >= MAX_FILE_BYTES => FileContent::TooLarge,
                        _ => FileContent::Binary,
                    }
                }
            };
            // A change of type is a removal and an addition.
            sections.push(if file.kind == ChangeKind::TypeChanged {
                2
            } else {
                1
            });
            files.push(FileChange {
                path: String::from_utf8_lossy(&file.path).into_owned(),
                old_path: file
                    .old_path
                    .map(|p| String::from_utf8_lossy(&p).into_owned()),
                kind: file.kind,
                added: file.added.unwrap_or(0),
                removed: file.removed.unwrap_or(0),
                content,
            });
        }

        if !files.is_empty() {
            tokio::time::timeout(
                GIT_TIMEOUT,
                patch(dir, &index.0, &from, &mut files, &sections),
            )
            .await
            .map_err(|_| InfoError::Timeout {
                program: "git".to_owned(),
                timeout: GIT_TIMEOUT,
            })??;
        }
        Ok(WorktreeDiff {
            base: base.name,
            files,
            files_omitted,
            added,
            removed,
        })
    }

    /// A copy of the worktree's index in Dovetail's runtime folder.
    async fn copy_index(&self, dir: &Path) -> Result<Scratch, InfoError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let args = words(&["rev-parse", "--git-path", "index"]);
        let index = dir.join(text(&git(dir, None, &args).await?));
        let folder = self.paths.runtime.clone();
        let name = format!(
            "changes-{}-{}.index",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let copy = Scratch(folder.join(name));
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&folder)?;
            // The time goes with it: git trusts a file's entry only if the file is older than
            // the index, and a newer copy would hide a change made just after it was written.
            let written = std::fs::metadata(&index)?.modified()?;
            std::fs::copy(&index, &copy.0)?;
            std::fs::File::options()
                .write(true)
                .open(&copy.0)?
                .set_modified(written)?;
            Ok(copy)
        })
        .await
        .map_err(|e| io_error(std::io::Error::other(e)))?
        .map_err(io_error)
    }

    /// Marks the untracked, not ignored files intent-to-add in the index at `index`.
    async fn add_untracked(&self, target: &Target, index: &Path) -> Result<(), InfoError> {
        let args = words(&["ls-files", "--others", "--exclude-standard", "-z"]);
        let out = git(&target.path, Some(index), &args).await?;
        let ours = worktree::our_links(&self.paths, &target.key, &target.name);
        let mut wanted = Vec::new();
        for path in out.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            // A trailing slash is another repo inside this one, not a file of it.
            let link = ours.iter().any(|l| l.as_os_str().as_bytes() == path);
            if !path.ends_with(b"/") && !link {
                wanted.extend_from_slice(path);
                wanted.push(0);
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let list = Scratch(index.with_extension("paths"));
        std::fs::write(&list.0, wanted).map_err(io_error)?;
        let mut from = std::ffi::OsString::from("--pathspec-from-file=");
        from.push(&list.0);
        let mut args = words(&["add", "--intent-to-add", "--pathspec-file-nul"]);
        args.push(&from);
        git(&target.path, Some(index), &args).await?;
        Ok(())
    }
}

/// One file as `git diff --raw --numstat -z` names it.
struct Listed {
    path: Vec<u8>,
    old_path: Option<Vec<u8>>,
    kind: ChangeKind,
    /// `None` for a file git counts no lines in.
    added: Option<u32>,
    removed: Option<u32>,
}

/// Parses the output: all the raw entries, then their counts in the same order.
fn parse_files(out: &[u8]) -> Result<Vec<Listed>, InfoError> {
    let bad = || InfoError::Parse {
        what: "git diff file list",
        output: String::from_utf8_lossy(out).chars().take(200).collect(),
    };
    let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty()).peekable();
    let mut files = Vec::new();
    while let Some(head) = fields.next_if(|f| f.starts_with(b":")) {
        let status = head.rsplit(|b| *b == b' ').next().ok_or_else(bad)?;
        let first = fields.next().ok_or_else(bad)?.to_vec();
        let (kind, path, old_path) = match status.first() {
            Some(b'A') => (ChangeKind::Added, first, None),
            Some(b'M') => (ChangeKind::Modified, first, None),
            Some(b'D') => (ChangeKind::Deleted, first, None),
            Some(b'T') => (ChangeKind::TypeChanged, first, None),
            Some(b'R') => {
                let new = fields.next().ok_or_else(bad)?.to_vec();
                (ChangeKind::Renamed, new, Some(first))
            }
            // Nothing else comes out of a diff of a commit with a folder.
            _ => return Err(bad()),
        };
        files.push(Listed {
            path,
            old_path,
            kind,
            added: None,
            removed: None,
        });
    }
    let mut next = 0;
    while let Some(field) = fields.next() {
        let mut parts = field.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(bad());
        };
        let path = if path.is_empty() {
            // A rename: the old path, then the new.
            fields.next().ok_or_else(bad)?;
            fields.next().ok_or_else(bad)?
        } else {
            path
        };
        match files.get_mut(next) {
            Some(file) if file.path == path => {
                let count = |n: &[u8]| std::str::from_utf8(n).ok()?.parse().ok();
                file.added = count(added);
                file.removed = count(removed);
                next += 1;
            }
            _ => return Err(bad()),
        }
    }
    if next == files.len() {
        Ok(files)
    } else {
        Err(bad())
    }
}

/// Reads the next line into `line`, without its newline and keeping at most `keep` bytes of it,
/// however long it is. `false` at the end.
async fn next_line(
    from: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    keep: usize,
) -> std::io::Result<bool> {
    line.clear();
    let mut any = false;
    loop {
        let chunk = from.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(any);
        }
        any = true;
        let end = chunk.iter().position(|b| *b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        line.extend_from_slice(&part[..part.len().min(keep.saturating_sub(line.len()))]);
        let used = end.map_or(chunk.len(), |at| at + 1);
        from.consume(used);
        if end.is_some() {
            return Ok(true);
        }
    }
}

/// `@@ -<old>[,n] +<new>[,n] @@`.
fn hunk_starts(header: &[u8]) -> Option<(u32, u32)> {
    let mut parts = std::str::from_utf8(header).ok()?.split([' ', ',']).skip(1);
    let old = parts.next()?.strip_prefix('-')?.parse().ok()?;
    let new = parts.find_map(|p| p.strip_prefix('+'))?.parse().ok()?;
    Some((old, new))
}

/// What is left of the total limits.
struct Room {
    lines: usize,
    bytes: usize,
}

impl Room {
    fn full(&self) -> bool {
        self.lines == 0 || self.bytes == 0
    }
}

/// Fills in the lines of `files` from git's patch, up to the limits. Git is stopped as soon as
/// nothing more would be kept.
async fn patch(
    dir: &Path,
    index: &Path,
    from: &str,
    files: &mut [FileChange],
    sections: &[u8],
) -> Result<(), InfoError> {
    let mut child = tokio::process::Command::new("git")
        .args(SAFE)
        .args(DIFF)
        .args(["--patch", "--unified=3", from, "--"])
        .current_dir(dir)
        .envs(env(Some(index)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(io_error)?;
    let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(io_error(std::io::Error::other("no pipe")));
    };
    let errors = tokio::spawn(async move {
        let mut said = String::new();
        // Only for the message.
        let _ = (&mut stderr).take(4096).read_to_string(&mut said).await;
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        said
    });

    let mut out = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut room = Room {
        lines: MAX_TOTAL_LINES,
        bytes: MAX_TOTAL_BYTES,
    };
    // The file being read, how many of its sections are to come, and its lines so far.
    let mut file = 0;
    let mut left = 0;
    let mut hunks: Vec<Hunk> = Vec::new();
    let (mut kept, mut cut, mut in_hunk) = (0, false, false);
    // Room for the marker, the longest line kept, and one byte to tell that there was more.
    let keep = MAX_LINE_BYTES + 2;
    while next_line(&mut out, &mut line, keep)
        .await
        .map_err(io_error)?
    {
        if line.starts_with(b"diff --git ") {
            in_hunk = false;
            if left > 0 {
                left -= 1;
                continue;
            }
            if file > 0 {
                finish(&mut files[file - 1], &mut hunks, &mut cut);
            }
            if file == files.len() || room.full() {
                return Ok(());
            }
            left = sections[file] - 1;
            file += 1;
            kept = 0;
        } else if line.starts_with(b"@@ ") {
            let Some((old_start, new_start)) = hunk_starts(&line) else {
                return Err(InfoError::Parse {
                    what: "git diff hunk",
                    output: text(&line),
                });
            };
            in_hunk = true;
            if kept >= MAX_FILE_LINES || room.full() {
                cut = true;
            } else {
                hunks.push(Hunk {
                    old_start,
                    new_start,
                    lines: Vec::new(),
                });
            }
        } else if in_hunk {
            let kind = match line.first() {
                Some(b' ') => LineKind::Context,
                Some(b'+') => LineKind::Added,
                Some(b'-') => LineKind::Removed,
                // "\ No newline at end of file".
                _ => continue,
            };
            let mut body = &line[1..];
            let long = body.len() > MAX_LINE_BYTES;
            if long {
                body = &body[..MAX_LINE_BYTES];
                // Not in the middle of a character.
                if let Err(e) = std::str::from_utf8(body)
                    && e.error_len().is_none()
                {
                    body = &body[..e.valid_up_to()];
                }
            } else {
                body = body.strip_suffix(b"\r").unwrap_or(body);
            }
            let text = String::from_utf8_lossy(body).into_owned();
            if cut || kept >= MAX_FILE_LINES || room.lines == 0 || text.len() > room.bytes {
                cut = true;
                if text.len() > room.bytes {
                    room.bytes = 0;
                }
            } else if let Some(hunk) = hunks.last_mut() {
                kept += 1;
                room.lines -= 1;
                room.bytes -= text.len();
                hunk.lines.push(DiffLine {
                    kind,
                    text,
                    cut: long,
                });
            }
        }
    }
    if file > 0 {
        finish(&mut files[file - 1], &mut hunks, &mut cut);
    }

    let status = child.wait().await.map_err(io_error)?;
    if status.success() {
        Ok(())
    } else {
        Err(InfoError::Failed {
            program: "git".to_owned(),
            args: "diff".to_owned(),
            stderr: errors.await.unwrap_or_default().trim().to_owned(),
        })
    }
}

/// Gives a file whose section has ended its lines, if it is one with lines.
fn finish(file: &mut FileChange, hunks: &mut Vec<Hunk>, cut: &mut bool) {
    hunks.retain(|h| !h.lines.is_empty());
    let hunks = std::mem::take(hunks);
    let cut = std::mem::take(cut);
    if file.content == FileContent::Omitted {
        file.content = FileContent::Lines { hunks, cut };
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::worktree_info::tests::{Scratch as Repo, commit, run_git, scratch};

    fn lines(file: &FileChange) -> Vec<(LineKind, &str)> {
        let FileContent::Lines { hunks, .. } = &file.content else {
            panic!("{} has no lines: {:?}", file.path, file.content);
        };
        let lines = hunks.iter().flat_map(|h| &h.lines);
        lines.map(|l| (l.kind, l.text.as_str())).collect()
    }

    async fn diff(s: &Repo) -> WorktreeDiff {
        s.ctx.diff(&s.target).await.expect("diff")
    }

    fn file<'a>(diff: &'a WorktreeDiff, path: &str) -> &'a FileChange {
        let found = diff.files.iter().find(|f| f.path == path);
        found.unwrap_or_else(|| panic!("no {path} in {:?}", diff.files))
    }

    #[tokio::test]
    async fn everything_since_the_branch_began_shows_and_the_worktree_stays_as_it_was() {
        let s = scratch();
        let wt = &s.target.path;
        // The base moves on: that is not the worker's change.
        commit(&s.ctx.repo, "theirs.txt");
        commit(wt, "committed.txt");
        run_git(wt, &["mv", "a.txt", "moved.txt"]);
        fs::write(wt.join(".gitignore"), ".env\nignored\n").expect("write");
        fs::write(wt.join("ignored"), "x").expect("write");
        // An untracked name that would be a pattern or an option to a careless command.
        fs::write(wt.join("-new [1]*.txt"), "fresh\n").expect("write");
        fs::write(wt.join("blob"), [0, 1, 2]).expect("write");
        std::os::unix::fs::symlink("/etc/passwd", wt.join("link")).expect("link");

        let index = s.ctx.repo.join(".git/worktrees/s/index");
        let before = (
            fs::read(&index).expect("index"),
            fs::metadata(&index)
                .expect("index")
                .modified()
                .expect("time"),
        );
        let got = diff(&s).await;
        let after = (
            fs::read(&index).expect("index"),
            fs::metadata(&index)
                .expect("index")
                .modified()
                .expect("time"),
        );
        assert!(before == after, "the index was written");
        let left = fs::read_dir(&s.ctx.paths.runtime).expect("runtime");
        assert_eq!(left.count(), 0, "a throwaway file stayed");

        let mut paths: Vec<&str> = got.files.iter().map(|f| f.path.as_str()).collect();
        paths.sort_unstable();
        let expected = [
            "-new [1]*.txt",
            ".gitignore",
            "blob",
            "committed.txt",
            "link",
            "moved.txt",
        ];
        assert_eq!(paths, expected);
        assert_eq!(got.base, "main");
        let new = file(&got, "-new [1]*.txt");
        assert_eq!((new.kind, new.added), (ChangeKind::Added, 1));
        assert_eq!(lines(new), [(LineKind::Added, "fresh")]);
        assert_eq!(
            lines(file(&got, "committed.txt")),
            [(LineKind::Added, "committed.txt")]
        );
        assert_eq!(
            lines(file(&got, ".gitignore"))[1],
            (LineKind::Added, "ignored")
        );
        let moved = file(&got, "moved.txt");
        assert_eq!(moved.kind, ChangeKind::Renamed);
        assert_eq!(moved.old_path.as_deref(), Some("a.txt"));
        assert_eq!(file(&got, "blob").content, FileContent::Binary);
        // A symlink shows where it points, not what is there.
        assert_eq!(
            lines(file(&got, "link")),
            [(LineKind::Added, "/etc/passwd")]
        );
    }

    #[tokio::test]
    async fn a_huge_change_is_cut_and_says_so() {
        let s = scratch();
        let wt = &s.target.path;
        let long = "é".repeat(MAX_LINE_BYTES);
        let many = format!("{long}\n{}", "line\n".repeat(MAX_FILE_LINES));
        // Six such files are more than the total.
        for n in 0..6 {
            fs::write(wt.join(format!("f{n}")), &many).expect("write");
        }
        let huge = "x\n".repeat(MAX_FILE_BYTES as usize);
        fs::write(wt.join("g-huge"), huge).expect("write");
        for n in 0..MAX_CHANGED_FILES {
            fs::write(wt.join(format!("z{n:04}")), "").expect("write");
        }

        let got = diff(&s).await;
        assert_eq!(got.files.len(), MAX_CHANGED_FILES);
        assert_eq!(got.files_omitted, 7);
        assert_eq!(got.added as usize, 6 * (MAX_FILE_LINES + 1));
        let first = file(&got, "f0");
        let FileContent::Lines { hunks, cut: true } = &first.content else {
            panic!("not cut: {:?}", first.content);
        };
        assert_eq!(hunks[0].lines.len(), MAX_FILE_LINES);
        let line = &hunks[0].lines[0];
        assert!(line.cut && line.text.len() <= MAX_LINE_BYTES && line.text.ends_with('é'));
        let sent: usize = got
            .files
            .iter()
            .map(|f| match &f.content {
                FileContent::Lines { hunks, .. } => hunks.iter().map(|h| h.lines.len()).sum(),
                _ => 0,
            })
            .sum();
        assert_eq!(sent, MAX_TOTAL_LINES);
        assert_eq!(file(&got, "f5").content, FileContent::Omitted);
    }

    #[tokio::test]
    async fn a_missing_worktree_is_an_error() {
        let s = scratch();
        fs::remove_dir_all(&s.target.path).expect("remove");
        let error = s.ctx.diff(&s.target).await.expect_err("no worktree");
        assert!(matches!(error, InfoError::NoWorktree(_)), "{error}");
    }
}
