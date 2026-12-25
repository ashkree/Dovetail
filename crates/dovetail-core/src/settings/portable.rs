//! Portable MCP server catalogue and shared skills library (task #41).
//!
//! Global definitions live in `~/.config/dovetail/config.toml` (`[mcp.<name>]`, `default_mcps`,
//! `default_skills`) and `~/.config/dovetail/skills/<name>/SKILL.md`. Per-project and per-repo
//! overrides live in `~/.config/dovetail/projects/<id>.toml` (`mcps`, `disable_mcps`, `skills`,
//! `disable_skills`). [`resolve_portable`] merges them for one session launch without touching
//! any user repository.

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

use dovetail_tools::Role;
use serde::Deserialize;

use crate::config::Config;
use crate::paths::{Paths, home_dir};
use crate::recipe::{Recipe, expand_worktree_placeholders, worktree_hash};

use super::builtin_skills::{always_for, builtin};

/// Reserved MCP server name for Dovetail's own MCP bridge.
pub const RESERVED_MCP_NAME: &str = "dovetail";

/// Validation errors for one `[mcp.<name>]` entry in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpConfigError {
    /// Neither `command` nor `url` was set.
    #[error("MCP server must specify either `command` (stdio) or `url` (http/sse)")]
    MissingEndpoint,
    /// Both `command` and `url` were set.
    #[error("MCP server must specify either `command` or `url`, not both")]
    BothEndpoints,
    /// `command` was paired with a non-stdio transport.
    #[error("`command` requires `transport = \"stdio\"` (or omitted), not {0:?}")]
    CommandWithRemoteTransport(&'static str),
    /// `url` was paired with `transport = "stdio"`.
    #[error("`url` requires `transport = \"http\"` or `\"sse\"` (or omitted), not \"stdio\"")]
    UrlWithStdioTransport,
    /// `headers` was set on a stdio server.
    #[error("`headers` is only valid for http/sse MCP servers")]
    HeadersOnStdio,
    /// `args` or `env` was set on an http/sse server.
    #[error("`args` and `env` are only valid for stdio MCP servers")]
    StdioFieldsOnRemote,
    /// `command` was empty.
    #[error("`command` must not be empty")]
    EmptyCommand,
    /// `url` was empty.
    #[error("`url` must not be empty")]
    EmptyUrl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum RawTransport {
    Stdio,
    Http,
    Sse,
}

impl RawTransport {
    fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcpServerConfig {
    #[serde(default)]
    transport: Option<RawTransport>,
    #[serde(default)]
    command: Option<PathBuf>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

/// One `[mcp.<name>]` entry parsed and validated from `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawMcpServerConfig")]
pub struct McpServerConfig {
    /// Validated transport and its settings.
    pub transport: McpTransport,
}

impl TryFrom<RawMcpServerConfig> for McpServerConfig {
    type Error = McpConfigError;

    fn try_from(raw: RawMcpServerConfig) -> Result<Self, Self::Error> {
        match (raw.command, raw.url) {
            (Some(_), Some(_)) => Err(McpConfigError::BothEndpoints),
            (None, None) => Err(McpConfigError::MissingEndpoint),
            (Some(command), None) => {
                if let Some(t) = raw.transport
                    && t != RawTransport::Stdio
                {
                    return Err(McpConfigError::CommandWithRemoteTransport(t.as_str()));
                }
                if !raw.headers.is_empty() {
                    return Err(McpConfigError::HeadersOnStdio);
                }
                if command.as_os_str().is_empty() {
                    return Err(McpConfigError::EmptyCommand);
                }
                Ok(Self {
                    transport: McpTransport::Stdio {
                        command,
                        args: raw.args,
                        env: raw.env,
                    },
                })
            }
            (None, Some(url)) => {
                if !raw.args.is_empty() || !raw.env.is_empty() {
                    return Err(McpConfigError::StdioFieldsOnRemote);
                }
                if url.trim().is_empty() {
                    return Err(McpConfigError::EmptyUrl);
                }
                let transport = match raw.transport.unwrap_or(RawTransport::Http) {
                    RawTransport::Http => McpTransport::Http {
                        url,
                        headers: raw.headers,
                    },
                    RawTransport::Sse => McpTransport::Sse {
                        url,
                        headers: raw.headers,
                    },
                    RawTransport::Stdio => return Err(McpConfigError::UrlWithStdioTransport),
                };
                Ok(Self { transport })
            }
        }
    }
}

/// How an MCP server is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpTransport {
    /// Local subprocess speaking MCP over stdio.
    Stdio {
        /// Executable path or program name on `PATH`.
        command: PathBuf,
        /// Command-line arguments.
        args: Vec<String>,
        /// Extra environment variables.
        env: BTreeMap<String, String>,
    },
    /// Streamable HTTP MCP server.
    Http {
        /// Endpoint URL.
        url: String,
        /// HTTP headers sent with each request.
        headers: BTreeMap<String, String>,
    },
    /// Legacy HTTP+SSE MCP server (Claude Code only; agy warns and skips).
    Sse {
        /// Endpoint URL.
        url: String,
        /// HTTP headers sent with each request.
        headers: BTreeMap<String, String>,
    },
}

/// One resolved MCP server ready to translate for a driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedMcpServer {
    /// Server name from `[mcp.<name>]`.
    pub name: String,
    /// Resolved transport (placeholders, `${VAR}`, and leading `~/` expanded).
    pub transport: McpTransport,
}

/// One resolved skill from `<config>/skills/<name>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSkill {
    /// Skill folder name.
    pub name: String,
    /// Path to `<config>/skills/<name>`.
    pub dir: PathBuf,
}

/// Portable MCP servers and skills resolved for one session launch, plus non-fatal warnings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedPortable {
    /// Enabled MCP servers in first-seen order.
    pub mcps: Vec<NamedMcpServer>,
    /// Enabled skills in first-seen order.
    pub skills: Vec<ResolvedSkill>,
    /// Non-fatal warnings surfaced as notices; never abort a launch.
    pub warnings: Vec<String>,
}

/// Resolves enabled MCP servers and skills from global `config`, per-project/repo `recipe`, and
/// `paths`, expanding `{worktree}`/`{worktree_hash}`, `${VAR}`, and leading `~/` against
/// `worktree` and the current process environment.
///
/// Skills: the shipped ones `role` always gets, then the user's lists, without shipped ones meant
/// for other roles ([`BUILTIN_SKILLS`](super::builtin_skills::BUILTIN_SKILLS)). Home gets shipped
/// skills only, and no MCP servers.
pub fn resolve_portable(
    role: Role,
    config: &Config,
    recipe: &Recipe,
    paths: &Paths,
    worktree: &Path,
) -> ResolvedPortable {
    let home = home_dir();
    let home = (!home.as_os_str().is_empty()).then(|| home.to_string_lossy().into_owned());
    resolve_portable_with(
        role,
        config,
        recipe,
        paths,
        worktree,
        &|var| std::env::var(var).ok(),
        home.as_deref(),
    )
}

fn resolve_portable_with(
    role: Role,
    config: &Config,
    recipe: &Recipe,
    paths: &Paths,
    worktree: &Path,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    home: Option<&str>,
) -> ResolvedPortable {
    let mut out = ResolvedPortable::default();
    // Home works on no project, so the user's servers and skills stay out of it.
    let is_home = role == Role::Home;
    if !is_home {
        resolve_mcps(config, recipe, worktree, env_lookup, home, &mut out);
    }

    let defaults: &[String] = if is_home { &[] } else { &config.default_skills };
    let asked = effective_names(defaults, &recipe.skills, &recipe.disable_skills);
    let mut wanted: Vec<String> = always_for(role).map(str::to_owned).collect();
    wanted.extend(defaults.iter().cloned());
    for name in effective_names(&wanted, &recipe.skills, &recipe.disable_skills) {
        if builtin(&name).is_some_and(|s| !s.roles.contains(&role)) {
            continue;
        }
        if !valid_skill_name(&name) {
            out.warnings.push(format!(
                "skill name {name:?} is not a single folder name; skipped"
            ));
            continue;
        }
        let dir = paths.skill(&name);
        if !dir.is_dir() || !dir.join("SKILL.md").is_file() {
            // One nobody asked for is the start-up warning's to report (`startup::skills`).
            if asked.contains(&name) {
                out.warnings.push(format!(
                    "skill {name:?} not found (expected {}); skipped",
                    dir.join("SKILL.md").display()
                ));
            }
            continue;
        }
        out.skills.push(ResolvedSkill { name, dir });
    }

    out
}

/// The MCP half of [`resolve_portable_with`]: fills `out.mcps`, with their warnings.
fn resolve_mcps(
    config: &Config,
    recipe: &Recipe,
    worktree: &Path,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    home: Option<&str>,
    out: &mut ResolvedPortable,
) {
    let hash = worktree_hash(worktree);

    let mut reserved_warned = false;
    if config.mcp.contains_key(RESERVED_MCP_NAME) {
        out.warnings.push(format!(
            "MCP server name {RESERVED_MCP_NAME:?} is reserved for Dovetail's own bridge and was ignored"
        ));
        reserved_warned = true;
    }

    for name in effective_names(&config.default_mcps, &recipe.mcps, &recipe.disable_mcps) {
        if name == RESERVED_MCP_NAME {
            if !reserved_warned {
                out.warnings.push(format!(
                    "MCP server name {RESERVED_MCP_NAME:?} is reserved for Dovetail's own bridge and was ignored"
                ));
                reserved_warned = true;
            }
            continue;
        }
        let Some(cfg) = config.mcp.get(&name) else {
            out.warnings.push(format!(
                "MCP server {name:?} is not defined under [mcp.{name}] in config.toml; skipped"
            ));
            continue;
        };
        let transport = expand_transport(
            &name,
            &cfg.transport,
            worktree,
            &hash,
            env_lookup,
            home,
            &mut out.warnings,
        );
        out.mcps.push(NamedMcpServer { name, transport });
    }
}

/// Starts with `defaults`, appends `added`, removes anything in `disabled`, and deduplicates
/// preserving first-seen order.
fn effective_names(defaults: &[String], added: &[String], disabled: &[String]) -> Vec<String> {
    let disabled: HashSet<&str> = disabled.iter().map(String::as_str).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for name in defaults.iter().chain(added.iter()) {
        if !disabled.contains(name.as_str()) && seen.insert(name.as_str()) {
            out.push(name.clone());
        }
    }
    out
}

fn valid_skill_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['/', '\\'])
}

fn expand_transport(
    server: &str,
    transport: &McpTransport,
    worktree: &Path,
    hash: &str,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    home: Option<&str>,
    warnings: &mut Vec<String>,
) -> McpTransport {
    match transport {
        McpTransport::Stdio { command, args, env } => {
            let command = command
                .to_str()
                .map(|s| PathBuf::from(expand_tilde(s, home)))
                .unwrap_or_else(|| command.clone());
            let args = args
                .iter()
                .map(|a| expand_worktree_placeholders(a, worktree, hash))
                .collect();
            let env = env
                .iter()
                .map(|(k, v)| {
                    let v = expand_worktree_placeholders(v, worktree, hash);
                    let v = expand_env_vars(&v, server, env_lookup, warnings);
                    let v = expand_tilde(&v, home);
                    (k.clone(), v)
                })
                .collect();
            McpTransport::Stdio { command, args, env }
        }
        McpTransport::Http { url, headers } => McpTransport::Http {
            url: url.clone(),
            headers: expand_headers(headers, server, env_lookup, warnings),
        },
        McpTransport::Sse { url, headers } => McpTransport::Sse {
            url: url.clone(),
            headers: expand_headers(headers, server, env_lookup, warnings),
        },
    }
}

fn expand_headers(
    headers: &BTreeMap<String, String>,
    server: &str,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    warnings: &mut Vec<String>,
) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(k, v)| (k.clone(), expand_env_vars(v, server, env_lookup, warnings)))
        .collect()
}

/// Expands a leading `~/` (or lone `~`) using `home`; leaves other values (and `~user/...`)
/// untouched, and leaves `~` intact when `home` is unset.
fn expand_tilde(value: &str, home: Option<&str>) -> String {
    let Some(home) = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| !h.is_empty())
    else {
        return value.to_owned();
    };
    if value == "~" {
        home.to_owned()
    } else if let Some(rest) = value.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        value.to_owned()
    }
}

/// Expands `${VAR}` references in `value` using `lookup`. Unset variables emit a warning and stay
/// unexpanded as `${VAR}`.
fn expand_env_vars(
    value: &str,
    server: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    warnings: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let var = &after[..end];
        if is_env_var_name(var) {
            match lookup(var) {
                Some(val) => out.push_str(&val),
                None => {
                    warnings.push(format!(
                        "MCP server {server:?}: environment variable {var:?} is not set"
                    ));
                    out.push_str(&rest[start..start + 2 + end + 1]);
                }
            }
        } else {
            out.push_str(&rest[start..start + 2 + end + 1]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn is_env_var_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paths(root: &Path) -> Paths {
        Paths {
            data: root.join("data"),
            config: root.join("config"),
            state: root.join("state"),
            runtime: root.join("run"),
        }
    }

    fn write_skill(paths: &Paths, name: &str) {
        let dir = paths.skill(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
    }

    #[test]
    fn mcp_config_validates_transports_and_fields() {
        let cfg = Config::parse(
            r#"
            [mcp.ctx]
            command = "npx"
            args = ["-y", "@upstash/context7-mcp"]
            env = { CONTEXT7_API_KEY = "k" }

            [mcp.sentry]
            url = "https://mcp.sentry.dev/mcp"
            headers = { Authorization = "Bearer tok" }

            [mcp.legacy]
            transport = "sse"
            url = "https://example.com/sse"
            headers = { X-Key = "1" }
            "#,
        )
        .unwrap();
        assert!(matches!(
            cfg.mcp["ctx"].transport,
            McpTransport::Stdio { .. }
        ));
        assert!(matches!(
            cfg.mcp["sentry"].transport,
            McpTransport::Http { .. }
        ));
        assert!(matches!(
            cfg.mcp["legacy"].transport,
            McpTransport::Sse { .. }
        ));

        // Reject invalid combinations.
        assert!(Config::parse("[mcp.bad]\n").is_err());
        assert!(Config::parse("[mcp.bad]\ncommand = \"x\"\nurl = \"https://a\"\n").is_err());
        assert!(Config::parse("[mcp.bad]\ntransport = \"http\"\ncommand = \"x\"\n").is_err());
        assert!(Config::parse("[mcp.bad]\ntransport = \"stdio\"\nurl = \"https://a\"\n").is_err());
        assert!(Config::parse("[mcp.bad]\ncommand = \"x\"\nheaders = { A = \"1\" }\n").is_err());
        assert!(Config::parse("[mcp.bad]\nurl = \"https://a\"\nargs = [\"x\"]\n").is_err());
        assert!(Config::parse("[mcp.bad]\nurl = \"https://a\"\nenv = { A = \"1\" }\n").is_err());
        assert!(Config::parse("[mcp.bad]\ncommand = \"\"\n").is_err());
        assert!(Config::parse("[mcp.bad]\nurl = \"  \"\n").is_err());
    }

    #[test]
    fn defaults_additions_disables_and_repo_overrides_merge_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        write_skill(&paths, "code-review");
        write_skill(&paths, "rust-review");
        write_skill(&paths, "frontend");

        let cfg = Config::parse(
            r#"
            default_mcps = ["context7", "excalidraw"]
            default_skills = ["code-review", "rust-review"]

            [mcp.context7]
            command = "npx"
            [mcp.excalidraw]
            command = "excalidraw-mcp"
            [mcp.sentry]
            url = "https://mcp.sentry.dev/mcp"
            [mcp.playwright]
            command = "playwright-mcp"
            "#,
        )
        .unwrap();

        let recipe = Recipe::parse(
            r#"
            mcps = ["sentry", "context7"]
            disable_mcps = ["excalidraw"]
            skills = ["rust-review"]
            disable_skills = ["code-review"]

            [repos.web]
            mcps = ["playwright"]
            disable_mcps = ["sentry"]
            skills = ["frontend"]
            "#,
        )
        .unwrap();

        let proj = resolve_portable_with(
            Role::Slice,
            &cfg,
            &recipe,
            &paths,
            Path::new("/w/proj"),
            &|_| None,
            Some("/home/u"),
        );
        assert!(proj.warnings.is_empty(), "{:?}", proj.warnings);
        let proj_mcps: Vec<&str> = proj.mcps.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(proj_mcps, ["context7", "sentry"]);
        let proj_skills: Vec<&str> = proj.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(proj_skills, ["rust-review"]);

        let web_recipe = recipe.for_repo("web");
        let web = resolve_portable_with(
            Role::Slice,
            &cfg,
            &web_recipe,
            &paths,
            Path::new("/w/web"),
            &|_| None,
            Some("/home/u"),
        );
        assert!(web.warnings.is_empty(), "{:?}", web.warnings);
        let web_mcps: Vec<&str> = web.mcps.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(web_mcps, ["context7", "playwright"]);
        let web_skills: Vec<&str> = web.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(web_skills, ["rust-review", "frontend"]);
    }

    #[test]
    fn reserved_dovetail_missing_entries_and_invalid_skills_warn_and_skip() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        // Create a skill folder without SKILL.md to verify the file check.
        std::fs::create_dir_all(paths.skill("incomplete")).unwrap();

        let cfg = Config::parse(
            r#"
            default_mcps = ["dovetail", "missing_mcp"]
            default_skills = ["missing_skill", "incomplete", "../escape"]

            [mcp.dovetail]
            command = "fake"
            "#,
        )
        .unwrap();

        let res = resolve_portable_with(
            Role::Slice,
            &cfg,
            &Recipe::default(),
            &paths,
            Path::new("/w"),
            &|_| None,
            Some("/home/u"),
        );
        assert!(res.mcps.is_empty());
        assert!(res.skills.is_empty());
        assert_eq!(res.warnings.len(), 5, "{:?}", res.warnings);
        assert!(res.warnings[0].contains("reserved"));
        assert!(res.warnings[1].contains("missing_mcp"));
        assert!(res.warnings[2].contains("missing_skill"));
        assert!(res.warnings[3].contains("incomplete"));
        assert!(res.warnings[4].contains("../escape"));
    }

    #[test]
    fn expands_worktree_placeholders_tilde_and_env_vars() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());

        let cfg = Config::parse(
            r#"
            default_mcps = ["excalidraw", "sentry"]

            [mcp.excalidraw]
            command = "~/bin/excalidraw-mcp"
            args = ["--root", "{worktree}", "--tag", "{worktree_hash}"]
            env = { EXCALIDRAW_DATA_DIR = "~/.local/share/excalidraw-mcp", HOME_ONLY = "~", OTHER_USER = "~bob/x", TOKEN = "${MY_TOKEN}", MISSING = "pre-${UNSET_VAR}-post", WORK = "{worktree}/data" }

            [mcp.sentry]
            url = "https://mcp.sentry.dev/mcp"
            headers = { Authorization = "Bearer ${SENTRY_TOKEN}", Fallback = "${MISSING_HDR}" }
            "#,
        )
        .unwrap();

        let lookup = |var: &str| match var {
            "MY_TOKEN" => Some("secret-1".to_owned()),
            "SENTRY_TOKEN" => Some("sentry-tok".to_owned()),
            _ => None,
        };
        let wt = Path::new("/w/slice-a");
        let expected_hash = worktree_hash(wt);

        let res = resolve_portable_with(
            Role::Slice,
            &cfg,
            &Recipe::default(),
            &paths,
            wt,
            &lookup,
            Some("/home/alice/"),
        );
        assert_eq!(res.mcps.len(), 2);
        assert_eq!(res.warnings.len(), 2, "{:?}", res.warnings);
        assert!(res.warnings.iter().any(|w| w.contains("UNSET_VAR")));
        assert!(res.warnings.iter().any(|w| w.contains("MISSING_HDR")));

        match &res.mcps[0].transport {
            McpTransport::Stdio { command, args, env } => {
                assert_eq!(command, Path::new("/home/alice/bin/excalidraw-mcp"));
                assert_eq!(
                    args.as_slice(),
                    ["--root", "/w/slice-a", "--tag", &expected_hash]
                );
                assert_eq!(
                    env["EXCALIDRAW_DATA_DIR"],
                    "/home/alice/.local/share/excalidraw-mcp"
                );
                assert_eq!(env["HOME_ONLY"], "/home/alice");
                assert_eq!(env["OTHER_USER"], "~bob/x");
                assert_eq!(env["TOKEN"], "secret-1");
                assert_eq!(env["MISSING"], "pre-${UNSET_VAR}-post");
                assert_eq!(env["WORK"], "/w/slice-a/data");
            }
            other => panic!("expected stdio, got {other:?}"),
        }

        match &res.mcps[1].transport {
            McpTransport::Http { url, headers } => {
                assert_eq!(url, "https://mcp.sentry.dev/mcp");
                assert_eq!(headers["Authorization"], "Bearer sentry-tok");
                assert_eq!(headers["Fallback"], "${MISSING_HDR}");
            }
            other => panic!("expected http, got {other:?}"),
        }
    }

    #[test]
    fn shipped_skills_go_to_their_roles_only() {
        const SETTINGS: &str = "dovetail-mcp-skills";
        // The coordinator's working skills.
        const WORKING: [&str; 3] = ["plan-with-me", "review-before-done", "research-report"];
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let cfg = Config::parse(
            "default_mcps = [\"context7\", \"missing\"]\ndefault_skills = [\"mine\"]\n\
             [mcp.context7]\ncommand = \"npx\"\n",
        )
        .unwrap();
        let recipe = Recipe::parse("skills = [\"land-on-main\"]\n").unwrap();
        let resolve = |role, recipe: &Recipe| {
            let at = Path::new("/w");
            resolve_portable_with(role, &cfg, recipe, &paths, at, &|_| None, None)
        };
        let skills = |role, recipe: &Recipe| -> Vec<String> {
            let resolved = resolve(role, recipe).skills;
            resolved.into_iter().map(|s| s.name).collect()
        };

        // Not installed: only what a list names is reported, and only to a role that gets it.
        write_skill(&paths, "mine");
        let count = |role| {
            let warnings = resolve(role, &recipe).warnings;
            warnings.iter().filter(|w| w.contains("skill")).count()
        };
        assert_eq!(count(Role::Slice), 1);
        assert_eq!(count(Role::Coordinator), 0);

        write_skill(&paths, "land-on-main");
        write_skill(&paths, SETTINGS);
        WORKING.iter().for_each(|name| write_skill(&paths, name));
        assert_eq!(skills(Role::Slice, &recipe), ["mine", "land-on-main"]);
        let coordinators = [&[SETTINGS], &WORKING[..], &["mine"]].concat();
        assert_eq!(skills(Role::Coordinator, &recipe), coordinators);
        for role in [Role::EffortLead, Role::SideChat, Role::Ask] {
            assert_eq!(skills(role, &recipe), ["mine"], "{role:?}");
        }

        let off = Recipe::parse("disable_skills = [\"dovetail-mcp-skills\"]\n").unwrap();
        assert_eq!(skills(Role::Coordinator, &off), coordinators[1..]);

        // Home: shipped skills only, no servers, and nothing said about either.
        let home = resolve(Role::Home, &Recipe::default());
        assert_eq!(skills(Role::Home, &Recipe::default()), [SETTINGS]);
        assert!(home.mcps.is_empty());
        assert!(home.warnings.is_empty(), "{:?}", home.warnings);
    }
}
