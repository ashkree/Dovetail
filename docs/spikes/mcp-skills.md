# Portable MCPs and skills discovery (Claude Code & `agy`)

**Status:** local verification run 2026-12-03 against Claude Code `2.1.325` and `agy` `1.5.22` (ACP server `1.5.22`), task #73 Phase 1. No paid LLM turns were run; a runnable script with `--live` probes is in [`spikes/mcp-skills/run.sh`](../../spikes/mcp-skills/run.sh) for optional live confirmation in `/tmp/dovetail-spikes/mcp-skills/`.

## Live result, 2026-12-25

Run against Claude Code `2.1.355` and `agy` `1.6.4`, for step 0 of [Dovetail's own skills](../plan/dovetail-skills.md). It settles the live check items below.

| Question | Answer |
| --- | --- |
| Does `agy` see a skill handed over in `additionalDirectories`? | **Only a real copy. It ignores a linked skill folder**, and Dovetail makes links (`sync_skill_symlinks`). So no `agy` session has seen a Dovetail skill this way |
| Does it use the skill? | Yes, with a copy: it read `SKILL.md` and gave the random word in it, without asking for permission. The skill was still listed after `session/resume` |
| With no skill, does it follow the prompt's fallback? | Yes |
| May a read-only Claude session (`dontAsk`) use a skill? | Yes, linked and with no allow rule. It is listed as `dovetail-skills:<name>` |
| Does `agy acp` take an HTTP MCP server? | Yes: it now reports `mcpCapabilities.http`, and it connected to a local test server |

What `agy` noticed, from twelve ways of handing it over (no chats: it names its skills when a session opens):

| Where | Copy | Link | `skills.json` |
| --- | --- | --- | --- |
| `.agents/` in the project | Found | No | No |
| `.agents/` in a folder from `additionalDirectories` | Found | No | No |
| `.agents/` in a folder from `--add-dir` | Found | No | Not tried |
| `skills/` in the session's settings folder | No | Not tried | Not tried |

**Limits:** one chat per case, on the lowest level of one Gemini model (`gemini-4-hydrogen-low`) and on Haiku, with a rehearsal skill. `agy` updated itself from 1.6.2 to 1.6.4 during the test, so run `gemini_where.py` again if skills go missing after an update.

## Landing trial, 2026-12-25

For step 1 of the same plan, with the real `config/roles/slice.md` and `config/skills/`: [`landing_live.py`](../../spikes/mcp-skills/landing_live.py), on Haiku and `gemini-4-hydrogen-low`. Each case has a scratch repo whose remote moved on and took the worker's migration number. The verdict comes from the remote.

| Case | Claude | Gemini |
| --- | --- | --- |
| `land-on-main` | Landed on the default branch, rebased and renumbered, checks run on the pushed commit | Same |
| Neither skill | Committed on its branch, remote untouched | Same |
| Both skills | Own branch pushed, one `gh pr create` against the default branch (stand-in `gh`), default branch untouched | Not tried |

Six chats. In the first run the script failed two Claude cases because Haiku changed the variable that said where the check run is recorded. Their chat logs show the check passing on the pushed commit. The record moved, and `land-on-main` then passed in a rerun; the pull request case was not run again.

**Limits:** one or two chats per case, one small change, a stand-in for `gh`, and Dovetail's own tools not connected, so each report was the reply. No push was rejected during the trial.

## Summary

Written 2026-12-03, before the live run above.


| Capability | Claude Code (`2.1.325`) | `agy` (`1.5.22` / ACP `1.5.22`) |
| --- | --- | --- |
| **Per-session skills (no repo edits)** | `--plugin-dir <dir>` with `.claude-plugin/plugin.json` + `skills/<name>/SKILL.md` (validated locally). Alternative: `--add-dir <dir>` with `.claude/skills/<name>/SKILL.md`. | **Caveat:** `--cli_dir_name` is for CLI settings/logs only, not skills. Workspace skills come from `.agents/skills/<name>/SKILL.md` (or `.agents/skills.json`). Candidate repo-free mechanism: `additionalDirectories` (`<run_dir>/agy-skills/.agents/skills/<name>`), to be confirmed with `--live`. |
| **Stdio MCP servers** | `--mcp-config <run_dir>/mcp.json` (`mcpServers.<name>: {command, args, env}`). Already in production (`launch/claude.rs`). | `session/new` `mcpServers`: `[{name, command, args, env: [{name, value}]}]`. Already in production (`launch/agy.rs`). |
| **HTTP MCP servers (Streamable HTTP)** | Supported in `--mcp-config`: `{"type": "http", "url": "...", "headers": {...}}`. Verified via `claude mcp add --help` and `docs/spikes/mcp-headless.md`. | **Uncertain in ACP:** `agy` CLI (`mcp_config.json` / `agy mcp add`) supports Streamable HTTP (`url`, `headers`), and the ACP schema includes `type`/`url`/`headers` tags, **but** `agy acp` `initialize` omits `agentCapabilities.mcpCapabilities` (`http`/`sse` default to `false` in ACP 1.0). Needs `--live` probe to confirm whether `session/new` accepts `type: "http"` or is stdio-only. |
| **SSE MCP servers (legacy 2024-11-05)** | Supported in `--mcp-config`: `{"type": "sse", "url": "...", "headers": {...}}`. | **Not supported** by `agy` (documented in Antigravity's `mcp_servers.md`: legacy HTTP+SSE is unsupported; users must wrap with a stdio bridge such as `mcp-remote`). |

## Detailed findings

### 1. Claude Code (`claude 2.1.325`)

#### Skills via `--plugin-dir`
- `claude --help` documents:
  ```
  --plugin-dir <path>   Load a plugin from a directory or .zip for this session only;
                        a folder of plugins loads each child (repeatable:
                        --plugin-dir A --plugin-dir B.zip)
  ```
- Local validation with `claude plugin validate --json` on a minimal directory:
  ```text
  <run_dir>/claude-plugin/
  ├── .claude-plugin/
  │   └── plugin.json       {"name":"dovetail-skills","version":"0.1.0","description":"..."}
  └── skills/
      └── <name> -> ~/.config/dovetail/skills/<name>
  ```
  returned `"success": true`, `"errors": []`. (Adding `--strict` warns only on missing optional `author`; marketplace `--profile directory` checks do not apply to local `--plugin-dir`.)
- Because `SessionSpec::session_args()` is shared between `claude_args()` and `native_args()` (`crates/dovetail-driver/src/claude/args.rs`), adding `plugin_dirs: Vec<PathBuf>` to `ClaudeOptions` automatically gives native take-over sessions the exact same skills.
- **Live check item (`run.sh --live`):** Confirm whether `--plugin-dir` registers skills under `/dovetail-skills:<name>` vs `/<name>` in `system/init` (`skills` / `slash_commands`), and compare against `--add-dir <run_dir>/claude-skills` containing `.claude/skills/<name>/SKILL.md` (which avoids plugin namespacing, though `--add-dir` also grants read/edit tool scope to that directory).

#### MCP servers via `--mcp-config`
- `crates/dovetail-core/src/sessions/launch/claude.rs` already writes `<run_dir>/mcp.json` and passes it via `--mcp-config`.
- `claude mcp add --help` confirms transports `stdio`, `http`, `sse`, with `-e KEY=value` (stdio env) and `-H "Key: Value"` (HTTP/SSE headers).
- JSON schema inside `mcpServers`:
  - Stdio: `{"command": "...", "args": [...], "env": {"K": "V"}}` (or with `"type": "stdio"`).
  - HTTP: `{"type": "http", "url": "https://...", "headers": {"Authorization": "Bearer ..."}}`.
  - SSE: `{"type": "sse", "url": "https://...", "headers": {"Authorization": "Bearer ..."}}`.
- Per `docs/spikes/mcp-headless.md`, `--mcp-config` servers appear in `mcp_status` with `scope: "dynamic"` and `source: "dynamic"`. Claude Code omits `env` values from `mcp_status`, keeping secrets out of the UI.

### 2. `agy` (`1.5.22` CLI / ACP server `1.5.22`)

#### Skills discovery
- `agy acp --help` documents `--cli_dir_name` as:
  > `Subdirectory under app_data_dir for CLI settings and logs`
- Antigravity's built-in `agy-customizations` documentation (`docs/skills.md`, `docs/json_configs.md`) and binary symbol inspection (`customizations.(*Manager)`) show that `agy` discovers skills from:
  1. **Workspace:** `.agents/skills/<name>/SKILL.md` (and `.agent/`, `_agents/`, `_agent/`) walking from CWD up to the repo root, plus `.agents/skills.json` (`entries` / `inherits` with `include_only` / `exclude`).
  2. **Global:** `~/.gemini/config/skills/<name>/SKILL.md` (controlled by `--gemini_dir`, default `.gemini`).
  3. **Built-in / plugins:** mounted by name or via `plugins.json`.
- **Implication:** Putting symlinks in `<settings_dir>/skills/` (under `--cli_dir_name`) is **unlikely to be discovered** by `agy acp`, because `--cli_dir_name` only scopes `settings.json` and logs.
- **Recommended repo-free candidate:** Pass a session-local folder `<run_dir>/agy-skills` via `session/new` `additionalDirectories` (already wired in `SessionSpec::agy_session_params()` and advertised in `sessionCapabilities.additionalDirectories`), containing `.agents/skills/<name>` symlinks (or `.agents/skills.json` pointing to `~/.config/dovetail/skills/` with `include_only`).
- **Live check item (`run.sh --live`):** Tests both `<cli_dir_name>/skills/hello-spike` and `additionalDirectories: [<tmp>/agy-adddir]` (with `.agents/skills/hello-spike`) so we know definitively which mechanism `agy acp` 1.5.22 honors before coding Stage 3.

#### MCP servers in `agy acp`
- Running `initialize` against `agy acp` (zero sessions created, zero LLM calls) returns:
  ```json
  {
    "agentCapabilities": {
      "loadSession": true,
      "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
      "sessionCapabilities": { "resume": {}, "close": {}, "load": {}, "list": {}, "additionalDirectories": {} }
    },
    "agentInfo": { "name": "Antigravity ACP Server", "version": "1.5.22" }
  }
  ```
- Notably, **`mcpCapabilities` is omitted** from `agentCapabilities`. In the ACP specification, omitted `mcpCapabilities.http` / `mcpCapabilities.sse` means only `stdio` is guaranteed.
- Binary inspection shows `schema.MCPServerConfig` has `type`, `url`, `env`, `args` tags, and `agy`'s own MCP guide (`docs/mcp_servers.md`) confirms `agy` supports **Stdio** and **Streamable HTTP** (`url`, `headers`), while explicitly **not supporting legacy HTTP+SSE**.
- **Live check item (`run.sh --live`):** Sends an HTTP `mcpServers` entry in `session/new` pointing at a local loopback HTTP listener to observe whether `agy acp` connects to it or ignores/rejects it.
- **Design consequence:** Until `agy acp` confirms HTTP support in `session/new` (and permanently for legacy `sse`), Dovetail's launch layer must surface a clear notice when a session's driver does not support an enabled MCP server's transport (e.g. `sse` on `agy`, or `http` on `agy` if `--live` confirms stdio-only), rather than silently dropping it or crashing the launch.

## How to run

```bash
# Local-only checks (no LLM calls, no conversations created):
spikes/mcp-skills/run.sh

# Also opens agy sessions in /tmp/dovetail-spikes/, without a chat (about 20 s):
spikes/mcp-skills/run.sh --live

# Skills in three or four very short chats, on your accounts:
spikes/mcp-skills/skills_live.py

# Landing work in scratch repos, five short chats, on your accounts (needs bwrap):
spikes/mcp-skills/landing_live.py
```
