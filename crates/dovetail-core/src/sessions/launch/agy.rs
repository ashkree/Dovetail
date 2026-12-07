//! agy launch files (`agy/settings.json`) and `AgyOptions`.

use std::path::Path;

use dovetail_driver::{AgyMcpTransport, McpServerSpec, SessionSpec};
use dovetail_tools::env;
use serde_json::json;

use crate::paths::Paths;
use crate::portable::{McpTransport, RESERVED_MCP_NAME};

use super::{Launch, bridge_env, dovetail_tool_names, sync_skill_symlinks, write_json};

pub(super) fn configure(
    paths: &Paths,
    launch: &Launch,
    dir: &Path,
    spec: &mut SessionSpec,
    warnings: &mut Vec<String>,
) -> std::io::Result<()> {
    let agy_dir = dir.join("agy");
    std::fs::create_dir_all(&agy_dir)?;
    write_json(
        &agy_dir.join("settings.json"),
        &json!({ "toolPermission": "request-review" }),
    )?;
    spec.agy.settings_dir = Some(agy_dir);
    spec.agy.mcp_servers = vec![McpServerSpec {
        name: RESERVED_MCP_NAME.into(),
        transport: AgyMcpTransport::Stdio {
            command: launch.exe.clone(),
            args: vec!["mcp".into()],
            env: bridge_env(paths, launch),
        },
    }];
    for server in &launch.mcps {
        match &server.transport {
            McpTransport::Stdio { command, args, env } => {
                spec.agy.mcp_servers.push(McpServerSpec {
                    name: server.name.clone(),
                    transport: AgyMcpTransport::Stdio {
                        command: command.clone(),
                        args: args.clone(),
                        env: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    },
                });
            }
            McpTransport::Http { url, headers } => {
                spec.agy.mcp_servers.push(McpServerSpec {
                    name: server.name.clone(),
                    transport: AgyMcpTransport::Http {
                        url: url.clone(),
                        headers: headers
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    },
                });
            }
            McpTransport::Sse { .. } => {
                warnings.push(format!(
                    "MCP server {:?} uses legacy SSE transport, which agy does not support; skipped",
                    server.name
                ));
            }
        }
    }
    spec.agy.allowed_tools = dovetail_tool_names(&launch.suites)
        .map(|name| format!("mcp_dovetail_{name}"))
        .collect();
    let skills_root = dir.join("agy-skills");
    let skills_dir = skills_root.join(".agents").join("skills");
    if !launch.skills.is_empty() {
        sync_skill_symlinks(&skills_dir, &launch.skills)?;
        spec.add_dirs.push(skills_root);
    } else if skills_dir.exists() {
        sync_skill_symlinks(&skills_dir, &[])?;
    }
    spec.env = vec![
        (env::AGENT_ID.into(), launch.agent_id.clone()),
        (env::PROJECT.into(), launch.project_key.clone()),
    ];
    spec.env.extend(launch.env.iter().cloned());
    Ok(())
}
