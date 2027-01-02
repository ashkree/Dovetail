# AGENTS.md — Dovetail

Instructions for any coding agent working in this repository. Read in this order:

1. this file;
2. `docs/adr/0039-gui-main-client.md` — the GUI becomes the main client, the TUI stays until the user says it is ready; the order of work. It wins over everything below on the client;
3. `docs/design-v2.md` — the v2 baseline (efforts, multi-repo projects, canvases); it wins over the v1 docs. `docs/architecture.md` is the map of crates and data flow;
4. `docs/design-digest.md` — the v1 implementation-relevant design: locked decisions, spike results, protocol facts, open spikes;
5. `docs/design.md` — the full v1 design doc (when present; it wins over the digest);
6. `docs/adr/` — decisions made after the v1 baseline (an ADR wins over the design doc and digest on the decision it names);
7. `docs/plan/gui-first-version.md` — the GUI being built. Its parts, colours and sizes: `mock/gui-style-guide/index.html`; its screens: `mock/gui-directions/index.html` (the style guide wins). `docs/ui-session-brief.md` and `docs/screens/ui/` — the TUI's layout, look and keys. Screens are reference, the docs are spec;
8. `README.md` — product overview.

## What this is

Dovetail is a keyboard-centric app for running many Claude Code agents across a **project**. Today it is a terminal UI (Rust, `ratatui`); a GUI (React in a Tauri window) will replace it (ADR 0039). A project has a **coordinator** session the user works with directly, **areas** (lasting workers, each for a part of the project) and **helpers** (workers for one small job) that work in shared code copies, and the **subagents** they spawn. Work is organised into **efforts** with goals and acceptance criteria; Dovetail tracks tasks and brings anything that needs the user into one inbox per project. Sessions run **headless** over Claude Code's NDJSON stream protocol; Dovetail serves its own tools to them over MCP (`dovetail mcp`). `dvtl` is a short name for the `dovetail` binary.

The design phase is finished. **All decisions are locked.** Do not reopen them; if something looks wrong, contradictory or under-specified, stop and ask.

## Scope

The build in progress is the GUI's first version, step by step as in `docs/plan/gui-first-version.md`. The TUI gets fixes only. Features the design docs park are out of scope unless a plan in `docs/plan/` says otherwise; leave the seams for them.

Known conflicts, already resolved:
- **Clients:** ADR 0039 supersedes ADR 0030 on the client and brings back ADR 0023: the Tauri window hosts the core in-process, as the TUI does today, or joins the core of a TUI that already has the project open. The old GUI (`gui/`) and the ts-rs types (under `shelved-from-main/2026-11-21/`) live on the `gui-shelved` branch, for reference only. The local web page is dropped; `dovetail serve` is parked.
- **Layout:** Decision 15 (Layout B) binds the TUI as built; the mock settles the GUI's.
- **Workers:** areas and their jobs (ADR 0038, ADR 0040) are built (`docs/plan/areas-and-pipeline.md`), with helpers for small work outside them. They replace slices and effort leads: slices open at the update finish as they are, and nothing new may be built on them.
- **Edition:** the workspace uses edition 2024 (already in `Cargo.toml`).

## Dogfooding: Dovetail builds Dovetail

Dovetail is built inside the TUI. The repo's own role prompts and recipe are used for real, so they must stay accurate. Sources of truth:
- `config/roles/coordinator.md`, `config/roles/helper.md` — role prompts (keep each under ~20 lines, Decision 8c). Dovetail reads the installed copies in `~/.config/dovetail/roles/`.
- `config/roles/area.md`, `config/roles/reviewer.md` and `config/stages/*.md` — an area's and its reviewer's role prompts, and what each stage of a job, an idea's chat (`ideate.md`) and the coordinator when it plans (`shape.md`) are told (ADR 0040), installed the same way.
- `config/pipeline.toml` — the sizes of work and their stages (ADR 0040), the same as Dovetail has without the file; a test holds them together.
- `config/projects/dovetail.toml` — the worktree recipe for this repo; the core reads it.
- `scripts/bootstrap.sh` — creates Dovetail's dirs, installs the prompts and recipe without overwriting user edits, and checks prerequisites (Claude Code ≥ 2.1.224, systemd-run caps, messaging blockers). Keep it in step with any path or format change.

Self-hosting never weakens the rules: workers on Dovetail still get a code copy apart from yours, and nothing is written into the repo at runtime beyond branches.

## How to work

1. **Plan before code.** Write the plan for a build in `docs/plan/<name>.md` (concrete: real type, module and file names; risks and open questions last) and wait for the user's explicit OK.
2. **Spikes before the code that depends on them.** Run each as a small throwaway program under `spikes/<name>/` (not a workspace member), record the result in `docs/spikes/<name>.md`, and report it. Spikes that need the user's machine, account or judgement are prepared as runnable scripts and handed to the user.
3. **Done** means `scripts/check.sh` passes (fmt, clippy, tests and mechanical rule checks). Then summarise what changed and how to try it.
4. Keep changes scoped to the task. No speculative features, no drive-by refactors.
5. User-facing decisions (UX, keys, visible naming) → ask. Implementation details with sensible defaults → decide, note in the summary.
6. Never add a dependency without stating why. Prefer the standard library and small crates.
7. **Never run real Claude Code sessions against the user's real projects** during development. Use a scratch git repo under the target dir or `/tmp`, and keep Dovetail's state under `target/dovetail-dev/` by setting `DOVETAIL_DATA_DIR`, `DOVETAIL_CONFIG_DIR`, `DOVETAIL_STATE_DIR` and `DOVETAIL_RUNTIME_DIR` (`scripts/dev.sh` does this and runs the TUI). Real sessions cost money: keep integration tests behind an opt-in flag (`DOVETAIL_LIVE_TESTS=1`) with tiny prompts.

## Conventions for skills

- **Standards:** `CODING_STANDARDS.md`, plus the hard constraints and architecture rules here. **Spec:** the task's plan in `docs/plan/`, ADR 0039 and `docs/design-v2.md`.
- **Decisions:** the decision log in `docs/design.md` is the frozen v1 baseline, never edited. New decisions that meet the `domain-modeling` ADR bar go in `docs/adr/NNNN-slug.md`, linking the spike or discussion behind them. An ADR may refine or supersede a locked decision only with the user's approval in the session, and must name the decision it changes.
- **Terms:** `GLOSSARY.md` at the repo root.
- **Spikes:** code in `spikes/<name>/`, results in `docs/spikes/`, never `prototype/` branches.
- **Commits:** the agent commits, merges to `main` and pushes on its own judgement (decided 2026-11-05). Commit messages include "(task #N)" when the work has a Dovetail task.

Which skill when:

- **Reviews:** `code-review`, then `retro`.
- **Failures:** `diagnosing-bugs`.
- **Research:** `research`.
- **Context running low:** ask the user to run `:handoff`.
- **Landing finished work:** the landing skill this project's recipe names, `config/skills/land-on-main` or `config/skills/open-pull-request`.

`retro` is user-invoked: ask the user to run it. The user runs `:handoff` in Dovetail (its chat bar catches `/handoff` too).

## Hard constraints

- **Core:** Rust stable, `rusqlite` with `bundled` (SQLite, FTS5, WAL) on a dedicated thread, `tokio` for process/IO in the core only.
- **TUI:** `ratatui` + `crossterm`, `nucleo`, `pulldown-cmark`. It redraws only when state changed. The target terminal is kitty: kitty graphics (reading-mode figures) are used there and fall back quietly elsewhere and under tmux; readability never depends on them. Only `DISAMBIGUATE_ESCAPE_CODES` (no full kitty keyboard protocol). Transparent by default; solid backgrounds on content panes are a toggle (ADR 0030 §5).
- **GUI:** React + TypeScript in a Tauri 2 window. Rust keeps the chats and formats the messages; the page holds only the messages near the screen (ADR 0039 §3–4). Keyboard-first with the TUI's keys; the mouse is never the only way.
- **Low memory:** 16 GB target machine, most of it for Claude Code. Lean dependencies. About 100 MB RSS for the TUI with its core. The GUI with its core and web engine: 500 MB target, 600 MB limit, measured as PSS (`docs/spikes/gui-tauri.md`).
- **Linux** primary. cgroup caps via `systemd-run --user`.
- **No tracked files in user repos.** All state under `~/.local/share/dovetail/`, config under `~/.config/dovetail/`. The only things Dovetail puts in a user's folder are `.dovetail/` in a working directory (ADR 0031) and `.worktrees/` in a repo (ADR 0034), each hidden through `.git/info/exclude`; it never edits `.gitignore` or any tracked file. Hooks, settings, MCP config and role prompts are passed to Claude Code as launch flags. Never use bare mode.
- **Names:** the binary, the launch flags sessions use (`dovetail mcp`, `dovetail hook`) and the state and config paths are `dovetail`; `dvtl` is only a symlink.

## Architecture rules (non-negotiable)

- Crates: plain-data API (`dovetail-api`: snapshot, events, commands, `apply()`), tools (`dovetail-tools`: MCP tool catalogue and unix-socket RPC between agents and core), core, mock core, driver, TUI, GUI (`dovetail-gui`, being built), and the `dovetail` binary. `dovetail-tui` must not depend on `dovetail-tools`. Core and clients talk only by message-passing: `Snapshot` then deltas out, `Command`s in.
- Claude Code sits behind the `SessionDriver` trait; protocol JSON is parsed in `dovetail-driver`. The stream rules (digest §3–§6) are law.
- Keys and `:` commands resolve to one `Action` enum through one keymap table. Storage goes through one DB thread. MCP tool handlers live in the core.

Standards for review: `CODING_STANDARDS.md` (the detail of these rules, code conventions, readability, testing).

## Plans

`docs/implementation-plan.md` is the v1 plan: its dependency table (§2) is still the one every dependency needs a row in. v2 builds each have their own plan in `docs/plan/`.
