//! agy launch files (`agy/settings.json`) and `AgyOptions`.

use std::path::{Path, PathBuf};

use dovetail_driver::{AgyMcpTransport, McpServerSpec, SessionSpec};
use dovetail_tools::env;
use serde_json::json;

use crate::paths::Paths;
use crate::portable::{McpTransport, RESERVED_MCP_NAME, ResolvedSkill};

use super::{Launch, bridge_env, dovetail_tool_names, write_json};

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
    copy_skills(&skills_root, &launch.skills, warnings)?;
    if !launch.skills.is_empty() {
        spec.add_dirs.push(skills_root);
    }
    spec.env = vec![
        (env::AGENT_ID.into(), launch.agent_id.clone()),
        (env::PROJECT.into(), launch.project_key.clone()),
    ];
    spec.env.extend(launch.env.iter().cloned());
    Ok(())
}

/// Replaces `skills_root` (the agent's own `<run_dir>/agy-skills`) with a fresh copy of each skill
/// in `.agents/skills/<name>`. Copies, because agy ignores a linked skill folder
/// (docs/spikes/mcp-skills.md); fresh ones, so a changed or removed skill, or a link from an
/// earlier version, never outlives a launch. A skill that cannot be copied is a warning.
fn copy_skills(
    skills_root: &Path,
    skills: &[ResolvedSkill],
    warnings: &mut Vec<String>,
) -> std::io::Result<()> {
    // Removes links themselves, never what they point at.
    match std::fs::remove_dir_all(skills_root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if skills.is_empty() {
        return Ok(());
    }
    let skills_dir = skills_root.join(".agents").join("skills");
    std::fs::create_dir_all(&skills_dir)?;
    for skill in skills {
        let to = skills_dir.join(&skill.name);
        if let Err(e) = copy_dir(&skill.dir, &to, &mut Vec::new()) {
            warnings.push(format!(
                "skill {:?} could not be copied for agy; skipped: {e}",
                skill.name
            ));
            // Half a skill is worse than none.
            if to.exists() {
                std::fs::remove_dir_all(&to)?;
            }
        }
    }
    Ok(())
}

/// Copies the files and folders of `from` into the new folder `to`, following links; `.git` is
/// left out. `parents` holds the real folders being copied, so a link back up ends there.
fn copy_dir(from: &Path, to: &Path, parents: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let real = from.canonicalize()?;
    if parents.contains(&real) {
        return Ok(());
    }
    std::fs::create_dir(to)?;
    parents.push(real);
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let (source, dest) = (entry.path(), to.join(entry.file_name()));
        let kind = std::fs::metadata(&source)?;
        if kind.is_dir() {
            copy_dir(&source, &dest, parents)?;
        } else if kind.is_file() {
            std::fs::copy(&source, &dest)?;
        }
    }
    parents.pop();
    Ok(())
}
