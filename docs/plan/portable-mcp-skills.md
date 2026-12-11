# Portable MCPs and skills config (Task #73)

Driver-agnostic MCP server catalogue and shared skills library in `~/.config/dovetail/`, with per-project (and optional per-repo) activation in `~/.config/dovetail/projects/<id>.toml`. At session launch, Dovetail translates the resolved set into native flags/files for Claude Code and `agy` without writing anything into user repositories.

**Spike:** [`docs/spikes/mcp-skills.md`](../spikes/mcp-skills.md) · [`spikes/mcp-skills/run.sh`](../../spikes/mcp-skills/run.sh)

## 1. Goals and non-goals

**Goals:**
- Define MCP servers once in `~/.config/dovetail/config.toml` (`[mcp.<name>]`) and skills once in `~/.config/dovetail/skills/<name>/SKILL.md`.
- Set global defaults (`default_mcps`, `default_skills`) in `config.toml`, and add/remove per project (and optionally per repo) in `~/.config/dovetail/projects/<id>.toml`.
- Translate at session launch for both `DriverKind::Claude` and `DriverKind::Agy` using only per-session state under `Paths::run_dir(project, agent)` — zero files created in user repositories (`AGENTS.md` hard constraint).
- Keep Claude Code's native take-over (`SessionSpec::native_args()`) in lockstep with headless launches (`SessionSpec::claude_args()`).

**Non-goals (for this build):**
- Interactive TUI editing of `config.toml`, `projects/<id>.toml`, or `SKILL.md` files (can follow in a later task or integrate with `#74`).
- Replacing or suppressing Claude Code's / `agy`'s own user- or repo-level MCP/skill discovery (`--strict-mcp-config` is **not** set).
- Storing OAuth tokens inside Dovetail (delegated to each driver).
- Hot-reloading MCPs/skills into already-running sessions (changes apply on next launch/resume).

## 2. Configuration schema and filesystem layout

### 2.1 Global config: `~/.config/dovetail/config.toml`

Added to `Config` in `crates/dovetail-core/src/settings/config.rs`:

```toml
default_mcps = ["context7"]
default_skills = ["code-review"]

# Stdio MCP server
[mcp.context7]
command = "npx"
args = ["-y", "@upstash/context7-mcp"]
env = { CONTEXT7_API_KEY = "..." }

# Streamable HTTP MCP server (`transport = "http"` is the default when `url` is set)
[mcp.sentry]
url = "https://mcp.sentry.dev/mcp"
headers = { Authorization = "Bearer ..." }

# Legacy HTTP+SSE MCP server (Claude Code only; agy warns and skips)
[mcp.legacy_sse]
transport = "sse"
url = "https://example.com/sse"
headers = { X-Api-Key = "..." }
```

- `Config::default_mcps: Vec<String>` (default empty)
- `Config::default_skills: Vec<String>` (default empty)
- `Config::mcp: BTreeMap<String, McpServerConfig>` (default empty)
- The name `"dovetail"` is reserved for Dovetail's own MCP bridge; defining `[mcp.dovetail]` produces a warning and is ignored so the bridge cannot be shadowed.

### 2.2 Shared skill library: `~/.config/dovetail/skills/`

```text
~/.config/dovetail/skills/
└── <name>/
    ├── SKILL.md          # required (YAML frontmatter: name, description)
    ├── scripts/          # optional
    ├── references/       # optional
    └── ...
```

This layout is natively understood by both Claude Code plugins (`skills/<name>/SKILL.md`) and `agy` customizations (`.agents/skills/<name>/SKILL.md`).

- `Paths::skills_dir(&self) -> PathBuf` (`self.config.join("skills")`) in `crates/dovetail-core/src/settings/paths.rs`.
- `Paths::skill(&self, name: &str) -> PathBuf` (`self.skills_dir().join(name)`).
- `scripts/bootstrap.sh` adds `"$config/skills"` to its `mkdir -p` list and installs built-in skills from `config/skills/*` (such as `dovetail-mcp-skills`) without overwriting user edits.

### 2.3 Per-project recipe: `~/.config/dovetail/projects/<id>.toml`

Added to `Recipe` and `RepoRecipe` in `crates/dovetail-core/src/settings/recipe.rs` (keeping `#[serde(deny_unknown_fields)]`, all `#[serde(default)]`):

```toml
mcps = ["sentry"]
disable_mcps = ["context7"]
skills = ["rust-review"]
disable_skills = ["code-review"]

[repos.web]
mcps = ["playwright"]
skills = ["frontend-design"]
```

- `Recipe` fields: `mcps: Vec<String>`, `disable_mcps: Vec<String>`, `skills: Vec<String>`, `disable_skills: Vec<String>`.
- `RepoRecipe` fields: `mcps: Vec<String>`, `disable_mcps: Vec<String>`, `skills: Vec<String>`, `disable_skills: Vec<String>`.
- `Recipe::for_repo(&self, name: &str)` appends `over.mcps` / `over.skills` and `over.disable_mcps` / `over.disable_skills` to the project-level lists.
- `recipe::starter(...)` includes commented-out examples for `mcps` and `skills`.

### 2.4 Resolution rules

Implemented in a new module `crates/dovetail-core/src/settings/portable.rs`:

```rust
pub struct McpServerConfig { /* parsed from [mcp.<name>] */ }

pub enum McpTransport {
    Stdio { command: PathBuf, args: Vec<String>, env: BTreeMap<String, String> },
    Http { url: String, headers: BTreeMap<String, String> },
    Sse { url: String, headers: BTreeMap<String, String> },
}

pub struct NamedMcpServer {
    pub name: String,
    pub transport: McpTransport,
}

pub struct ResolvedSkill {
    pub name: String,
    pub dir: PathBuf,
}

pub struct ResolvedPortable {
    pub mcps: Vec<NamedMcpServer>,
    pub skills: Vec<ResolvedSkill>,
    pub warnings: Vec<String>,
}
```

1. **Effective names:** start with `config.default_*`, append `recipe.*`, remove anything in `recipe.disable_*`, and deduplicate preserving first-seen order.
2. **Lookup & validation:**
   - Reserved MCP name `"dovetail"` → warning, skipped.
   - Unknown MCP name (not in `config.mcp`) → warning, skipped.
   - Missing skill directory or missing `<dir>/SKILL.md` → warning, skipped.
   - Warnings never abort session launch; `Core::session_spec()` emits them as notices.
3. **Placeholder expansion:** reuse the `{worktree}` and `{worktree_hash}` substitution logic from `Recipe::env_for()` on stdio MCP `args` and `env` values, so worktree-scoped MCP servers work without extra config.

## 3. Staged implementation plan

### Stage 1: Settings, recipe, paths, and resolver (`dovetail-core` only)
- **New file:** `crates/dovetail-core/src/settings/portable.rs` — `McpServerConfig` (TOML deserialization + validation that exactly one of `command` or `url` is present, and `transport` matches), `McpTransport`, `NamedMcpServer`, `ResolvedSkill`, `ResolvedPortable`, `resolve_portable(config, recipe, paths, worktree)`.
- **Edit:** `crates/dovetail-core/src/settings/mod.rs` — export `pub mod portable;`.
- **Edit:** `crates/dovetail-core/src/settings/paths.rs` — add `Paths::skills_dir()` and `Paths::skill(name)`.
- **Edit:** `crates/dovetail-core/src/settings/config.rs` — add `default_mcps`, `default_skills`, `mcp: BTreeMap<String, McpServerConfig>` to `Config`.
- **Edit:** `crates/dovetail-core/src/settings/recipe.rs` — add `mcps`, `disable_mcps`, `skills`, `disable_skills` to `Recipe` and `RepoRecipe`; update `for_repo()` and `starter()`; extract `expand_worktree_placeholders(value, worktree, hash)` for reuse by `portable.rs`.
- **Edit:** `scripts/bootstrap.sh` — create `$config/skills`.
- **Tests:** unit tests in `portable.rs`, `config.rs`, and `recipe.rs` covering defaults, additions, disables, `[repos.<name>]` merging, reserved `"dovetail"` name, missing entries, and `{worktree}` expansion.

### Stage 2: Driver options (`dovetail-driver`)
- **Edit:** `crates/dovetail-driver/src/claude/args.rs`:
  - Add `pub plugin_dirs: Vec<PathBuf>` to `ClaudeOptions` (default empty).
  - In `SessionSpec::session_args()`, emit `--plugin-dir <path>` for each entry in `claude.plugin_dirs`. Because both `claude_args()` and `native_args()` call `session_args()`, native take-over gets the same skills automatically.
- **Edit:** `crates/dovetail-driver/src/agy/args.rs`:
  - Generalize `McpServerSpec` to support both stdio and (if confirmed by `spikes/mcp-skills/run.sh --live`) Streamable HTTP:
    ```rust
    pub enum AgyMcpTransport {
        Stdio { command: PathBuf, args: Vec<String>, env: Vec<(String, String)> },
        Http { url: String, headers: Vec<(String, String)> },
    }
    pub struct McpServerSpec {
        pub name: String,
        pub transport: AgyMcpTransport,
    }
    ```
  - Serialize `Stdio` as today (`{"name", "command", "args", "env": [{"name","value"}]}`) and `Http` as ACP's HTTP server object (`{"name", "type": "http", "url", "headers": [{"name","value"}]}`).
- **Tests:** unit tests in `claude/args.rs` and `agy/args.rs` verifying `--plugin-dir` in both `claude_args()` and `native_args()`, and `agy_session_params()` JSON serialization for both transports.

### Stage 3: Launch materialization and wiring (`dovetail-core`)
- **Edit:** `crates/dovetail-core/src/sessions/launch/mod.rs`:
  - Add `pub mcps: Vec<NamedMcpServer>` and `pub skills: Vec<ResolvedSkill>` to `Launch`.
  - Add `sync_skill_symlinks(skills_dir: &Path, skills: &[ResolvedSkill]) -> std::io::Result<()>` which removes stale symlinks in `skills_dir` and creates fresh symlinks `<skills_dir>/<name> -> <skill.dir>` (using `std::os::unix::fs::symlink`).
- **Edit:** `crates/dovetail-core/src/sessions/launch/claude.rs`:
  - Build `mcpServers` map starting with `"dovetail"`, then inserting each server from `launch.mcps`:
    - `Stdio` → `{"command", "args", "env"}`
    - `Http` → `{"type": "http", "url", "headers"}`
    - `Sse` → `{"type": "sse", "url", "headers"}`
  - If `!launch.skills.is_empty()`:
    - Materialize `<run_dir>/claude-plugin/.claude-plugin/plugin.json` (`{"name": "dovetail-skills", "version": "0.1.0", "description": "Dovetail managed skills"}`).
    - Call `sync_skill_symlinks(&plugin_dir.join("skills"), &launch.skills)`.
    - Push `plugin_dir` onto `spec.claude.plugin_dirs`.
- **Edit:** `crates/dovetail-core/src/sessions/launch/agy.rs`:
  - Append `launch.mcps` after `"dovetail"` in `spec.agy.mcp_servers`. Skip unsupported transports (`Sse`, and `Http` if `run.sh --live` confirms ACP is stdio-only) and return warnings.
  - Keep `spec.agy.allowed_tools` restricted to `mcp_dovetail_*` so user MCP tools go through Dovetail's permission flow.
  - If `!launch.skills.is_empty()`:
    - Materialize `<run_dir>/agy-skills/.agents/skills/<name>` via `sync_skill_symlinks(...)` and push `<run_dir>/agy-skills` onto `spec.add_dirs` (or `<agy_dir>/skills/` if `run.sh --live` shows `--cli_dir_name` is scanned instead).
- **Edit:** `crates/dovetail-core/src/sessions/mod.rs`:
  - In `Core::session_spec()`, load the project `Recipe` for **all** agent kinds (currently only loaded for `AgentKind::Slice`), apply `for_repo()` when a slice has a repo, resolve portable MCPs and skills via `resolve_portable(...)`, populate `launch.mcps` and `launch.skills`, and emit any warnings as notices.
- **Tests:** unit tests in `sessions/launch/mod.rs` verifying:
  - Claude `mcp.json` contains `dovetail` + stdio/http/sse entries, and `claude-plugin/` has `plugin.json` + skill symlinks + `--plugin-dir` set (and stale symlinks are cleaned up on re-launch).
  - `agy` `spec.agy.mcp_servers` contains `dovetail` + user servers, `allowed_tools` does not auto-allow user servers, and `agy-skills/.agents/skills/` symlinks are created.

## 4. Risks and open questions

1. **Live spike verification before Stage 3 (`spikes/mcp-skills/run.sh --live`):**
   - **`agy` skill discovery:** Local inspection shows `--cli_dir_name` only scopes `settings.json` and logs, whereas workspace skills live in `.agents/skills/`. We need `--live` to confirm whether `agy acp` discovers skills from `additionalDirectories` (`<run_dir>/agy-skills/.agents/skills/<name>`). If neither `--cli_dir_name` nor `additionalDirectories` is scanned, we will need a fallback (e.g. `--gemini_dir` pointing to a merged dir or a `.git/info/exclude`-hidden `.agents/skills.json`).
   - **`agy` ACP HTTP MCP:** `agy acp` 1.5.22 omits `mcpCapabilities` from `initialize`. `--live` will confirm whether `session/new` accepts `type: "http"` or is stdio-only; if stdio-only, Stage 3 will skip `Http` on `agy` with a clear notice (and recommend `mcp-remote` as a stdio wrapper, matching Antigravity's own docs).
   - **Claude `--plugin-dir` skill naming:** `--live` will confirm whether `--plugin-dir` registers skills as `dovetail-skills:<name>` vs `<name>`. If the prefix is undesirable, `--add-dir <run_dir>/claude-skills` with `.claude/skills/<name>` is the trade-off alternative (no prefix, at the cost of adding that directory to file-tool scope).
2. **Per-role filtering (especially side chats / Ask):**
   - `Role::SideChat` and `Role::Ask` run in `DontAsk` read-only mode. Should they skip user-configured MCPs (since `DontAsk` would deny tool calls anyway) and/or skills? And do we want optional `roles = ["coordinator", "slice"]` filtering on `[mcp.<name>]` now, or keep it project-wide for v1 and add per-role filtering only if needed?
3. **Visibility in the `#74` MCP buffer / `:mcp` menu:**
   - On Claude Code, `--mcp-config` servers already appear in `mcp_status` with `scope: "dynamic"` (same as `dovetail`). Should `#74` label Dovetail-managed servers distinctly (e.g. `dovetail` / `project` vs `user` / `claudeai`) by cross-referencing `Config::mcp`?
   - On `agy`, ACP has no `mcp_status` RPC (`Session::mcp` returns `Failed("not supported by agy")`). Should the `#74` MCP buffer display the configured `config.toml` + recipe servers for `agy` sessions as read-only "configured" rows?
4. **Secret handling / env var expansion in `config.toml`:**
   - Users configuring HTTP `headers` (e.g. `Authorization: Bearer ...`) or stdio `env` may prefer `${MY_TOKEN}` references over plaintext tokens in `config.toml`. Should Stage 1 support `${VAR}` expansion from Dovetail's environment (leaving unknown vars as warnings), and ensure `mcp.json` is written with mode `0600`?
5. **No new crate dependencies:**
   - Everything uses existing workspace crates (`serde`, `toml`, `serde_json`, `std::os::unix::fs::symlink`). No row needed in `docs/implementation-plan.md` §2.
