//! Claude Code launch files (`settings.json`, `mcp.json`) and `ClaudeOptions`.

use std::path::Path;

use dovetail_driver::SessionSpec;
use dovetail_tools::{Role, env};
use serde_json::{Map, Value, json};

use crate::paths::Paths;
use crate::portable::{McpTransport, RESERVED_MCP_NAME};

use super::{
    IDEATE_TOOLS, Launch, allowed_tools, bridge_env, config_dir_denied, shell_quote,
    side_chat_allowed, side_chat_disallowed, sync_skill_symlinks, write_json, write_json_private,
};

pub(super) fn configure(
    paths: &Paths,
    launch: &Launch,
    dir: &Path,
    spec: &mut SessionSpec,
) -> std::io::Result<()> {
    // The hook and the bridge are this app's binary pinned to this app's state: a slice's
    // session may carry `DOVETAIL_*_DIR` for its own dev builds (recipe `[env]`), and they
    // must not follow it.
    let pinned = paths.pinned_env();
    let pin: String = pinned
        .iter()
        .map(|(k, v)| format!("{k}={} ", shell_quote(&v.to_string_lossy())))
        .collect();
    let exe = shell_quote(&launch.exe.to_string_lossy());

    let settings_path = dir.join("settings.json");
    let settings = json!({
        "crossSessionInbound": "accept",
        "permissions": {
            "ask": ["Bash(gh pr merge:*)"],
            "allow": launch.rules.allow,
            "deny": launch.rules.deny,
        },
        "hooks": {
            "WorktreeCreate": [{ "hooks": [{
                "type": "command",
                "command": format!("env {pin}{exe} hook worktree-create"),
                "timeout": 900
            }]}],
            "WorktreeRemove": [{ "hooks": [{
                "type": "command",
                "command": format!("env {pin}{exe} hook worktree-remove"),
                "timeout": 30
            }]}]
        }
    });
    write_json(&settings_path, &settings)?;

    let mcp_path = dir.join("mcp.json");
    let bridge_env: Map<String, Value> = bridge_env(paths, launch)
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    let mut servers = Map::new();
    servers.insert(
        RESERVED_MCP_NAME.into(),
        json!({
            "command": launch.exe,
            "args": ["mcp"],
            "env": Value::Object(bridge_env),
        }),
    );
    for server in &launch.mcps {
        let entry = match &server.transport {
            McpTransport::Stdio { command, args, env } => {
                let env_map: Map<String, Value> = env
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                json!({
                    "command": command,
                    "args": args,
                    "env": Value::Object(env_map),
                })
            }
            McpTransport::Http { url, headers } => {
                let headers_map: Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                json!({
                    "type": "http",
                    "url": url,
                    "headers": Value::Object(headers_map),
                })
            }
            McpTransport::Sse { url, headers } => {
                let headers_map: Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                json!({
                    "type": "sse",
                    "url": url,
                    "headers": Value::Object(headers_map),
                })
            }
        };
        servers.insert(server.name.clone(), entry);
    }
    let mcp = json!({ "mcpServers": Value::Object(servers) });
    write_json_private(&mcp_path, &mcp)?;

    let plugin_dir = dir.join("claude-plugin");
    let plugin_skills = plugin_dir.join("skills");
    if !launch.skills.is_empty() {
        let manifest_dir = plugin_dir.join(".claude-plugin");
        std::fs::create_dir_all(&manifest_dir)?;
        write_json(
            &manifest_dir.join("plugin.json"),
            &json!({
                "name": "dovetail-skills",
                "version": "0.1.0",
                "description": "Dovetail managed skills",
            }),
        )?;
        sync_skill_symlinks(&plugin_skills, &launch.skills)?;
        spec.claude.plugin_dirs.push(plugin_dir);
    } else if plugin_skills.exists() {
        sync_skill_symlinks(&plugin_skills, &[])?;
    }

    spec.claude.settings_path = Some(settings_path);
    spec.claude.mcp_config_path = Some(mcp_path);
    spec.claude.allowed_tools = allowed_tools(&launch.suites);
    if matches!(launch.role, Role::SideChat | Role::Ask | Role::Reviewer) {
        spec.claude.allowed_tools.extend(side_chat_allowed());
    }
    if launch.role == Role::Ideate {
        let web = ["WebSearch", "WebFetch"].map(String::from);
        spec.claude.allowed_tools.extend(web);
        // Only Dovetail's MCP server: another one may read files.
        let flags = ["--tools", IDEATE_TOOLS, "--strict-mcp-config"];
        spec.claude.extra_args.extend(flags.map(String::from));
    }
    // Every role: no file edits under Dovetail's config folder. Side chats, Ask, Home and reviewers also
    // cannot edit anything.
    let mut denied = config_dir_denied(&paths.config);
    if matches!(
        launch.role,
        Role::SideChat | Role::Ask | Role::Home | Role::Reviewer
    ) {
        denied.extend(side_chat_disallowed());
    }
    // Nothing about an idea is settled before the user sends it.
    if launch.role == Role::Ideate {
        let decide = ["core_log_decision", "log_decision"];
        denied.extend(decide.map(|t| format!("mcp__dovetail__{t}")));
    }
    spec.claude
        .extra_args
        .extend(["--disallowedTools".to_string(), denied.join(",")]);
    spec.claude.worktree = launch.worktree.clone();
    spec.env = vec![
        ("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into()),
        // `system/session_state_changed`: Claude Code says when it is idle (task #62).
        ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS".into(), "1".into()),
        (
            "CLAUDE_CODE_TASK_LIST_ID".into(),
            launch.task_list_id.clone(),
        ),
        (env::AGENT_ID.into(), launch.agent_id.clone()),
        // The worktree hook names worktrees and finds the recipe by it (`new-<pid>` before
        // registration: no recipe then).
        (env::PROJECT.into(), launch.project_key.clone()),
    ];
    spec.env.extend(launch.env.iter().cloned());
    // After the recipe's `[env]`, so the profile always wins.
    if let Some(dir) = &launch.claude_config_dir {
        spec.env.retain(|(k, _)| k != "CLAUDE_CONFIG_DIR");
        spec.env.push((
            "CLAUDE_CONFIG_DIR".into(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    Ok(())
}
