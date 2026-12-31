//! The permission rules of an idea's session: the project's notes are open, its code is closed
//! (`docs/spikes/ideate-folder.md`).
//!
//! `dontAsk` closes whatever no rule opens. The user's own settings may open more, so the code is
//! also denied: a deny wins. A deny on a whole repo would close the notes inside it too, so there
//! everything around the notes is denied one by one.

use std::path::{Path, PathBuf};

/// Claude Code permission rules on top of the role's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    /// Runs without asking.
    pub allow: Vec<String>,
    /// Never runs, whatever allows it.
    pub deny: Vec<String>,
}

/// What an idea's session has around it.
pub(super) struct Notes<'a> {
    /// The folder of the pages, the only place it writes.
    pub(super) pages: &'a Path,
    /// Files and folders it may read wherever they are.
    pub(super) open: &'a [PathBuf],
    /// The project's folder: open too, unless it is code itself.
    pub(super) folder: &'a Path,
    /// The project's repos.
    pub(super) code: &'a [PathBuf],
    /// Where the session starts.
    pub(super) start: &'a Path,
}

pub(super) fn ideate(notes: &Notes) -> Rules {
    let mut rules = Rules::default();
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let folder = real(notes.folder);
    let is_code = notes.code.iter().any(|repo| folder.starts_with(real(repo)));
    let mut open: Vec<PathBuf> = notes.open.to_vec();
    if !is_code {
        open.push(notes.folder.to_owned());
    }
    for path in &open {
        rules.allow.extend(on("Read", path));
    }
    // An `Edit` rule holds for `Write` too.
    rules.allow.extend(on("Edit", notes.pages));

    // The notes themselves, not the project's folder: that one may hold the repos.
    let keep: Vec<PathBuf> = notes.open.iter().map(|p| real(p)).collect();
    for repo in notes.code {
        deny_around("Read", repo, &keep, &mut rules.deny);
    }
    let pages = [real(notes.pages)];
    deny_around("Edit", notes.folder, &pages, &mut rules.deny);
    for path in notes.open.iter().filter(|p| real(p) != pages[0]) {
        deny_around("Edit", path, &pages, &mut rules.deny);
    }
    rules.deny.extend(on("Edit", notes.start));
    rules
}

/// The coordinator keeps the page on the product, which may be outside its folder.
pub(super) fn keeps_product(page: &Path) -> Rules {
    Rules {
        allow: ["Read", "Edit"].iter().flat_map(|t| on(t, page)).collect(),
        deny: Vec::new(),
    }
}

/// Denies `tool` on `path` except for what is in `keep` (real paths).
fn deny_around(tool: &str, path: &Path, keep: &[PathBuf], deny: &mut Vec<String>) {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    if keep.iter().any(|k| real.starts_with(k)) {
        return;
    }
    if !keep.iter().any(|k| k.starts_with(&real)) {
        return deny.extend(on(tool, path));
    }
    match std::fs::read_dir(path) {
        Ok(entries) => {
            for entry in entries.flatten() {
                deny_around(tool, &entry.path(), keep, deny);
            }
        }
        // Closed as a whole then: the notes in it cannot be read either.
        Err(e) => {
            tracing::warn!("listing {}: {e}", path.display());
            deny.extend(on(tool, path));
        }
    }
}

/// The rules for `tool` on a file, or on a folder with all in it: as written, and by its real path
/// when a link leads there. `//` starts an absolute path.
fn on(tool: &str, path: &Path) -> Vec<String> {
    let mut paths = vec![path.to_owned()];
    if let Ok(real) = path.canonicalize()
        && real != path
    {
        paths.push(real);
    }
    let rule = |p: &PathBuf| {
        let text = p.to_string_lossy();
        // What is not there yet may become either.
        let file = p.is_file() || (!p.exists() && p.extension().is_some());
        let all = if file { "" } else { "/**" };
        format!("{tool}(/{}{all})", text.trim_end_matches('/'))
    };
    paths.iter().map(rule).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        for folder in [
            "company/shop/src",
            "company/shop/.dovetail/ideas",
            "company/shop/.dovetail/research",
            "company/.dovetail/ideas",
            "start",
        ] {
            std::fs::create_dir_all(top.join(folder)).unwrap();
        }
        std::fs::write(top.join("company/shop/CLAUDE.md"), "x").unwrap();
        std::fs::write(top.join("company/plans.md"), "x").unwrap();
        (dir, top)
    }

    fn rules(top: &Path, folder: &str) -> (Rules, impl Fn(&str, &str) -> String) {
        let folder = top.join(folder);
        let notes = folder.join(".dovetail");
        let open = ["ideas", "product.md", "research"].map(|n| notes.join(n));
        let rules = ideate(&Notes {
            pages: &open[0],
            open: &open,
            folder: &folder,
            code: &[top.join("company/shop")],
            start: &top.join("start"),
        });
        let top = top.to_owned();
        (rules, move |tool: &str, path: &str| {
            format!("{tool}(/{}/{path})", top.display())
        })
    }

    #[test]
    fn a_project_folder_that_is_the_repo_opens_only_its_notes() {
        let (_dir, top) = world();
        let (rules, rule) = rules(&top, "company/shop");
        assert!(
            rules
                .allow
                .contains(&rule("Read", "company/shop/.dovetail/research/**"))
        );
        assert!(
            rules
                .allow
                .contains(&rule("Read", "company/shop/.dovetail/product.md"))
        );
        assert!(
            rules
                .allow
                .contains(&rule("Edit", "company/shop/.dovetail/ideas/**"))
        );
        assert!(!rules.allow.contains(&rule("Read", "company/shop/**")));
        assert!(rules.deny.contains(&rule("Read", "company/shop/src/**")));
        assert!(rules.deny.contains(&rule("Read", "company/shop/CLAUDE.md")));
        assert!(
            rules
                .deny
                .contains(&rule("Edit", "company/shop/.dovetail/research/**"))
        );
        assert!(!rules.deny.iter().any(|r| r.contains(".dovetail/ideas")));
        assert!(
            !rules
                .deny
                .contains(&rule("Read", "company/shop/.dovetail/**"))
        );
    }

    #[test]
    fn a_folder_with_repos_in_it_is_open_around_them() {
        let (_dir, top) = world();
        let (rules, rule) = rules(&top, "company");
        assert!(rules.allow.contains(&rule("Read", "company/**")));
        assert!(rules.deny.contains(&rule("Read", "company/shop/**")));
        assert!(rules.deny.contains(&rule("Edit", "company/plans.md")));
        assert!(rules.deny.contains(&rule("Edit", "start/**")));
        assert!(
            !rules
                .deny
                .iter()
                .any(|r| r.contains("company/.dovetail/ideas"))
        );
    }
}
