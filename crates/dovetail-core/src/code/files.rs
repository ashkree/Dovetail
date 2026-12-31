//! Reading one file for a screen's page ([`WorktreeCommand::LoadFile`]).
//!
//! Names come from what agents write, so they are not trusted: links and `..` are resolved
//! first, and only a regular file inside one of the project's folders is read.
//!
//! [`WorktreeCommand::LoadFile`]: dovetail_api::code::worktree::WorktreeCommand::LoadFile

use std::io::Read;
use std::path::{Path, PathBuf};

use dovetail_api::agents::agent::AgentId;
use dovetail_api::agents::agent::AgentKind;
use dovetail_api::code::worktree::{FileError, MAX_VIEWED_BYTES};

use crate::engine::{Core, Input};

impl Core {
    /// Reads `name`, as `agent` wrote it, in the background; it arrives as
    /// [`Input::FileLoaded`].
    pub(crate) fn load_file(&mut self, agent: AgentId, name: String) {
        let asker = self.screens.asker;
        let repos: Vec<PathBuf> = self
            .tracking
            .project
            .repos()
            .into_iter()
            .map(|r| r.path)
            .collect();
        // Where the agent's session works, then each repo: agents name files from either.
        let row = self.agents.rows.get(&agent);
        let cwd = row.map(|r| self.session_cwd(&r.agent));
        // An idea's chat starts elsewhere, and speaks of the project's folder.
        let folder = self.tracking.project.coordinator_folder(&self.paths);
        let folder = row
            .is_some_and(|r| r.agent.kind == AgentKind::Ideate)
            .then_some(folder);
        let starts = cwd.into_iter().chain(folder).chain(repos.iter().cloned());
        let starts: Vec<PathBuf> = starts.collect();
        let worktrees = self.agents.rows.values();
        let worktrees = worktrees.filter_map(|r| Some(r.agent.worktree.as_ref()?.path.clone()));
        let allowed: Vec<PathBuf> = repos
            .into_iter()
            .chain(worktrees)
            .chain([self.tracking.project.coordinator_folder(&self.paths)])
            .chain(self.research_root().ok())
            .chain(self.idea_files())
            .collect();
        let inputs = self.inputs.clone();
        tokio::task::spawn_blocking(move || {
            let (found, file) = read(&name, &starts, &allowed);
            let _ = inputs.send(Input::FileLoaded {
                asker,
                agent,
                path: name,
                found,
                file,
            });
        });
    }
}

/// Where `name` leads and what it says. A relative name starts at the first of `starts` that
/// has it. Only a regular file inside one of `allowed` is read.
fn read(
    name: &str,
    starts: &[PathBuf],
    allowed: &[PathBuf],
) -> (Option<PathBuf>, Result<String, FileError>) {
    let path = match name.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME") {
            Some(home) => Path::new(&home).join(rest),
            None => return (None, Err(FileError::Missing)),
        },
        None => PathBuf::from(name),
    };
    let found = if path.is_absolute() {
        path.canonicalize().ok()
    } else {
        starts
            .iter()
            .find_map(|start| start.join(&path).canonicalize().ok())
    };
    let Some(found) = found else {
        return (None, Err(FileError::Missing));
    };
    let inside = allowed
        .iter()
        .filter_map(|folder| folder.canonicalize().ok())
        .any(|folder| found.starts_with(folder));
    let file = if inside {
        text_of(&found)
    } else {
        Err(FileError::Outside)
    };
    (Some(found), file)
}

fn text_of(path: &Path) -> Result<String, FileError> {
    let failed = |e: std::io::Error| FileError::Failed {
        reason: e.to_string(),
    };
    // Looked at before it is opened: opening a pipe would wait for someone to write to it.
    let what = std::fs::metadata(path).map_err(failed)?;
    if !what.is_file() {
        return Err(FileError::NotAFile);
    }
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    // One byte more shows that there is more, whatever the size said.
    file.take(MAX_VIEWED_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_VIEWED_BYTES {
        return Err(FileError::TooLarge {
            bytes: what.len().max(bytes.len() as u64),
        });
    }
    if bytes.contains(&0) {
        return Err(FileError::NotText);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name an agent wrote must not show the user a file from outside the project.
    #[test]
    fn only_a_file_inside_the_project_is_read() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (repo, outside) = (dir.path().join("repo"), dir.path().join("outside"));
        std::fs::create_dir_all(repo.join("src")).expect("the repo");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(repo.join("src/a.rs"), "inside").expect("a file");
        let secret = outside.join("secret");
        std::fs::write(&secret, "secret").expect("a file");
        std::os::unix::fs::symlink(&secret, repo.join("link")).expect("a link");
        std::os::unix::fs::symlink(&outside, repo.join("folder")).expect("a link");
        std::fs::write(repo.join("binary"), [0, 1, 2]).expect("a file");
        let big = vec![b'a'; MAX_VIEWED_BYTES as usize + 1];
        std::fs::write(repo.join("big"), big).expect("a file");

        let ask = |name: &str| {
            let folders = [repo.clone()];
            read(name, &folders, &folders).1
        };
        assert_eq!(ask("src/a.rs").as_deref(), Ok("inside"));
        assert_eq!(ask("src/../src/a.rs").as_deref(), Ok("inside"));
        for name in [
            "link",
            "folder/secret",
            "../outside/secret",
            secret.to_str().expect("a path"),
        ] {
            assert_eq!(ask(name), Err(FileError::Outside), "{name}");
        }
        assert_eq!(ask("src"), Err(FileError::NotAFile));
        assert_eq!(ask("nothing"), Err(FileError::Missing));
        assert_eq!(ask("binary"), Err(FileError::NotText));
        assert!(matches!(ask("big"), Err(FileError::TooLarge { .. })));
    }
}
