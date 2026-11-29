//! Repo fingerprints (ADR 0033): the root commits and remotes that identify a repo wherever it
//! lives on disk, so a moved folder can be recognised (project move, M3).

use std::path::{Path, PathBuf};
use std::process::Command;

/// What identifies a repo apart from its path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fingerprint {
    /// Full hashes of the parentless commits, sorted and unique. Empty for an empty repo.
    pub root_commits: Vec<String>,
    /// Normalised fetch URLs ([`normalize_remote`]), sorted and unique.
    pub remotes: Vec<String>,
}

/// Why a fingerprint could not be read.
#[derive(Debug, thiserror::Error)]
pub enum FingerprintError {
    /// `git` could not be run.
    #[error("running git: {0}")]
    Git(#[from] std::io::Error),
    /// `git` failed in the folder (not a repo, or unreadable).
    #[error("git {args} failed in {path}: {stderr}")]
    Failed {
        /// The arguments.
        args: String,
        /// The folder.
        path: PathBuf,
        /// Git's message.
        stderr: String,
    },
}

fn git(repo: &Path, args: &[&str]) -> Result<String, FingerprintError> {
    let output = Command::new("git").args(args).current_dir(repo).output()?;
    if !output.status.success() {
        return Err(FingerprintError::Failed {
            args: args.join(" "),
            path: repo.to_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Reads the fingerprint of the git repo at `repo`. An empty repo (no commits) has no root
/// commits; that is not an error.
pub fn fingerprint(repo: &Path) -> Result<Fingerprint, FingerprintError> {
    let mut root_commits: Vec<String> = git(repo, &["rev-list", "--max-parents=0", "--all"])?
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    root_commits.sort();
    root_commits.dedup();
    let mut remotes: Vec<String> = git(repo, &["remote", "-v"])?
        .lines()
        .filter_map(|line| {
            let rest = line.strip_suffix("(fetch)")?;
            let url = rest.split_whitespace().nth(1)?;
            Some(normalize_remote(url))
        })
        .collect();
    remotes.sort();
    remotes.dedup();
    Ok(Fingerprint {
        root_commits,
        remotes,
    })
}

/// A remote URL in one form for every way of writing it: `host/owner/name`, host lower-cased,
/// without scheme, user, port, a trailing `/` or `.git`. A local path stays a path (canonical
/// when it exists).
pub fn normalize_remote(url: &str) -> String {
    let url = url.trim();
    if let Some(path) = url.strip_prefix("file://") {
        return local(path);
    }
    if url.starts_with('/') || url.starts_with('.') || url.starts_with('~') {
        return local(url);
    }
    let rest = if let Some((_, rest)) = url.split_once("://") {
        rest.to_owned()
    } else if let Some((host, path)) = url.split_once(':') {
        // scp-like `git@host:owner/name`.
        format!("{host}/{}", path.trim_start_matches('/'))
    } else {
        url.to_owned()
    };
    let (authority, path) = rest.split_once('/').unwrap_or((&rest, ""));
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host).to_lowercase();
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if path.is_empty() {
        host
    } else {
        format!("{host}/{path}")
    }
}

fn local(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    let trimmed = if trimmed.is_empty() { "/" } else { trimmed };
    std::fs::canonicalize(trimmed)
        .map_or_else(|_| trimmed.to_owned(), |p| p.to_string_lossy().into_owned())
}

impl Fingerprint {
    /// Whether `other` is the same repo: a shared root commit; or, when either side has no root
    /// commits (an empty repo), a shared remote.
    pub fn matches(&self, other: &Fingerprint) -> bool {
        if self.root_commits.is_empty() || other.root_commits.is_empty() {
            return self.remotes.iter().any(|r| other.remotes.contains(r));
        }
        self.root_commits
            .iter()
            .any(|c| other.root_commits.contains(c))
    }

    /// The `root_commits` column value.
    pub(crate) fn roots_column(&self) -> String {
        self.root_commits.join(" ")
    }

    /// The `remotes` column value.
    pub(crate) fn remotes_column(&self) -> String {
        self.remotes.join("\n")
    }

    /// From the two columns; `None` when neither was ever captured.
    pub(crate) fn from_columns(
        roots: Option<String>,
        remotes: Option<String>,
    ) -> Option<Fingerprint> {
        if roots.is_none() && remotes.is_none() {
            return None;
        }
        let split =
            |s: Option<String>, sep: fn(&str) -> Vec<String>| s.map_or_else(Vec::new, |s| sep(&s));
        Some(Fingerprint {
            root_commits: split(roots, |s| s.split_whitespace().map(str::to_owned).collect()),
            remotes: split(remotes, |s| {
                s.lines()
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
        })
    }
}

/// Re-reads the fingerprint of every repo of `project` whose path is a live git repo and saves
/// it. Failures are logged, never returned: a stale fingerprint is harmless. Runs git, so call it
/// off the core loop (project open, before the core starts).
pub fn refresh(db: &crate::storage::Db, project: &crate::projects::Project) {
    for repo in &project.repos {
        match fingerprint(&repo.path) {
            Ok(fp) => {
                if let Err(e) = db.set_repo_fingerprint(repo.id, fp).wait() {
                    tracing::warn!("saving the fingerprint of {}: {e}", repo.path.display());
                }
            }
            Err(e) => tracing::warn!("fingerprint of {}: {e}", repo.path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(roots: &[&str], remotes: &[&str]) -> Fingerprint {
        Fingerprint {
            root_commits: roots.iter().map(|s| (*s).into()).collect(),
            remotes: remotes.iter().map(|s| (*s).into()).collect(),
        }
    }

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn remote_forms_normalise_to_one() {
        for url in [
            "git@GitHub.com:owner/name.git",
            "git@github.com:owner/name",
            "ssh://git@github.com/owner/name.git",
            "ssh://git@GITHUB.com:22/owner/name",
            "https://github.com/owner/name",
            "https://github.com/owner/name.git",
            "https://github.com/owner/name/",
            "https://user:pw@github.com/owner/name.git/",
        ] {
            assert_eq!(normalize_remote(url), "github.com/owner/name", "{url}");
        }
        // The path keeps its case.
        assert_eq!(normalize_remote("git@h.io:Me/Repo.git"), "h.io/Me/Repo");
    }

    #[test]
    fn local_remotes_stay_paths() {
        let dir = tempfile::tempdir().unwrap();
        let canon = dir.path().canonicalize().unwrap();
        let want = canon.to_string_lossy().into_owned();
        assert_eq!(
            normalize_remote(&format!("{}/", dir.path().display())),
            want
        );
        assert_eq!(
            normalize_remote(&format!("file://{}", dir.path().display())),
            want
        );
        assert_eq!(normalize_remote("/no/such/place/"), "/no/such/place");
    }

    #[test]
    fn matching_uses_roots_then_remotes() {
        assert!(fp(&["a", "b"], &[]).matches(&fp(&["b", "c"], &[])));
        assert!(!fp(&["a"], &["h/x"]).matches(&fp(&["b"], &["h/x"])));
        // An empty repo falls back to remotes, on either side.
        assert!(fp(&[], &["h/x"]).matches(&fp(&["b"], &["h/x"])));
        assert!(fp(&["b"], &["h/x"]).matches(&fp(&[], &["h/x"])));
        assert!(!fp(&[], &["h/x"]).matches(&fp(&[], &["h/y"])));
        assert!(!fp(&[], &[]).matches(&fp(&[], &[])));
    }

    #[test]
    fn columns_round_trip() {
        let f = fp(&["a1", "b2"], &["h/x", "h/y"]);
        let back = Fingerprint::from_columns(Some(f.roots_column()), Some(f.remotes_column()));
        assert_eq!(back, Some(f));
        assert_eq!(
            Fingerprint::from_columns(Some(String::new()), Some(String::new())),
            Some(Fingerprint::default())
        );
        assert_eq!(Fingerprint::from_columns(None, None), None);
    }

    #[test]
    fn reads_roots_and_remotes_and_clones_share_roots() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("a");
        std::fs::create_dir(&repo).unwrap();
        run(&repo, &["init", "-q", "-b", "main"]);
        // Empty repo: no roots, no error.
        assert_eq!(fingerprint(&repo).unwrap(), Fingerprint::default());
        std::fs::write(repo.join("f"), "x").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-qm", "one"]);
        run(
            &repo,
            &["remote", "add", "origin", "git@GitHub.com:me/a.git"],
        );
        run(
            &repo,
            &["remote", "add", "mirror", "https://github.com/me/a"],
        );
        let got = fingerprint(&repo).unwrap();
        assert_eq!(got.root_commits.len(), 1);
        assert_eq!(got.root_commits[0].len(), 40);
        assert_eq!(got.remotes, ["github.com/me/a"]);

        let clone = dir.path().join("b");
        run(
            dir.path(),
            &[
                "clone",
                "-q",
                repo.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        let cloned = fingerprint(&clone).unwrap();
        assert_eq!(cloned.root_commits, got.root_commits);
        assert!(got.matches(&cloned));
    }

    #[test]
    fn a_folder_that_is_not_a_repo_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(fingerprint(dir.path()).is_err());
    }
}
