//! Launch settings: everything a session gets is passed as flags and files outside the repo
//! (plan §4). Generated driver files go in `Paths::run_dir`.
//!
//! - Claude Code (`claude`): `--settings` (`WorktreeCreate`/`WorktreeRemove` hooks,
//!   `crossSessionInbound: accept`, `gh pr merge` ask rule), `--mcp-config`, `--allowedTools`,
//!   `--append-system-prompt-file`, side-chat `--permission-mode dontAsk` + `--disallowedTools`,
//!   and `CLAUDE_*` / `CLAUDE_CONFIG_DIR` environment.
//! - agy (`agy`): `--cli_dir_name` holding `settings.json` (`{"toolPermission":"request-review"}`),
//!   inline `mcpServers` in `session/new`, `mcp_dovetail_*` pre-allowed in the driver,
//!   `_meta.antigravity.systemPrompt.append`, and `DontAsk` for side chats.
//!
//! Never bare mode: it disables the messaging socket.

mod agy;
mod claude;

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use dovetail_api::agents::model::DriverKind;
use dovetail_driver::{PermissionMode as CliMode, SessionSpec};
use dovetail_tools::{Role, Suite, env, tools_in};

use crate::paths::{Paths, home_dir};
use crate::portable::{NamedMcpServer, ResolvedSkill};

/// Records each session's stream in the fixture format next to its launch files, for capturing
/// new fixtures in live checks. Off unless set to `1`.
pub const RECORD_ENV: &str = "DOVETAIL_RECORD_STREAMS";

/// The Bash commands a side chat may run, each with any arguments: they read and never write.
/// In `dontAsk` mode every other command is denied without asking (decided 2026-11-11).
/// `cargo tree` and `cargo metadata` are allowed only with `--locked` (they could otherwise
/// rewrite `Cargo.lock` or fetch), so a call that leaves it out is denied.
pub const SIDE_CHAT_BASH: &[&str] = &[
    "git log",
    "git show",
    "git diff",
    "git status",
    "git blame",
    "rg",
    "grep",
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "find",
    "cargo tree --locked",
    "cargo metadata --locked",
];

/// Options of [`SIDE_CHAT_BASH`] commands that write files or run other commands, denied even
/// though the command's prefix is allowed (deny rules win over allow rules). `*` matches any
/// text, spaces included.
pub const SIDE_CHAT_BASH_DENY: &[&str] = &[
    "find *-exec*",
    "find *-ok*",
    "find *-delete*",
    "find *-fprint*",
    "find *-fls*",
    "rg *--pre*",
    "git *--output*",
];

/// Tools a side chat never gets: it cannot change files.
pub const SIDE_CHAT_DENIED_TOOLS: &[&str] = &["Edit", "Write", "NotebookEdit"];

/// The built-in tools of an idea's chat. Without a shell or subagents nothing goes around its
/// file rules (`docs/spikes/ideate-folder.md`).
pub const IDEATE_TOOLS: &str = "Read,Grep,Glob,Write,Edit,WebSearch,WebFetch";

/// The `--allowedTools` a side chat adds to its role's: the web, and the read-only Bash
/// commands as `Bash(<command> *)`, which also matches the bare command.
pub fn side_chat_allowed() -> Vec<String> {
    ["WebSearch", "WebFetch"]
        .into_iter()
        .map(String::from)
        .chain(SIDE_CHAT_BASH.iter().map(|c| format!("Bash({c} *)")))
        .collect()
}

/// The `--disallowedTools` of a side chat.
pub fn side_chat_disallowed() -> Vec<String> {
    SIDE_CHAT_DENIED_TOOLS
        .iter()
        .map(|t| (*t).to_string())
        .chain(SIDE_CHAT_BASH_DENY.iter().map(|c| format!("Bash({c})")))
        .collect()
}

/// The `--disallowedTools` rules that keep every session from editing Dovetail's config folder
/// (`config.toml`, roles, recipes, skills): `Edit` and `Write` on everything under it (task
/// #59). A path rule needs the `//` prefix for an absolute path. Bash is not covered (a command
/// cannot be matched against a path); config.toml's sensitive settings are held for the user's
/// approval when they change, whoever changed them.
pub fn config_dir_denied(config_dir: &Path) -> Vec<String> {
    let mut dirs = vec![config_dir.to_path_buf()];
    if let Ok(real) = config_dir.canonicalize()
        && real != config_dir
    {
        dirs.push(real);
    }
    dirs.iter()
        .flat_map(|dir| {
            let dir = dir.to_string_lossy();
            let dir = dir.trim_end_matches('/');
            ["Edit", "Write"].map(|tool| format!("{tool}(/{dir}/**)"))
        })
        .collect()
}

/// What a launch needs to know about the session.
#[derive(Debug, Clone)]
pub struct Launch {
    /// Project id, or the app's key for an unregistered folder.
    pub project_key: String,
    /// Agent id, also the run directory's name.
    pub agent_id: String,
    /// Display name, `--name`, and the name other sessions message it by.
    pub name: String,
    /// Its role prompt and permission rules.
    pub role: Role,
    /// The installed role prompt to read instead of the role's own: a tangent has side chats'
    /// role and rules but its own prompt, `tangent` (ADR 0017).
    pub prompt: Option<&'static str>,
    /// The tool suites it gets (`config.toml` `[suites]`, ADR 0016).
    pub suites: Vec<Suite>,
    /// The session id (Dovetail's `--session-id` for Claude Code, or agy's conversation id on resume).
    pub session_id: String,
    /// Resume the session instead of creating it.
    pub resume: bool,
    /// Working directory.
    pub cwd: PathBuf,
    /// `--worktree <name>`, for a new slice in a git project (Claude Code only).
    pub worktree: Option<String>,
    /// `--add-dir` / `additionalDirectories`: the repos of a session in the coordinator's folder (ADR 0021).
    pub add_dirs: Vec<PathBuf>,
    /// Starting permission mode.
    pub mode: CliMode,
    /// `CLAUDE_CODE_TASK_LIST_ID`.
    pub task_list_id: String,
    /// The app's socket, for the MCP bridge.
    pub socket: PathBuf,
    /// The `dovetail` binary, for the hook and the bridge.
    pub exe: PathBuf,
    /// `--model` / model family.
    pub model: Option<String>,
    /// `--effort` / thought level.
    pub effort: Option<dovetail_api::agents::model::ReasoningEffort>,
    /// Extra environment (a slice's recipe `[env]`).
    pub env: Vec<(String, String)>,
    /// `CLAUDE_CONFIG_DIR`: the project's profile folder; `None` to inherit Dovetail's own.
    pub claude_config_dir: Option<PathBuf>,
    /// Portable MCP servers resolved for this session (task #41).
    pub mcps: Vec<NamedMcpServer>,
    /// Portable skills resolved for this session (task #41).
    pub skills: Vec<ResolvedSkill>,
    /// Optional dynamic context appended after the role prompt file (e.g. Home's launch `$PWD`).
    pub extra_system_prompt: Option<String>,
    /// Permission rules for the project's notes (Claude Code only).
    pub rules: crate::agents::ideas::Rules,
}

/// Writes the launch files for `driver` and returns the spec along with any driver-specific
/// non-fatal warnings (such as an MCP server transport unsupported by `driver`). The role prompt
/// is passed only if installed.
pub fn spec(
    paths: &Paths,
    launch: &Launch,
    driver: DriverKind,
) -> std::io::Result<(SessionSpec, Vec<String>)> {
    let dir = paths.run_dir(&launch.project_key, &launch.agent_id);
    std::fs::create_dir_all(&dir)?;

    let role_prompt = paths.role_prompt(launch.prompt.unwrap_or(launch.role.as_str()));
    let mut spec = SessionSpec::new(launch.session_id.clone(), launch.cwd.clone());
    spec.resume = launch.resume;
    spec.name = Some(launch.name.clone());
    spec.model = launch.model.clone();
    spec.effort = launch.effort;
    // A side chat, Ask, Home or a reviewer reads and inspects; it never edits. In `dontAsk` mode anything
    // not allowed is denied without asking (decided 2026-11-11).
    spec.permission_mode = if matches!(
        launch.role,
        Role::SideChat | Role::Ask | Role::Home | Role::Reviewer | Role::Ideate
    ) {
        CliMode::DontAsk
    } else {
        launch.mode
    };
    spec.append_system_prompt_file = match &launch.extra_system_prompt {
        Some(extra) if !extra.trim().is_empty() => {
            let mut combined = if role_prompt.exists() {
                std::fs::read_to_string(&role_prompt)?
            } else {
                String::new()
            };
            if !combined.is_empty() && !combined.ends_with('\n') {
                combined.push('\n');
            }
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(extra);
            let combined_path = dir.join("system-prompt.md");
            std::fs::write(&combined_path, combined)?;
            Some(combined_path)
        }
        _ => role_prompt.exists().then_some(role_prompt),
    };
    spec.add_dirs = launch.add_dirs.clone();
    if std::env::var(RECORD_ENV).is_ok_and(|v| v == "1") {
        spec.log_path = Some(dir.join(format!("stream-{}.ndjson", crate::storage::now_ms())));
    }

    let mut warnings = Vec::new();
    match driver {
        DriverKind::Claude => claude::configure(paths, launch, &dir, &mut spec)?,
        DriverKind::Agy => agy::configure(paths, launch, &dir, &mut spec, &mut warnings)?,
    }
    Ok((spec, warnings))
}

/// Raw Dovetail MCP tool names in `suites`: new names first, then old aliases for one release
/// (ADR 0016).
pub(super) fn dovetail_tool_names(suites: &[Suite]) -> impl Iterator<Item = &'static str> {
    let specs = || tools_in(suites);
    specs()
        .map(|t| t.name)
        .chain(specs().filter_map(|t| t.old_name))
}

/// Dovetail's tools in `suites` as Claude Code names them, plus native messaging. Old names are
/// allowed too for one release, so a resumed conversation that calls one still works (ADR 0016).
pub fn allowed_tools(suites: &[Suite]) -> Vec<String> {
    let mut tools: Vec<String> = dovetail_tool_names(suites)
        .map(|name| format!("mcp__dovetail__{name}"))
        .collect();
    tools.push("SendMessage".into());
    tools.push("ListAgents".into());
    tools
}

/// Environment pairs passed to the `dovetail mcp` bridge process under any driver.
pub(super) fn bridge_env(paths: &Paths, launch: &Launch) -> Vec<(String, String)> {
    let mut pairs = vec![
        (env::AGENT_ID.into(), launch.agent_id.clone()),
        (
            env::SOCKET.into(),
            launch.socket.to_string_lossy().into_owned(),
        ),
        (env::ROLE.into(), launch.role.as_str().into()),
        (env::SUITES.into(), Suite::join(&launch.suites)),
    ];
    for (k, v) in paths.pinned_env() {
        pairs.push((k.into(), v.to_string_lossy().into_owned()));
    }
    pairs
}

/// Where Claude Code files a session's transcript: `<claude home>/projects/<cwd with every
/// character but letters and digits turned into '-'>/<session id>.jsonl` (spike S4: under the
/// worktree for a slice). The home is the session's profile folder (ADR 0009), by default
/// `$CLAUDE_CONFIG_DIR` or `~/.claude`.
pub fn transcript_path(home: &Path, cwd: &Path, session_id: &str) -> PathBuf {
    claude_project_folder(home, cwd).join(format!("{session_id}.jsonl"))
}

/// The folder Claude Code files every session started in `cwd` under (transcripts, memory):
/// `<claude home>/projects/<cwd with every character but letters and digits turned into '-'>`.
/// The one place the encoding lives.
pub fn claude_project_folder(home: &Path, cwd: &Path) -> PathBuf {
    let encoded: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    home.join("projects").join(encoded)
}

/// Where agy keeps a conversation's store: `~/.gemini/antigravity-cli/conversations/<id>.db`.
/// Dovetail never reads it, but records it so `:fresh` and switch notices can name it.
pub fn agy_transcript_path(session_id: &str) -> PathBuf {
    home_dir()
        .join(".gemini/antigravity-cli/conversations")
        .join(format!("{session_id}.db"))
}

/// Synchronizes symlinks in `skills_dir` to match `skills`: removes any existing symlinks
/// (including stale or broken ones from prior launches) and creates `<skills_dir>/<name> -> dir`
/// for each skill.
pub fn sync_skill_symlinks(skills_dir: &Path, skills: &[ResolvedSkill]) -> std::io::Result<()> {
    std::fs::create_dir_all(skills_dir)?;
    for entry in std::fs::read_dir(skills_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() {
            std::fs::remove_file(entry.path())?;
        }
    }
    for skill in skills {
        symlink(&skill.dir, skills_dir.join(&skill.name))?;
    }
    Ok(())
}

/// Single-quotes a word for `sh`.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn write_json(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

/// Writes JSON with mode `0600` (for `mcp.json`, which may contain expanded API keys or headers).
fn write_json_private(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // Ensure pre-existing files from earlier launches are also tightened to 0600.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcripts_are_filed_under_the_encoded_cwd() {
        let path = transcript_path(
            Path::new("/p/maveron"),
            Path::new("/tmp/dovetail-spikes/driver/repo"),
            "abc",
        );
        assert_eq!(
            path,
            Path::new("/p/maveron/projects/-tmp-dovetail-spikes-driver-repo/abc.jsonl")
        );
    }

    #[test]
    fn agy_transcripts_are_under_gemini_conversations() {
        let path = agy_transcript_path("conv-123");
        assert!(path.ends_with(".gemini/antigravity-cli/conversations/conv-123.db"));
    }

    #[test]
    fn side_chats_allow_only_read_only_bash() {
        let allowed = side_chat_allowed();
        for rule in [
            "Bash(git log *)",
            "Bash(git show *)",
            "Bash(git diff *)",
            "Bash(git status *)",
            "Bash(git blame *)",
            "Bash(rg *)",
            "Bash(grep *)",
            "Bash(ls *)",
            "Bash(cat *)",
            "Bash(head *)",
            "Bash(tail *)",
            "Bash(wc *)",
            "Bash(find *)",
            "Bash(cargo tree --locked *)",
            "Bash(cargo metadata --locked *)",
            "WebSearch",
            "WebFetch",
        ] {
            assert!(allowed.contains(&rule.to_string()), "{rule}");
        }
        assert_eq!(allowed.len(), 17, "nothing else is allowed: {allowed:?}");
        // Without `--locked` they could rewrite the lockfile or fetch.
        for bare in ["Bash(cargo tree *)", "Bash(cargo metadata *)"] {
            assert!(!allowed.contains(&bare.to_string()), "{bare}");
        }
        let denied = side_chat_disallowed();
        for rule in [
            "Edit",
            "Write",
            "NotebookEdit",
            "Bash(find *-exec*)",
            "Bash(find *-delete*)",
            "Bash(rg *--pre*)",
            "Bash(git *--output*)",
        ] {
            assert!(denied.contains(&rule.to_string()), "{rule}");
        }
    }

    /// Every role gets exactly its suites' tools, new names first, then the old ones (M20).
    #[test]
    fn roles_get_exactly_their_suites() {
        let names = |role: Role| -> Vec<String> {
            allowed_tools(role.default_suites())
                .into_iter()
                .map(|t| t.trim_start_matches("mcp__dovetail__").to_owned())
                .collect()
        };
        let core = [
            "core_ask_user",
            "core_add_option",
            "core_withdraw_question",
            "core_report_status",
            "core_log_decision",
        ];
        let core_old = ["ask_user", "report_status", "log_decision"];
        let messaging = ["SendMessage", "ListAgents"];
        let side_chat: Vec<&str> = [&core[..], &core_old, &messaging].concat();
        assert_eq!(names(Role::SideChat), side_chat);
        let slice: Vec<&str> = [
            &core[..],
            &[
                "coordination_report",
                "coordination_claim_criterion",
                "coordination_finish_stage",
                "design_declare_variants",
            ],
            &core_old,
            &messaging,
        ]
        .concat();
        assert_eq!(names(Role::Slice), slice);
        let coordinator: Vec<&str> = [
            &core[..],
            &[
                "tasks_create",
                "tasks_list",
                "tasks_get",
                "tasks_update",
                "tasks_archive",
                "tasks_propose_done",
                "efforts_list",
                "efforts_create",
                "efforts_update",
                "efforts_add_criterion",
                "efforts_update_criterion",
                "efforts_remove_criterion",
                "efforts_set_where_was_i",
                "efforts_propose_close",
                "efforts_propose_plan",
                "project_start_slice",
                "project_archive_slice",
                "project_add",
                "areas_list",
                "areas_create",
                "areas_update",
                "areas_close",
                "areas_start_job",
                "areas_decide_job",
                "research_start_round",
                "research_write_report",
                "research_propose",
                "research_get",
                "coordination_report",
                "coordination_claim_criterion",
                "coordination_finish_stage",
                "canvas_add_block",
                "canvas_add_card",
                "canvas_link_cards",
                "canvas_remove_card",
                "canvas_move_card",
                "design_declare_variants",
                "config_propose",
            ],
            &core_old,
            &[
                "create_task",
                "list_tasks",
                "get_task",
                "update_task",
                "archive_task",
                "start_slice",
                "archive_slice",
                "add_project",
            ],
            &messaging,
        ]
        .concat();
        assert_eq!(names(Role::Coordinator), coordinator);
        let home: Vec<&str> = [
            &core[..],
            &[
                "home_list_projects",
                "home_project_summary",
                "home_open_project",
                "home_create_project",
                "config_propose",
            ],
            &core_old,
            &messaging,
        ]
        .concat();
        assert_eq!(names(Role::Home), home);
    }

    /// Every role's Claude Code launch denies `Edit` and `Write` under Dovetail's config folder
    /// (task #59); agy has no per-path rule to give (its settings hold only `toolPermission`).
    #[test]
    fn every_role_is_denied_edits_under_the_config_folder() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        std::fs::create_dir_all(paths.config.join("roles")).unwrap();
        let config = paths.config.to_string_lossy().into_owned();
        for role in [
            Role::Coordinator,
            Role::EffortLead,
            Role::Slice,
            Role::SideChat,
            Role::Home,
        ] {
            std::fs::write(paths.role_prompt(role.as_str()), "x").unwrap();
            let launch = Launch {
                project_key: "proj".into(),
                agent_id: "a".into(),
                name: "proj.a".into(),
                role,
                prompt: None,
                suites: role.default_suites().to_vec(),
                session_id: "s1".into(),
                resume: false,
                cwd: dir.path().join("home"),
                worktree: None,
                add_dirs: Vec::new(),
                mode: CliMode::Auto,
                task_list_id: "tl".into(),
                socket: paths.socket("proj"),
                exe: PathBuf::from("/usr/bin/dovetail"),
                model: None,
                effort: None,
                env: Vec::new(),
                claude_config_dir: None,
                mcps: Vec::new(),
                skills: Vec::new(),
                extra_system_prompt: None,
                rules: Default::default(),
            };
            let (s, _) = spec(&paths, &launch, DriverKind::Claude).unwrap();
            let denied = s
                .claude
                .extra_args
                .windows(2)
                .find(|w| w[0] == "--disallowedTools")
                .map(|w| w[1].clone())
                .unwrap_or_else(|| panic!("{role:?}: no --disallowedTools"));
            for tool in ["Edit", "Write"] {
                let rule = format!("{tool}(/{config}/**)");
                assert!(denied.split(',').any(|r| r == rule), "{role:?}: {denied}");
            }
        }
    }

    #[test]
    fn agy_spec_writes_settings_folder_and_inline_mcp() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        std::fs::create_dir_all(paths.config.join("roles")).unwrap();
        let prompt = paths.role_prompt("coordinator");
        std::fs::write(&prompt, "lead").unwrap();

        let launch = Launch {
            project_key: "proj".into(),
            agent_id: "coordinator".into(),
            name: "proj.coordinator".into(),
            role: Role::Coordinator,
            prompt: None,
            suites: Role::Coordinator.default_suites().to_vec(),
            session_id: "s1".into(),
            resume: false,
            cwd: dir.path().join("home"),
            worktree: Some("ignored".into()),
            add_dirs: vec![dir.path().join("repo")],
            mode: CliMode::Auto,
            task_list_id: "tl".into(),
            socket: paths.socket("proj"),
            exe: PathBuf::from("/usr/bin/dovetail"),
            model: Some("gemini-3.8-flash".into()),
            effort: Some(dovetail_api::agents::model::ReasoningEffort::Low),
            env: vec![("CUSTOM".into(), "1".into())],
            claude_config_dir: Some(dir.path().join("claude-profile")),
            mcps: Vec::new(),
            skills: Vec::new(),
            extra_system_prompt: None,
            rules: Default::default(),
        };

        let (s, warnings) = spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let settings_dir = s.agy.settings_dir.as_ref().expect("settings_dir");
        assert_eq!(
            settings_dir,
            &paths.run_dir("proj", "coordinator").join("agy")
        );
        let settings: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(settings_dir.join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            settings,
            serde_json::json!({"toolPermission": "request-review"})
        );
        assert_eq!(s.agy.mcp_servers.len(), 1);
        assert_eq!(s.agy.mcp_servers[0].name, "dovetail");
        match &s.agy.mcp_servers[0].transport {
            dovetail_driver::AgyMcpTransport::Stdio { command, args, env } => {
                assert_eq!(command, &PathBuf::from("/usr/bin/dovetail"));
                assert_eq!(args, &vec!["mcp".to_string()]);
                assert!(env.contains(&(env::AGENT_ID.into(), "coordinator".into())));
            }
            other => panic!("expected stdio, got {other:?}"),
        }
        assert!(
            s.agy
                .allowed_tools
                .contains(&"mcp_dovetail_core_report_status".into())
        );
        assert!(!s.agy.allowed_tools.iter().any(|t| t.contains("__")));
        assert_eq!(s.append_system_prompt_file, Some(prompt));
        assert_eq!(s.claude.worktree, None);
        assert!(!s.env.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"));
        assert!(s.env.contains(&("CUSTOM".into(), "1".into())));

        // Side chats get DontAsk.
        let mut side = launch;
        side.role = Role::SideChat;
        let (side_spec, _) = spec(&paths, &side, DriverKind::Agy).unwrap();
        assert_eq!(side_spec.permission_mode, CliMode::DontAsk);
    }

    fn base_launch(paths: &Paths, dir: &Path) -> Launch {
        Launch {
            project_key: "proj".into(),
            agent_id: "coordinator".into(),
            name: "proj.coordinator".into(),
            role: Role::Coordinator,
            prompt: None,
            suites: Role::Coordinator.default_suites().to_vec(),
            session_id: "s1".into(),
            resume: false,
            cwd: dir.join("home"),
            worktree: None,
            add_dirs: vec![dir.join("repo")],
            mode: CliMode::Auto,
            task_list_id: "tl".into(),
            socket: paths.socket("proj"),
            exe: PathBuf::from("/usr/bin/dovetail"),
            model: None,
            effort: None,
            env: Vec::new(),
            claude_config_dir: None,
            mcps: Vec::new(),
            skills: Vec::new(),
            extra_system_prompt: None,
            rules: Default::default(),
        }
    }

    fn sample_mcps() -> Vec<NamedMcpServer> {
        use crate::portable::McpTransport;
        use std::collections::BTreeMap;
        vec![
            NamedMcpServer {
                name: "context7".into(),
                transport: McpTransport::Stdio {
                    command: PathBuf::from("npx"),
                    args: vec!["-y".into(), "@upstash/context7-mcp".into()],
                    env: BTreeMap::from([("API_KEY".into(), "k1".into())]),
                },
            },
            NamedMcpServer {
                name: "sentry".into(),
                transport: McpTransport::Http {
                    url: "https://mcp.sentry.dev/mcp".into(),
                    headers: BTreeMap::from([("Authorization".into(), "Bearer tok".into())]),
                },
            },
            NamedMcpServer {
                name: "legacy".into(),
                transport: McpTransport::Sse {
                    url: "https://example.com/sse".into(),
                    headers: BTreeMap::from([("X-Key".into(), "k2".into())]),
                },
            },
        ]
    }

    fn create_skill(paths: &Paths, name: &str) -> ResolvedSkill {
        let dir = paths.skill(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        ResolvedSkill {
            name: name.into(),
            dir,
        }
    }

    #[test]
    fn claude_writes_private_mcp_json_and_plugin_dir_with_stale_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let s1 = create_skill(&paths, "code-review");
        let s2 = create_skill(&paths, "rust-review");

        // Pre-create mcp.json with overly broad mode 0644 to verify it is tightened to 0600.
        let run_dir = paths.run_dir("proj", "coordinator");
        std::fs::create_dir_all(&run_dir).unwrap();
        let mcp_path = run_dir.join("mcp.json");
        std::fs::write(&mcp_path, "{}").unwrap();
        std::fs::set_permissions(&mcp_path, std::fs::Permissions::from_mode(0o644)).unwrap();

        let mut launch = base_launch(&paths, dir.path());
        launch.mcps = sample_mcps();
        launch.skills = vec![s1.clone(), s2.clone()];

        let (s, warnings) = spec(&paths, &launch, DriverKind::Claude).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");

        // Mode 0600 on mcp.json.
        let mode = std::fs::metadata(&mcp_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "mcp.json must be 0600, got {mode:o}");

        let mcp: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&mcp_path).unwrap()).unwrap();
        let servers = mcp["mcpServers"].as_object().unwrap();
        assert!(servers.contains_key("dovetail"));
        assert_eq!(servers["context7"]["command"], "npx");
        assert_eq!(servers["context7"]["env"]["API_KEY"], "k1");
        assert_eq!(servers["sentry"]["type"], "http");
        assert_eq!(servers["sentry"]["url"], "https://mcp.sentry.dev/mcp");
        assert_eq!(servers["sentry"]["headers"]["Authorization"], "Bearer tok");
        assert_eq!(servers["legacy"]["type"], "sse");
        assert_eq!(servers["legacy"]["headers"]["X-Key"], "k2");

        // Plugin manifest + skill symlinks + --plugin-dir.
        let plugin_dir = run_dir.join("claude-plugin");
        assert_eq!(s.claude.plugin_dirs, vec![plugin_dir.clone()]);
        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(plugin_dir.join(".claude-plugin/plugin.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["name"], "dovetail-skills");
        assert_eq!(
            std::fs::read_link(plugin_dir.join("skills/code-review")).unwrap(),
            s1.dir
        );
        assert_eq!(
            std::fs::read_link(plugin_dir.join("skills/rust-review")).unwrap(),
            s2.dir
        );

        // Re-launch with only rust-review removes the stale code-review symlink.
        launch.skills = vec![s2.clone()];
        let (s, _) = spec(&paths, &launch, DriverKind::Claude).unwrap();
        assert_eq!(s.claude.plugin_dirs, vec![plugin_dir.clone()]);
        assert!(!plugin_dir.join("skills/code-review").exists());
        assert_eq!(
            std::fs::read_link(plugin_dir.join("skills/rust-review")).unwrap(),
            s2.dir
        );

        // Re-launch with no skills drops --plugin-dir and clears remaining symlinks.
        launch.skills.clear();
        let (s, _) = spec(&paths, &launch, DriverKind::Claude).unwrap();
        assert!(s.claude.plugin_dirs.is_empty());
        assert!(!plugin_dir.join("skills/rust-review").exists());
    }

    #[test]
    fn agy_translates_stdio_http_skips_sse_and_materializes_skills() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let s1 = create_skill(&paths, "code-review");
        let s2 = create_skill(&paths, "rust-review");

        let mut launch = base_launch(&paths, dir.path());
        launch.mcps = sample_mcps();
        launch.skills = vec![s1.clone(), s2.clone()];

        let (s, warnings) = spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("legacy") && warnings[0].contains("SSE"));

        // dovetail + context7 (stdio) + sentry (http); legacy (sse) skipped.
        let names: Vec<&str> = s.agy.mcp_servers.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["dovetail", "context7", "sentry"]);
        assert!(matches!(
            &s.agy.mcp_servers[1].transport,
            dovetail_driver::AgyMcpTransport::Stdio { command, .. } if command == Path::new("npx")
        ));
        assert!(matches!(
            &s.agy.mcp_servers[2].transport,
            dovetail_driver::AgyMcpTransport::Http { url, .. } if url == "https://mcp.sentry.dev/mcp"
        ));
        // allowed_tools stays restricted to mcp_dovetail_*.
        assert!(
            s.agy
                .allowed_tools
                .iter()
                .all(|t| t.starts_with("mcp_dovetail_"))
        );

        // Skills copied under agy-skills/.agents/skills/ and added to add_dirs.
        let skills_root = paths.run_dir("proj", "coordinator").join("agy-skills");
        assert!(s.add_dirs.contains(&skills_root));
        for skill in [&s1, &s2] {
            let copy = skills_root.join(".agents/skills").join(&skill.name);
            assert!(!copy.is_symlink(), "agy ignores a linked skill");
            assert_eq!(
                std::fs::read(copy.join("SKILL.md")).unwrap(),
                std::fs::read(skill.dir.join("SKILL.md")).unwrap()
            );
        }
    }

    #[test]
    fn agy_skill_copies_follow_the_library_at_every_launch() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        let kept = create_skill(&paths, "kept");
        let dropped = create_skill(&paths, "dropped");
        std::fs::create_dir(kept.dir.join("scripts")).unwrap();
        std::fs::write(kept.dir.join("scripts/old.sh"), "old").unwrap();
        // A link back up must not copy for ever.
        symlink(&kept.dir, kept.dir.join("scripts/up")).unwrap();

        // What an earlier version left: links into the library.
        let skills_root = paths.run_dir("proj", "coordinator").join("agy-skills");
        let copies = skills_root.join(".agents/skills");
        std::fs::create_dir_all(&copies).unwrap();
        symlink(&kept.dir, copies.join("kept")).unwrap();
        symlink(&dropped.dir, copies.join("dropped")).unwrap();

        let mut launch = base_launch(&paths, dir.path());
        launch.skills = vec![kept.clone(), dropped.clone()];
        let (_, warnings) = spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!copies.join("kept").is_symlink());
        assert!(copies.join("kept/scripts/old.sh").is_file());

        // A changed file, a removed file and a removed skill.
        std::fs::write(kept.dir.join("SKILL.md"), "changed").unwrap();
        std::fs::remove_file(kept.dir.join("scripts/old.sh")).unwrap();
        launch.skills = vec![kept.clone()];
        spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert_eq!(
            std::fs::read_to_string(copies.join("kept/SKILL.md")).unwrap(),
            "changed"
        );
        assert!(!copies.join("kept/scripts/old.sh").exists());
        assert!(!copies.join("dropped").exists());

        // A skill that cannot be copied is skipped with a warning.
        symlink("/nonexistent", dropped.dir.join("broken")).unwrap();
        launch.skills = vec![kept.clone(), dropped.clone()];
        let (_, warnings) = spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("dropped"));
        assert!(copies.join("kept/SKILL.md").exists());
        assert!(!copies.join("dropped").exists());

        // No skills: no folder, and the library is untouched throughout.
        launch.skills.clear();
        let (s, _) = spec(&paths, &launch, DriverKind::Agy).unwrap();
        assert!(!s.add_dirs.contains(&skills_root));
        assert!(!skills_root.exists());
        assert!(kept.dir.join("SKILL.md").exists() && dropped.dir.join("SKILL.md").exists());
    }
}
