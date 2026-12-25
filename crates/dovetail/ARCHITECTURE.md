`dovetail`: the binary crate that wires the workspace crates into one executable.

It opens the terminal UI on `dovetail-core` (default) or `dovetail-mock`, hosts the per-session stdio MCP bridge (`dovetail mcp`), answers Claude Code worktree hooks (`dovetail hook`), and exposes shell utilities (`add`, `login`, `upgrade`, `usage`, `worktrees migrate`, `project move`).

# Subcommands

| Invocation | Purpose |
| --- | --- |
| `dovetail` | Default. Opens the TUI on the real `dovetail-core` in Home mode (the greeter), with the current directory as context. |
| `dovetail project <id>` | Opens the named registered project directly (`project open <id>` when the id is a subcommand name). |
| `dovetail --mock [--seed N] [--speed X]` | Opens the TUI on `dovetail-mock` with virtual time. |
| `dovetail --mock --dump [--seed N] [--count N]` | Prints the mock core's initial snapshot and `N` events as JSON lines to stdout. |
| `dovetail mcp` | Per-session synchronous stdio MCP bridge forwarding tool calls to the running app's unix socket. Dispatched **before** `clap` parses (D42) so startup stays fast and `clap` never writes help or errors to the MCP stdout channel. |
| `dovetail hook <worktree-create\|worktree-remove>` | Claude Code worktree hooks (hidden from top-level `--help`). `worktree-create` creates or reuses the slice/subagent worktree, runs the recipe's setup, records `HookOutcome`, and prints the path; `worktree-remove` is a no-op (Dovetail removes worktrees itself). |
| `dovetail add [--project <id>] <TEXT>...` | Quick-captures a task using `dovetail-tui`'s capture parser; sends it over the running app's socket when live, or writes directly to SQLite. |
| `dovetail login <profile> \| --list` | Creates and signs in a Claude profile (`CLAUDE_CONFIG_DIR`), or lists configured profiles and their login state. |
| `dovetail usage [--days <n>] [--by role\|agent\|model] [--features]` | Prints what used up the Claude and Gemini limits and what went wrong, from `usage.db`, which it only reads (`docs/plan/logging-and-usage.md`). |
| `dovetail worktrees migrate [--project <id>]... [--skip <id>]... [--dry-run]` | One-off (ADR 0034): moves live slice worktrees from the data folder into `<repo>/.worktrees/` with `dovetail_core::code::migrate` (git move and repair, stored paths, symlinks, Claude per-folder state). Refuses while an app is open on a selected project. |
| `dovetail project move <id> [--repo <name>] <path> [--dry-run] [--force] [--remove-link]` | Re-points a repo the user moved (ADR 0033) with `dovetail_core::relocate`, the same checks and steps as `:project move`; `--dry-run` prints the plan. Refuses while an app is open on the project; asks on a tty before removing a symlink left at the old path. |
| `dovetail upgrade [--local]` | Builds `origin/main` (or the local checkout) into the staging directory and either hands it to a running app over its socket or swaps the installed binary in place. |

# Composition

`dovetail` is the only crate that depends on every layer of the workspace, keeping the library boundaries strict:

- **`dovetail-core` + `dovetail-driver`**: `tui::run_real` registers `ClaudeDriver` (and `AgyDriver` when installed) into `Drivers`, spawns the core via `dovetail_core::engine::spawn`, and hands the resulting `CoreLink` to `dovetail-tui`.
- **`dovetail-mock`**: `tui::run_mock` and `main::dump` instantiate `MockCore` behind the same `CoreLink` / `ServerMsg` wire types.
- **`dovetail-tui`**: `tui::run_real` and `tui::run_mock` drive the terminal UI over `CoreLink`.
- **`dovetail-tools` + `dovetail-api`**: `mcp/` validates tool calls locally against `dovetail-tools` schemas and forwards `SocketRequest`s over the unix socket; `add`, `hook`, `login`, and `upgrade` share paths, config, storage, and socket helpers from `dovetail-core`.

# Logging and panics

While the TUI owns the terminal, nothing may write to stdout or stderr. `logging::init` (called only for TUI runs, never for `mcp`, `hook`, or `--dump`) sets up daily-rolled file logging to `dovetail.log` under `Paths::state` via `tracing-appender` + `tracing-subscriber` (`RUST_LOG`, default `info`), and installs a panic hook that logs panics to the file before delegating to the previous hook.

# Layout

```text
src/
  main.rs       CLI definition (`clap`), early `dovetail mcp` dispatch, `--dump` runner
  tui.rs        wires `dovetail-core` / `dovetail-mock`, drivers, and `dovetail-tui`; handles project switch and staged upgrade exec on exit
  logging.rs    daily file logger (`dovetail.log`) and panic hook under `Paths::state`
  mcp/
    mod.rs      synchronous stdio JSON-RPC 2.0 loop, socket client, per-call worker threads
    schema.rs   `tools/list` definitions, JSON input schemas, and deprecated alias entries
  hook.rs       `dovetail hook worktree-create` and `worktree-remove`
  add.rs        `dovetail add`: quick capture over socket or SQLite
  login.rs      `dovetail login`: Claude profile setup and listing
  upgrade.rs    `dovetail upgrade`: staged release build and binary swap
  usage.rs      `dovetail usage`: the usage report as text
  worktrees.rs  `dovetail worktrees migrate`: one-off move into `<repo>/.worktrees/`
  project.rs    `dovetail project move`: re-point a moved repo
```
