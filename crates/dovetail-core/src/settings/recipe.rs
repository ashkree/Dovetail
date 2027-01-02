//! Per-project worktree recipe (Decision 12b), read from `~/.config/dovetail/projects/<id>.toml`.
//!
//! ```toml
//! name = "dovetail"
//! profile = "maveron"       # Claude account, from config.toml [profiles] (ADR 0009)
//! research_dir = "docs/research"  # opt-in: research files in the repo (ADR 0015)
//! [worktree]
//! symlink = []              # paths relative to the repo root; symlinked, never copied (12c)
//! setup = ["cargo fetch"]   # run in order in the new worktree; each must be safe to re-run (B5)
//! [env]                     # set for the setup commands and for the slice's session
//! preview = "npm run dev -- --port {port}"  # the slice's web preview (ADR 0026)
//! try = "scripts/dev.sh"    # opens finished work for the user to try (ADR 0040)
//! [checks]
//! heavy = ["npm run typecheck"]  # checks that take turns on the machine (ADR 0040)
//! [repos.web]               # overrides for one repo of the project (ADR 0021)
//! setup = ["npm ci"]        # replaces [worktree] setup for that repo's slices
//! heavy = []                # replaces [checks] heavy for that repo
//! [repos.web.env]           # merged over [env]; its keys win
//! ```
//!
//! `[env]` values may use two placeholders: `{worktree}`, the slice's worktree (or, in a folder
//! without git, the shared project folder), and `{worktree_hash}`, eight hex digits from that
//! path, for short per-worktree paths such as a socket directory under `/tmp`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// A project's worktree recipe. Every section is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Display name.
    #[serde(default)]
    pub name: Option<String>,
    /// The Claude profile every session of the project runs under; `None` for the default.
    #[serde(default)]
    pub profile: Option<String>,
    /// Where research files go (ADR 0015 point 7): relative to the repo root, or absolute.
    /// `None`: Dovetail's data folder. An explicit opt-in to write into the repo; Dovetail
    /// writes only under this folder.
    #[serde(default)]
    pub research_dir: Option<PathBuf>,
    /// The command that serves a worker's web preview (ADR 0026); `{port}` becomes a free port on
    /// 127.0.0.1. Run in the slice's worktree when the viewer first opens on the slice.
    #[serde(default)]
    pub preview: Option<String>,
    /// The command that opens finished work for the user to try (ADR 0040), run in the code copy.
    /// `{worktree}` and `{worktree_hash}` are filled in as in `[env]`.
    #[serde(default, rename = "try")]
    pub try_it: Option<String>,
    /// How slice worktrees are prepared.
    #[serde(default)]
    pub worktree: WorktreeRecipe,
    /// The project's checks.
    #[serde(default)]
    pub checks: Checks,
    /// Environment for setup commands and the slice session.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// MCP servers (from `config.toml` `[mcp.<name>]`) enabled for this project.
    #[serde(default)]
    pub mcps: Vec<String>,
    /// MCP servers (from `default_mcps` or project `mcps`) disabled for this project.
    #[serde(default)]
    pub disable_mcps: Vec<String>,
    /// Skills (from `<config>/skills/<name>`) enabled for this project.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Skills (from `default_skills` or project `skills`) disabled for this project.
    #[serde(default)]
    pub disable_skills: Vec<String>,
    /// Per-repo overrides, by repo name (ADR 0021 point 6).
    #[serde(default)]
    pub repos: BTreeMap<String, RepoRecipe>,
}

/// A `[repos.<name>]` table: what differs for one repo's slices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoRecipe {
    /// Replaces `[worktree] setup` when given.
    #[serde(default)]
    pub setup: Option<Vec<String>>,
    /// Replaces the top-level `preview` when given.
    #[serde(default)]
    pub preview: Option<String>,
    /// Replaces the top-level `try` when given.
    #[serde(default, rename = "try")]
    pub try_it: Option<String>,
    /// Replaces `[checks] heavy` when given.
    #[serde(default)]
    pub heavy: Option<Vec<String>>,
    /// Merged over `[env]`; these keys win.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Extra MCP servers enabled for this repo's slices.
    #[serde(default)]
    pub mcps: Vec<String>,
    /// MCP servers disabled for this repo's slices.
    #[serde(default)]
    pub disable_mcps: Vec<String>,
    /// Extra skills enabled for this repo's slices.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Skills disabled for this repo's slices.
    #[serde(default)]
    pub disable_skills: Vec<String>,
}

/// The `[checks]` table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checks {
    /// Commands that need much memory or time. Workers run them as `dovetail heavy -- <command>`,
    /// one at a time on the machine.
    #[serde(default)]
    pub heavy: Vec<String>,
}

/// The `[worktree]` table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeRecipe {
    /// Paths relative to the repo root, symlinked into each new worktree.
    #[serde(default)]
    pub symlink: Vec<PathBuf>,
    /// Shell commands run in order in the new worktree.
    #[serde(default)]
    pub setup: Vec<String>,
}

/// Errors reading a recipe.
#[derive(Debug, thiserror::Error)]
pub enum RecipeError {
    /// The file exists but could not be read.
    #[error("reading {path}: {source}")]
    Io {
        /// The recipe file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The file is not a valid recipe.
    #[error("parsing {path}: {source}")]
    Parse {
        /// The recipe file.
        path: PathBuf,
        /// The cause.
        source: toml::de::Error,
    },
}

impl Recipe {
    /// The recipe as it applies to repo `name`'s slices: its `[repos.<name>]` table, if any,
    /// over the top-level keys. A repo with no table gets the recipe unchanged.
    pub fn for_repo(&self, name: &str) -> Recipe {
        let mut out = self.clone();
        if let Some(over) = self.repos.get(name) {
            if let Some(setup) = &over.setup {
                out.worktree.setup = setup.clone();
            }
            if let Some(preview) = &over.preview {
                out.preview = Some(preview.clone());
            }
            if let Some(try_it) = &over.try_it {
                out.try_it = Some(try_it.clone());
            }
            if let Some(heavy) = &over.heavy {
                out.checks.heavy = heavy.clone();
            }
            out.env
                .extend(over.env.iter().map(|(k, v)| (k.clone(), v.clone())));
            out.mcps.extend(over.mcps.iter().cloned());
            out.disable_mcps.extend(over.disable_mcps.iter().cloned());
            out.skills.extend(over.skills.iter().cloned());
            out.disable_skills
                .extend(over.disable_skills.iter().cloned());
        }
        out
    }

    /// `[env]` with the placeholders filled in for one worktree.
    pub fn env_for(&self, worktree: &Path) -> BTreeMap<String, String> {
        let hash = worktree_hash(worktree);
        self.env
            .iter()
            .map(|(k, v)| (k.clone(), expand_worktree_placeholders(v, worktree, &hash)))
            .collect()
    }

    /// The `try` command for the code at `worktree`; `None` when the recipe has none.
    pub fn try_command(&self, worktree: &Path) -> Option<String> {
        let command = self.try_it.as_deref().filter(|c| !c.trim().is_empty())?;
        let hash = worktree_hash(worktree);
        Some(expand_worktree_placeholders(command, worktree, &hash))
    }

    /// Whether anything of the project can be tried from Dovetail.
    pub fn can_try(&self) -> bool {
        let over = self.repos.values().filter_map(|r| r.try_it.as_ref());
        over.chain(&self.try_it).any(|c| !c.trim().is_empty())
    }

    /// Parse recipe text.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Read a recipe file; a missing file is an empty recipe.
    pub fn load(path: &Path) -> Result<Self, RecipeError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|source| RecipeError::Parse {
                path: path.to_owned(),
                source,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(RecipeError::Io {
                path: path.to_owned(),
                source,
            }),
        }
    }
}

/// The commented-out profile line of a starter recipe: [`set_profile_text`] uncomments it.
const STARTER_PROFILE: &str = "# profile = \"";

/// The recipe `:project add` writes when the project has none (task #31): the name, and the
/// `profile`, `[worktree]` and `[env]` sections commented out, each with a one-line hint.
/// `profiles` are the names in `config.toml` `[profiles]`, listed in the profile hint.
pub fn starter(name: &str, profiles: &[&str]) -> String {
    let name = toml::Value::String(name.to_owned());
    let example = profiles.first().copied().unwrap_or("work");
    let listed = if profiles.is_empty() {
        "none yet: `dovetail login <name>` adds one".to_owned()
    } else {
        profiles.join(", ")
    };
    format!(
        "# Worktree recipe (Decision 12b), written once by `:project add`; Dovetail never \
         overwrites it.\n\
         # Every section is optional. Uncomment what you need (Dovetail's docs/self-hosting.md).\n\
         \n\
         name = {name}\n\
         \n\
         # The Claude account (ADR 0009) from config.toml [profiles] ({listed}). Left out: ~/.claude.\n\
         {STARTER_PROFILE}{example}\"\n\
         \n\
         # The command that serves a worker's web preview in the viewer (ADR 0026); {{port}} is filled in.\n\
         # A [repos.<name>] table can set its own preview line.\n\
         # preview = \"npm run dev -- --port {{port}}\"\n\
         \n\
         # The command that opens finished work for you to try, run in the code copy; {{worktree}} is\n\
         # its folder. A [repos.<name>] table can set its own.\n\
         # try = \"npm start\"\n\
         \n\
         # Portable MCP servers (from config.toml [mcp.<name>]) and skills (from skills/<name>/).\n\
         # mcps = [\"context7\"]\n\
         # disable_mcps = []\n\
         # disable_skills = []\n\
         # How finished work lands: \"land-on-main\" pushes to the default branch, \"open-pull-request\"\n\
         # opens a pull request for you to merge. Left out: work stays on its branch.\n\
         # skills = [\"land-on-main\"]\n\
         \n\
         # How slice worktrees are prepared.\n\
         # [worktree]\n\
         # Paths relative to the repo root, symlinked (never copied) into each new worktree.\n\
         # symlink = [\".env\"]\n\
         # Commands run in order in the new worktree before the slice's first prompt; safe to re-run.\n\
         # setup = [\"cargo fetch\"]\n\
         \n\
         # Checks that need much memory or time, such as a full type check. One runs at a time on this\n\
         # machine, under a memory limit of its own. A [repos.<name>] table can set its own `heavy`.\n\
         # [checks]\n\
         # heavy = [\"npm run typecheck\"]\n\
         \n\
         # Set for the setup commands and the slice's session; {{worktree}} and {{worktree_hash}} are filled in.\n\
         # [env]\n\
         # BUILD_DIR = \"{{worktree}}/target\"\n"
    )
}

/// Recipe text with the starter's commented-out profile line replaced by
/// `profile = "<profile>"`. `None` when there is no such line (the file was edited) or the
/// result would not parse to that profile.
pub fn set_profile_text(text: &str, profile: &str) -> Option<String> {
    let line = format!("profile = {}", toml::Value::String(profile.to_owned()));
    let mut found = false;
    let mut out = String::with_capacity(text.len() + line.len());
    for l in text.split_inclusive('\n') {
        if !found && l.starts_with(STARTER_PROFILE) {
            found = true;
            out.push_str(&line);
            out.push_str(if l.ends_with("\r\n") {
                "\r\n"
            } else if l.ends_with('\n') {
                "\n"
            } else {
                ""
            });
        } else {
            out.push_str(l);
        }
    }
    let parsed = Recipe::parse(&out).ok()?;
    (found && parsed.profile.as_deref() == Some(profile)).then_some(out)
}

/// Recipe text with the top-level `name` set to `name`: its line replaced (comments and every
/// other byte kept), or a `name = …` line put first when there is none.
pub fn set_name_text(text: &str, name: &str) -> String {
    let line = format!("name = {}", toml::Value::String(name.to_owned()));
    let mut out = String::with_capacity(text.len() + line.len() + 1);
    let mut found = false;
    let mut in_table = false;
    for l in text.split_inclusive('\n') {
        let trimmed = l.trim_start();
        in_table |= trimmed.starts_with('[');
        let is_name = !in_table
            && trimmed
                .strip_prefix("name")
                .is_some_and(|rest| rest.trim_start().starts_with('='));
        if is_name && !found {
            found = true;
            out.push_str(&line);
            out.push_str(if l.ends_with('\n') { "\n" } else { "" });
        } else {
            out.push_str(l);
        }
    }
    if found {
        out
    } else {
        format!("{line}\n{text}")
    }
}

/// Recipe text with the `[repos.<old>]` tables (and their sub-tables, like `[repos.<old>.env]`)
/// renamed to `[repos.<new>]` (plan M6: a renamed repo). Only the table headers change; every
/// other byte, comments included, stays as it was. Returns the new text and the headers changed,
/// or `None` when no table named `old`.
pub fn rename_repo_tables(text: &str, old: &str, new: &str) -> Option<(String, Vec<String>)> {
    let mut out = String::with_capacity(text.len());
    let mut headers = Vec::new();
    for line in text.split_inclusive('\n') {
        let indent = &line[..line.len() - line.trim_start().len()];
        let rest = line.trim_start();
        let renamed = rest.strip_prefix('[').and_then(|after| {
            // `[repos.web]`, `[repos.web.env]`, and the quoted `[repos."web"]`.
            let after_dot = after.trim_start().strip_prefix("repos")?.trim_start();
            let key = after_dot.strip_prefix('.')?.trim_start();
            let tail = [old.to_owned(), format!("\"{old}\""), format!("'{old}'")]
                .into_iter()
                .find_map(|form| key.strip_prefix(form.as_str()).map(str::to_owned))?;
            let next = tail.trim_start();
            (next.starts_with(']') || next.starts_with('.')).then(|| format!("[repos.{new}{tail}"))
        });
        match renamed {
            Some(header) => {
                out.push_str(indent);
                out.push_str(&header);
                headers.push(header.split(']').next().unwrap_or("").to_owned() + "]");
            }
            None => out.push_str(line),
        }
    }
    (!headers.is_empty()).then_some((out, headers))
}

/// Recipe text with every path value that starts with `old` (the whole path, or `old` followed by
/// `/`) moved to start with `new` (ADR 0033: a moved repo). Only `research_dir`, `preview`, `try`,
/// `[env]`, `[worktree] setup` and the `[repos.*]` tables are read; in the shell commands
/// (`preview`, `try`, `setup`) each word is checked, not only the first. Every other byte, comments
/// included, stays as it was. A value
/// written with `~` is compared with `~` expanded to `$HOME`, and keeps the `~` form when `new` is
/// under `$HOME`. Returns the new text and the keys changed (`research_dir`, `env.KEY`,
/// `repos.web.env.KEY`), or `None` when nothing named `old`.
pub fn rewrite_paths(text: &str, old: &Path, new: &Path) -> Option<(String, Vec<String>)> {
    let home = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned());
    rewrite_paths_with_home(text, old, new, home.as_deref())
}

/// [`rewrite_paths`] with `home` for `~` (`None`: a `~` value is left as it is).
fn rewrite_paths_with_home(
    text: &str,
    old: &Path,
    new: &Path,
    home: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
    let old = old.trim_end_matches('/');
    if old.is_empty() {
        return None;
    }
    let home = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| !h.is_empty());
    let paths = PathRewrite {
        old,
        new: &new,
        home,
    };
    let mut out = String::with_capacity(text.len());
    let mut keys = Vec::new();
    let mut table = String::new();
    // The key whose array value runs on over the next lines, and how deep it is open.
    let mut open: Option<(String, i32)> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if open.is_none() && trimmed.starts_with('[') {
            table = trimmed
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or("")
                .trim()
                .to_owned();
            out.push_str(line);
            continue;
        }
        let (key, value_at) = match &open {
            Some((key, _)) => (key.clone(), 0),
            None => match line.find('=') {
                Some(eq) if !trimmed.starts_with('#') => {
                    let key = line[..eq].trim().trim_matches(['"', '\'']).to_owned();
                    (key, eq + 1)
                }
                _ => {
                    out.push_str(line);
                    continue;
                }
            },
        };
        let top = table.is_empty() && matches!(key.as_str(), "research_dir" | "preview" | "try");
        let wanted = top
            || table == "env"
            || (table == "worktree" && key == "setup")
            || table == "repos"
            || table.starts_with("repos.");
        // Shell commands can name a path past their first word: each word is read.
        let command = matches!(key.as_str(), "preview" | "try" | "setup");
        let (value, depth, changed) = rewrite_strings(&line[value_at..], &paths, command);
        let depth = depth + open.as_ref().map_or(0, |(_, d)| *d);
        open = (depth > 0).then(|| (key.clone(), depth));
        if wanted && changed {
            out.push_str(&line[..value_at]);
            out.push_str(&value);
            let name = if table.is_empty() {
                key
            } else {
                format!("{table}.{key}")
            };
            if !keys.contains(&name) {
                keys.push(name);
            }
        } else {
            out.push_str(line);
        }
    }
    (!keys.is_empty()).then_some((out, keys))
}

/// The paths a [`rewrite_paths`] moves, and `$HOME` for values written with `~`.
struct PathRewrite<'a> {
    old: &'a str,
    new: &'a str,
    home: Option<&'a str>,
}

impl PathRewrite<'_> {
    /// `content` (a string literal's body) moved from `old` to `new`, or `None` when it does not
    /// start with `old` on a component boundary. A `~` value is compared expanded and keeps its
    /// `~` when `new` is under `$HOME`.
    fn rewrite(&self, content: &str) -> Option<String> {
        let tilde = self
            .home
            .zip(content.strip_prefix('~'))
            .filter(|(_, rest)| rest.is_empty() || rest.starts_with('/'));
        let expanded = match tilde {
            Some((home, rest)) => format!("{home}{rest}"),
            None => content.to_owned(),
        };
        let tail = expanded
            .strip_prefix(self.old)
            .filter(|tail| tail.is_empty() || tail.starts_with('/'))?;
        let under_home = tilde.and_then(|(home, _)| {
            self.new
                .strip_prefix(home)
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        Some(match under_home {
            Some(rest) => format!("~{rest}{tail}"),
            None => format!("{}{tail}", self.new),
        })
    }
}

impl PathRewrite<'_> {
    /// `content`, a shell command, with each space-separated word that starts with `old` moved
    /// as [`PathRewrite::rewrite`] moves a whole value; `None` when no word changed.
    fn rewrite_words(&self, content: &str) -> Option<String> {
        let mut changed = false;
        let words: Vec<String> = content
            .split(' ')
            .map(|word| match self.rewrite(word) {
                Some(moved) => {
                    changed = true;
                    moved
                }
                None => word.to_owned(),
            })
            .collect();
        changed.then(|| words.join(" "))
    }
}

/// `value` (the rest of a line after `=`) with each string literal that starts with `paths.old`
/// moved to `paths.new`; how many `[` it leaves open; whether anything changed. Stops reading at
/// a comment.
fn rewrite_strings(value: &str, paths: &PathRewrite, command: bool) -> (String, i32, bool) {
    let mut out = String::with_capacity(value.len());
    let mut depth = 0;
    let mut changed = false;
    let mut rest = value;
    while let Some(c) = rest.chars().next() {
        match c {
            '#' => {
                out.push_str(rest);
                return (out, depth, changed);
            }
            '"' | '\'' => {
                // The closing quote: a basic string skips escaped characters.
                let body = &rest[1..];
                let mut end = None;
                let mut escaped = false;
                for (i, ch) in body.char_indices() {
                    if c == '"' && escaped {
                        escaped = false;
                    } else if c == '"' && ch == '\\' {
                        escaped = true;
                    } else if ch == c {
                        end = Some(i);
                        break;
                    }
                }
                let Some(end) = end else {
                    out.push_str(rest);
                    return (out, depth, changed);
                };
                let content = &body[..end];
                out.push(c);
                let moved = if command {
                    paths.rewrite_words(content)
                } else {
                    paths.rewrite(content)
                };
                match moved {
                    Some(moved) => {
                        out.push_str(&moved);
                        changed = true;
                    }
                    None => out.push_str(content),
                }
                out.push(c);
                rest = &body[end + 1..];
                continue;
            }
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    (out, depth, changed)
}

/// Eight-hex-digit FNV-1a hash of `worktree`, used for `{worktree_hash}`.
pub fn worktree_hash(worktree: &Path) -> String {
    let path = worktree.to_string_lossy();
    format!("{:08x}", fnv1a(path.as_bytes()) as u32)
}

/// Replaces `{worktree}` and `{worktree_hash}` placeholders in `value`.
pub fn expand_worktree_placeholders(value: &str, worktree: &Path, hash: &str) -> String {
    let path = worktree.to_string_lossy();
    value
        .replace("{worktree_hash}", hash)
        .replace("{worktree}", &path)
}

/// FNV-1a: a stable, dependency-free hash for `{worktree_hash}`.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_name_line_is_replaced_or_put_first() {
        // The whole line is replaced, its comment too; a `name` inside a table stays.
        let text = "# c\nname = \"old\" # old\n[env]\nname = \"x\"\n";
        let out = set_name_text(text, "new \"one\"");
        assert_eq!(out, "# c\nname = 'new \"one\"'\n[env]\nname = \"x\"\n");
        assert_eq!(
            Recipe::parse(&out).unwrap().name.as_deref(),
            Some("new \"one\"")
        );
        let none = set_name_text("[env]\nA = \"1\"\n", "p");
        assert_eq!(none, "name = \"p\"\n[env]\nA = \"1\"\n");
        assert_eq!(Recipe::parse(&none).unwrap().name.as_deref(), Some("p"));
    }

    #[test]
    fn a_repos_preview_line_replaces_the_projects() {
        let r = super::Recipe::parse(
            "preview = \"a {port}\"\n[repos.web]\npreview = \"b {port}\"\n[repos.api]\nsetup = []\n",
        )
        .unwrap();
        assert_eq!(r.for_repo("web").preview.as_deref(), Some("b {port}"));
        assert_eq!(r.for_repo("api").preview.as_deref(), Some("a {port}"));
        assert_eq!(r.for_repo("other").preview.as_deref(), Some("a {port}"));
    }

    use super::*;

    #[test]
    fn a_recipe_may_pick_a_profile() {
        let recipe = Recipe::parse("name = \"d\"\nprofile = \"maveron\"\n").unwrap();
        assert_eq!(recipe.profile.as_deref(), Some("maveron"));
        assert_eq!(Recipe::parse("").unwrap().profile, None);
    }

    #[test]
    fn a_recipe_may_name_a_research_dir() {
        let recipe = Recipe::parse("research_dir = \"docs/research\"\n").unwrap();
        assert_eq!(recipe.research_dir, Some(PathBuf::from("docs/research")));
        assert_eq!(Recipe::parse("").unwrap().research_dir, None);
    }

    #[test]
    fn the_repos_own_recipe_parses() {
        let text = include_str!("../../../../config/projects/dovetail.toml");
        let recipe = Recipe::parse(text).unwrap();
        assert_eq!(recipe.research_dir, Some(PathBuf::from("docs/research")));
        // "Try it" runs the script that keeps Dovetail's state in the copy.
        let script = include_str!("../../../../scripts/dev.sh");
        assert_eq!(recipe.try_it.as_deref(), Some("scripts/dev.sh --window"));
        for dir in ["DATA", "CONFIG", "STATE", "RUNTIME"] {
            assert!(script.contains(&format!("export DOVETAIL_{dir}_DIR=")));
        }
    }

    #[test]
    fn env_placeholders_name_the_worktree() {
        let recipe = Recipe::parse(
            "[env]\nDOVETAIL_DATA_DIR = \"{worktree}/target/dev/data\"\n\
             DOVETAIL_RUNTIME_DIR = \"/tmp/dvt-{worktree_hash}\"\n",
        )
        .unwrap();
        let env = recipe.env_for(Path::new("/w/slice-a"));
        assert_eq!(env["DOVETAIL_DATA_DIR"], "/w/slice-a/target/dev/data");
        let runtime = &env["DOVETAIL_RUNTIME_DIR"];
        assert_eq!(runtime.len(), "/tmp/dvt-".len() + 8);
        assert_ne!(
            runtime,
            &recipe.env_for(Path::new("/w/slice-b"))["DOVETAIL_RUNTIME_DIR"]
        );
    }

    #[test]
    fn the_starter_recipe_parses_to_just_a_name() {
        let text = starter("my \"app\"", &["maveron", "walid"]);
        let recipe = Recipe::parse(&text).unwrap();
        assert_eq!(recipe.name.as_deref(), Some("my \"app\""));
        assert_eq!(
            recipe,
            Recipe {
                name: recipe.name.clone(),
                ..Recipe::default()
            }
        );
        assert!(text.contains("(maveron, walid)"));
        assert!(Recipe::parse(&starter("x", &[])).is_ok());
    }

    /// ADR 0021 point 6: a `[repos.<name>]` table replaces `setup` and wins over `[env]` for
    /// that repo only.
    #[test]
    fn a_repo_table_overrides_setup_and_env_for_that_repo() {
        let recipe = Recipe::parse(
            "[worktree]\nsetup = [\"cargo fetch\"]\n[env]\nA = \"1\"\nB = \"2\"\n\
             [repos.web]\nsetup = [\"npm ci\"]\n[repos.web.env]\nB = \"web\"\n\
             [repos.docs.env]\nC = \"3\"\n",
        )
        .unwrap();
        let web = recipe.for_repo("web");
        assert_eq!(web.worktree.setup, ["npm ci"]);
        assert_eq!(web.env["A"], "1");
        assert_eq!(web.env["B"], "web");
        let docs = recipe.for_repo("docs");
        assert_eq!(docs.worktree.setup, ["cargo fetch"]);
        assert_eq!(docs.env["C"], "3");
        assert_eq!(recipe.for_repo("api"), recipe);
        assert!(Recipe::parse("[repos.web]\nsymlink = []\n").is_err());
    }

    /// Plan M6: a renamed repo's tables follow it; comments, other repos' tables and values stay.
    #[test]
    fn a_renamed_repos_tables_follow_it() {
        let text = "# top\n[repos.web] # the site\nsetup = []\n[repos.web.env]\nA = \"repos.web\"\n\
                    [repos.webapp]\nsetup = []\n[repos.\"web\"]\n";
        let (out, headers) = rename_repo_tables(text, "web", "site").expect("renamed");
        assert_eq!(
            out,
            "# top\n[repos.site] # the site\nsetup = []\n[repos.site.env]\nA = \"repos.web\"\n\
             [repos.webapp]\nsetup = []\n[repos.site]\n"
        );
        assert_eq!(
            headers,
            ["[repos.site]", "[repos.site.env]", "[repos.site]"]
        );
        assert!(rename_repo_tables(text, "api", "x").is_none());
    }

    /// ADR 0033: a moved repo's path is rewritten in `research_dir`, `[worktree] setup`, `[env]`
    /// and `[repos.*]`, on a component boundary, keeping comments and everything else.
    #[test]
    fn paths_under_the_old_repo_are_rewritten_and_comments_stay() {
        let text = "# top\nname = \"/old/repo\"\nresearch_dir = \"/old/repo/docs\" # mine\n\
                    [worktree]\nsetup = [\"/old/repo/x\"]\n[env]\n# keep\nA = \"/old/repo\"\n\
                    B = \"/old/repository\"\nC = '/old/repo/c'\n[repos.web]\nsetup = [\n  \"cd /old/repo\",\n  \"/old/repo/run\",\n]\n\
                    [repos.web.env]\nD = \"/old/repo/d\"\n";
        let (out, keys) =
            rewrite_paths(text, Path::new("/old/repo"), Path::new("/new/place")).unwrap();
        assert_eq!(
            out,
            "# top\nname = \"/old/repo\"\nresearch_dir = \"/new/place/docs\" # mine\n\
             [worktree]\nsetup = [\"/new/place/x\"]\n[env]\n# keep\nA = \"/new/place\"\n\
             B = \"/old/repository\"\nC = '/new/place/c'\n[repos.web]\nsetup = [\n  \"cd /new/place\",\n  \"/new/place/run\",\n]\n\
             [repos.web.env]\nD = \"/new/place/d\"\n"
        );
        assert_eq!(
            keys,
            [
                "research_dir",
                "worktree.setup",
                "env.A",
                "env.C",
                "repos.web.setup",
                "repos.web.env.D"
            ]
        );
        assert!(Recipe::parse(&out).is_ok());
        assert_eq!(
            rewrite_paths(
                "[env]\nA = \"/else\"\n",
                Path::new("/old/repo"),
                Path::new("/n")
            ),
            None
        );
    }

    /// The shell commands (`preview`, `[worktree] setup`) are rewritten word by word; other
    /// top-level keys and tables are not read.
    #[test]
    fn preview_and_setup_commands_are_rewritten_word_by_word() {
        let text = "name = \"/old/repo\"\npreview = \"cd /old/repo/web && npm run dev\"\n\
                    [worktree]\nsymlink = [\".env\"]\n\
                    setup = [\"/old/repo/scripts/setup.sh --fast\", \"cp /old/repository/x .\"]\n";
        let (out, keys) =
            rewrite_paths(text, Path::new("/old/repo"), Path::new("/new/place")).unwrap();
        assert_eq!(
            out,
            "name = \"/old/repo\"\npreview = \"cd /new/place/web && npm run dev\"\n\
             [worktree]\nsymlink = [\".env\"]\n\
             setup = [\"/new/place/scripts/setup.sh --fast\", \"cp /old/repository/x .\"]\n"
        );
        assert_eq!(keys, ["preview", "worktree.setup"]);
        assert!(Recipe::parse(&out).is_ok());
    }

    /// A value written with `~` is compared with `$HOME` expanded, and keeps its `~` when the new
    /// path is under `$HOME`; it is written out in full when the new path is not.
    #[test]
    fn a_tilde_value_is_compared_expanded_and_keeps_its_tilde() {
        let text = "research_dir = \"~/old/repo/docs\"\n[env]\nA = \"~/old/repository\"\n\
                    B = \"~\"\nC = \"~other/old/repo\"\n";
        let home = Some("/home/u");
        let (out, keys) = rewrite_paths_with_home(
            text,
            Path::new("/home/u/old/repo"),
            Path::new("/home/u/new/place"),
            home,
        )
        .unwrap();
        assert_eq!(
            out,
            "research_dir = \"~/new/place/docs\"\n[env]\nA = \"~/old/repository\"\n\
             B = \"~\"\nC = \"~other/old/repo\"\n"
        );
        assert_eq!(keys, ["research_dir"]);

        // Moved out of `$HOME`: the full path, as `~` cannot name it.
        let (out, _) = rewrite_paths_with_home(
            text,
            Path::new("/home/u/old/repo"),
            Path::new("/srv/place"),
            home,
        )
        .unwrap();
        assert!(
            out.starts_with("research_dir = \"/srv/place/docs\"\n"),
            "{out}"
        );
        // `~` alone names `$HOME`; a new path that only shares its prefix is written in full.
        let (out, keys) = rewrite_paths_with_home(
            "[env]\nH = \"~\"\n",
            Path::new("/home/u"),
            Path::new("/home/u2"),
            home,
        )
        .unwrap();
        assert_eq!(out, "[env]\nH = \"/home/u2\"\n");
        assert_eq!(keys, ["env.H"]);
        // Without `$HOME`, a `~` value is left as it is.
        assert_eq!(
            rewrite_paths_with_home(text, Path::new("/home/u/old/repo"), Path::new("/n"), None),
            None
        );
    }

    #[test]
    fn a_profile_uncomments_the_starter_line() {
        let text = set_profile_text(&starter("app", &["maveron"]), "maveron").unwrap();
        assert_eq!(
            Recipe::parse(&text).unwrap().profile.as_deref(),
            Some("maveron")
        );
        assert_eq!(set_profile_text("name = \"app\"\n", "maveron"), None);
    }

    #[test]
    fn repo_tables_append_mcps_skills_and_disables() {
        let recipe = Recipe::parse(
            "mcps = [\"sentry\"]\n\
             disable_mcps = [\"context7\"]\n\
             skills = [\"rust-review\"]\n\
             disable_skills = [\"code-review\"]\n\
             [repos.web]\n\
             mcps = [\"playwright\"]\n\
             disable_mcps = [\"sentry\"]\n\
             skills = [\"frontend\"]\n\
             disable_skills = [\"rust-review\"]\n",
        )
        .unwrap();
        let web = recipe.for_repo("web");
        assert_eq!(web.mcps, ["sentry", "playwright"]);
        assert_eq!(web.disable_mcps, ["context7", "sentry"]);
        assert_eq!(web.skills, ["rust-review", "frontend"]);
        assert_eq!(web.disable_skills, ["code-review", "rust-review"]);
        assert_eq!(recipe.for_repo("other"), recipe);
    }
}
