# Plan: chat-greeter (Home as a chat-first launcher)

## Context

Dovetail's Home screen (`docs/plan/home-screen.md`) started as a static alpha-nvim-style launcher shown only outside a registered project. Launching `dvtl` inside a project auto-opened that project, bypassing Home.

This effort turns Home into Dovetail's default chat-first entry point:
- Bare `dvtl` always launches into Home mode (carrying the shell's launch `$PWD` as context) without auto-opening or locking the current folder's project.
- `dvtl project <id>` (and `dvtl project open <id>` when `<id>` collides with a subcommand) opens a registered project directly, replacing `--project <id>`.
- Home gets its own persistent state database (`~/.local/share/dovetail/home/state.db`), a read-only cross-project "Needs you" scanner, and a lazy-start Home agent that can inspect projects, answer questions, and propose opening or creating a project (always gated behind a user `y`/`n` confirmation modal).

The work is split into four stages so each lands cleanly and keeps the TUI usable at every step.

---

## Stage 1: CLI, `[home]` config, Home DB, cross-project Needs you & API types (task #47)

### CLI (`crates/dovetail/src/main.rs`, `project.rs`, `tui.rs`)
- Remove `--project <ID>` from `Cli`.
- Extend `project::Args` with `args_conflicts_with_subcommands = true` and `subcommand_negates_reqs = true`:
  - Positional `id: Option<String>` so `dvtl project <id>` opens a registered project directly.
  - `Sub::Open(OpenArgs)` fallback so `dvtl project open <id>` opens a project whose id collides with a reserved subcommand (`open`, `move`, `merge`, `rename-id`, `set-dir`, `rename-repo`, `add-repo`, `help`).
  - Existing subcommands (`move`, `merge`, `rename-id`, `set-dir`, `rename-repo`, `add-repo`) keep working unchanged.
  - Hidden `--initial-prompt <PROMPT>` flag on `project::Args` and `OpenArgs` to forward an optional prompt across `exec()` without touching process env or unsafe code.
- Bare `dvtl` always launches in Home mode (`Resolution::Home`), passing the shell's launch `$PWD` into `CoreOptions.launch_cwd` instead of auto-opening the current folder's project.
- `tui::open_project` `exec()`s `dovetail project <id>` (or `dovetail project open <id>` when `<id>` matches a reserved subcommand name) and forwards `--initial-prompt <PROMPT>` when `ProjectCommand::Open` carried a prompt.

### Settings & Paths (`crates/dovetail-core/src/settings/config.rs`, `paths.rs`)
- `HomeConfig` (`[home]` in `config.toml`, all `#[serde(default)]`):
  - `driver: Option<DriverKind>`
  - `model: Option<String>` (falls back to `Config::default_model` via `Config::home_model()`)
  - `effort: Option<ReasoningEffort>`
  - `profile: Option<String>`
- `Paths::home_dir(&self) -> PathBuf` (`<data>/home`) and `Paths::home_state_db(&self) -> PathBuf` (`<data>/home/state.db`).

### Home DB & Cross-project Needs you scanner (`crates/dovetail-core/src/storage/`, `agents/`, `engine/`)
- `Db::open_home(&paths)` opens `<data>/home/state.db` with `STATE_MIGRATIONS` (not registered in `registry.db`, so hidden from the project list like Tangents) and is wired into `Core` (`AgentState.home`, alongside `AgentState.tangents`).
- Read-only cross-project scanner in `storage/counts.rs` (extending the existing read-only `state.db` reader) and `Db::cross_project_needs_you(&paths)`:
  - Opens each registered non-Tangents project's `state.db` with `SQLITE_OPEN_READ_ONLY` and a short `busy_timeout` (WAL-safe).
  - Skips missing, unreadable, or older-schema DBs gracefully without mutating or migrating them.
  - Collects unresolved `inbox_items` (`resolved_ms IS NULL AND kind != 'finished_turn'`) and `criteria` (`state = 'claimed'`), returning `Vec<CrossProjectNeedsYou>` sorted newest-first.
  - Populated in `Snapshot.cross_project_needs_you` on startup and refreshable via `Core::refresh_cross_project_needs_you`.

### Plain-data API (`crates/dovetail-api`) & Mock (`crates/dovetail-mock`)
- `CrossProjectNeedsYou` & `CrossProjectNeedsYouKind` (`Inbox`, `ClaimedCriterion`) in `dovetail_api::tracking::project`.
- `Snapshot`: `#[serde(default)] pub cross_project_needs_you: Vec<CrossProjectNeedsYou>` and `#[serde(default)] pub started_at_home: bool`.
- `ProjectCommand::Open`: extend with `#[serde(default)] pub prompt: Option<String>`.
- `ProjectEvent`:
  - `CrossProjectNeedsYou(Vec<CrossProjectNeedsYou>)` (replaces `state.cross_project_needs_you` in `apply()`).
  - `ConfirmOpen { id: ProjectId, name: String, prompt: String }` (passthrough; TUI modal in Stage 3).
  - `ConfirmCreate { name: String, kind: ProjectKind, path: Option<PathBuf> }` (passthrough; TUI modal in Stage 3).
- `dovetail-tui`: `show_home_at_launch` checks `unregistered || self.snap.started_at_home`, keeping the existing `HomeBuffer` working until Stage 3 replaces its layout.

---

## Stage 2: `Role::Home`, `Suite::Home` MCP tools, persistent lazy-start Home session

- Add `Role::Home` and `Suite::Home` in `dovetail-tools`, with MCP tools scoped to Home:
  - `home_list_projects`: lists registered projects with paths, repos, and counts.
  - `home_project_status`: read-only summary of a project's efforts, active slices, and Needs you items.
  - `home_open_project`: emits `ProjectEvent::ConfirmOpen { id, name, prompt }` (never switches without user confirmation).
  - `home_create_project`: emits `ProjectEvent::ConfirmCreate { name, kind, path }` (never mutates the registry without user confirmation).
- Wire a persistent, lazy-start Home session in `dovetail-core` backed by `home/state.db`:
  - Does not spawn a driver process on startup; starts on the user's first message in Home.
  - Uses `[home]` config (`driver`, `model` -> `default_model`, `effort`, `profile`) and receives `CoreOptions.launch_cwd` in its context.
  - Auto-sends `CoreOptions.initial_prompt` to the opened project's coordinator when a project launches with a forwarded prompt.

---

## Stage 3: Two-column chat-first `HomeBuffer` UI & `y`/`n` confirmation modal

- Redesign `crates/dovetail-tui/src/buffers/home.rs` as a two-column layout (gracefully stacking on narrow terminals):
  - Main/left column: Home chat transcript + input bar (using the shared conversation and reading-column renderers).
  - Right column: recent projects (`1`–`9`), cross-project Needs you items (`Snapshot.cross_project_needs_you`), and quick actions.
- Handle `ProjectEvent::ConfirmOpen` and `ProjectEvent::ConfirmCreate` in `dovetail-tui` by opening a `y`/`n` confirmation modal (`Confirm`):
  - Confirming `ConfirmOpen` sends `ProjectCommand::Open { id, prompt: Some(prompt) }`.
  - Confirming `ConfirmCreate` sends `ProjectCommand::Create { ... }`.

---

## Stage 4: `config/roles/home.md`, `scripts/bootstrap.sh` & end-to-end tests

- Add `config/roles/home.md` (under ~20 lines, per Decision 8c) defining the Home greeter's role, read-only posture, and confirmation rules.
- Update `scripts/bootstrap.sh` to install `home.md` into `~/.config/dovetail/roles/` without overwriting user edits.
- Add end-to-end integration tests covering:
  - Bare `dvtl` -> Home session lazy start -> `home_open_project` -> `ConfirmOpen` -> `ProjectCommand::Open` with forwarded prompt -> coordinator receives initial prompt.
  - Cross-project Needs you visibility from Home across multiple registered projects.

---

## Risks and open questions

- **Subcommand collision:** A project registered with an id matching a `dovetail project` subcommand (`open`, `move`, `merge`, `rename-id`, `set-dir`, `rename-repo`, `add-repo`, `help`) cannot be opened with `dvtl project <id>`. Mitigated by `Sub::Open` (`dvtl project open <id>`) and automatic fallback in `tui::open_project`.
- **Read-only WAL cross-project reads:** Scanning other projects' `state.db` files while another Dovetail instance is actively writing could hit `SQLITE_BUSY` or encounter an older schema missing `criteria`. Mitigated by `SQLITE_OPEN_READ_ONLY`, a short `busy_timeout`, querying `inbox_items` and `criteria` independently, and skipping missing/unreadable DBs with a warning rather than failing startup.
- **Zero new dependencies:** All four stages use existing workspace crates (`clap`, `rusqlite`, `serde`, `toml`, `ratatui`, `tokio`, `thiserror`). No entries added to `docs/implementation-plan.md` §2.
- **Single-read forwarded prompt across `exec()`:** Because `unsafe_code = "forbid"` in edition 2024 forbids `std::env::remove_var`, forwarding the prompt via a hidden `--initial-prompt` CLI flag avoids both unsafe code and accidental inheritance by child Claude Code sessions.
