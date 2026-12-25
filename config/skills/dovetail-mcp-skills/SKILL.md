---
name: dovetail-mcp-skills
description: Manage portable MCP servers and shared skills in Dovetail across Claude Code and agy. Use when adding, editing, enabling/disabling, migrating, or troubleshooting MCP servers in ~/.config/dovetail/config.toml, per-project/repo overrides in ~/.config/dovetail/projects/<id>.toml, or shared skills in ~/.config/dovetail/skills/.
---

# Managing Portable MCPs & Skills in Dovetail

Dovetail lets you define MCP servers and skills once under `~/.config/dovetail/` and attach them to both **Claude Code** and **`agy`** sessions without writing any files into user repositories.

## 1. Global config (`~/.config/dovetail/config.toml`)

Define reusable MCP servers under `[mcp.<name>]` and choose global defaults with `default_mcps` and `default_skills`.

```toml
default_mcps = ["context7"]
default_skills = ["code-review"]

# Stdio MCP server (`transport = "stdio"` is optional when `command` is set)
[mcp.context7]
command = "npx"
args = ["-y", "@upstash/context7-mcp"]
env = { CONTEXT7_API_KEY = "${CONTEXT7_API_KEY}" }

# Streamable HTTP MCP server (`transport = "http"` is optional when `url` is set)
[mcp.sentry]
url = "https://mcp.sentry.dev/mcp"
headers = { Authorization = "Bearer ${SENTRY_TOKEN}" }

# Legacy HTTP+SSE MCP server (Claude Code only; agy warns and skips)
[mcp.legacy_sse]
transport = "sse"
url = "https://example.com/sse"
headers = { X-Api-Key = "${LEGACY_API_KEY}" }
```

### Validation rules (`[mcp.<name>]`)

- Specify **either** `command` (stdio) **or** `url` (http/sse) — never both, never neither, never empty.
- **stdio**: `command` (required), `args` (optional `Vec<String>`), `env` (optional table). `transport` may be omitted or `"stdio"`. `headers` is rejected.
- **http / sse**: `url` (required), `headers` (optional table). `transport` defaults to `"http"` when omitted; set `transport = "sse"` for legacy SSE. `args` and `env` are rejected.
- Unknown fields are rejected (`deny_unknown_fields`).
- **Reserved name**: `"dovetail"` is reserved for Dovetail's own MCP bridge. Defining `[mcp.dovetail]` or listing `"dovetail"` in `default_mcps`/`mcps` emits a warning and is ignored.

### Placeholder & variable expansion

- **Leading `~/` (or lone `~`)**: expanded to `$HOME` in `command` and `env` values (`~user/...` is left untouched).
- **`{worktree}` and `{worktree_hash}`**: expanded in `args` and `env` values (`{worktree_hash}` is an 8-hex-digit FNV-1a hash of the worktree path, useful for per-worktree temp dirs or sockets).
- **`${ENV_VAR}`**: expanded from Dovetail's process environment in `env` values and `headers` values. Unset variables emit a non-fatal warning and stay literal `${ENV_VAR}`.

## 2. Per-project & per-repo overrides (`~/.config/dovetail/projects/<id>.toml`)

Enable or disable MCPs and skills per project, and optionally per repo under `[repos.<name>]`:

```toml
mcps = ["sentry"]
disable_mcps = ["context7"]
skills = ["rust-review"]
disable_skills = ["code-review"]

[repos.web]
mcps = ["playwright"]
disable_mcps = ["sentry"]
skills = ["frontend"]
disable_skills = ["rust-review"]
```

### Resolution order

1. Start with the built-in skills the session's role always gets (see "Built-in skills"), then `default_mcps` / `default_skills` from `config.toml`.
2. Append project-level `mcps` / `skills`, then `[repos.<name>]` `mcps` / `skills`.
3. Remove anything in project-level or `[repos.<name>]` `disable_mcps` / `disable_skills`.
4. Remove built-in skills that are for other roles.
5. Deduplicate while preserving first-seen order.

Missing `[mcp.<name>]` definitions or missing skill folders emit a non-fatal notice and are skipped; they never block a session launch.

## 3. Shared skills library (`~/.config/dovetail/skills/`)

Each skill is a single folder containing `SKILL.md` (with YAML frontmatter `name` and `description`), plus optional helper directories:

```text
~/.config/dovetail/skills/
└── <name>/
    ├── SKILL.md          # required
    ├── scripts/          # optional
    └── references/       # optional
```

- Skill names must be a single folder name (no `/`, `\`, or `..`).
- Built-in skills from the Dovetail repo (`config/skills/*`) are installed by `scripts/bootstrap.sh`, which updates copies nobody edited and keeps edited ones (pass `--force` to replace).

### Built-in skills

| Skill | Sessions that get it | When |
| --- | --- | --- |
| `land-on-main`, `open-pull-request` | Slices | Where `skills` or `default_skills` names it |
| `dovetail-mcp-skills` | Coordinator, Home | Always, unless the project's `disable_skills` names it |
| `plan-with-me`, `review-before-done`, `research-report` | Coordinator | The same |

Listing a built-in skill never gives it to another role. The user's own skills go to every session of a project, and none go to Home.

### Landing skills

Two built-in skills decide how a project's slices land finished work. Enable one in `projects/<id>.toml`, above the first `[table]`, or for one repo under `[repos.<name>]`:

- `land-on-main`: pushes to the default branch.
- `open-pull-request`: opens a pull request the user merges. It wins when a slice has both.

With neither, slices keep their work on their own branch and push nothing.

## 4. Driver differences & runtime behavior

| Feature | Claude Code (`claude`) | `agy` (Antigravity) |
| --- | --- | --- |
| `stdio` MCP | Supported (`--mcp-config`) | Supported (inline `mcpServers`) |
| `http` MCP | Supported (`--mcp-config`) | Supported (inline `mcpServers`) |
| `sse` MCP | Supported (`--mcp-config`) | Not supported (warns & skips) |
| Skills | Linked, via `--plugin-dir` | Copied at each launch, via `additionalDirectories` (`.agents/skills/`) |

- **Read-only roles (`SideChat`, `Ask`)**: skip user MCPs so read-only helpers cannot invoke external write tools.
- **Home**: gets built-in skills only, and no user MCPs or skills.
- **No hot-reload**: edits to `config.toml`, `projects/<id>.toml`, or `skills/` take effect on the next session launch or `:fresh`.
- **Coexistence**: Dovetail does not pass `--strict-mcp-config`, so driver-native user/repo configs still load alongside Dovetail's portable config.

## 5. Migrating existing MCPs from Claude Code or `agy`

### Where to inspect existing MCPs

- **Claude Code**: `~/.claude.json` (top-level `mcpServers` and per-project `projects.<path>.mcpServers`) and `~/.claude/settings.json`.
- **`agy`**: `~/.gemini/antigravity-cli/` (e.g. `mcp_config.json` or `settings.json`).

### Clean migration checklist

1. **Read** the existing JSON `mcpServers` entries (never print secret values to logs or chat).
2. **Translate** each server into `[mcp.<name>]` in `~/.config/dovetail/config.toml`:
   - `command` + `args` + `env` → stdio entry.
   - `url` + `headers` (+ `type: "sse"` → `transport = "sse"`, otherwise omit or `transport = "http"`) → remote entry.
3. **Never copy plaintext secrets**: replace hardcoded API keys or bearer tokens in `env` / `headers` with `${ENV_VAR}` references, and ensure those variables are exported in your shell environment before launching Dovetail.
4. **Activate** globally via `default_mcps` or per project via `mcps` in `~/.config/dovetail/projects/<id>.toml`.
5. **Verify** by launching a fresh session (`:fresh`) and checking `/mcp` (`:mcp`). Once confirmed, optionally remove the duplicate entry from `~/.claude.json` or `~/.gemini/antigravity-cli/` so it is managed in one place.
