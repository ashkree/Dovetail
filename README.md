# Dovetail

> Status: **v1 built (M1–M15); v2 under way in the TUI** (ADR 0030). See "Status and open items".

A keyboard-driven terminal UI, written in Rust, for running many coding agents across a project at the same time — **Claude Code** (stream-json) and **`agy`** (Antigravity over ACP): a **coordinator** you work with directly, plus the sessions and subagents doing the rest of the work. Work is organised into **efforts** with goals and acceptance criteria. Run it as `dovetail`, or `dvtl` for short.

It replaces a hand-built setup of tmux, fzf and window juggling with one app that tracks your tasks, knows what every agent is doing, and brings anything that needs you into a single inbox.

## Why

Running a coordinator and several worker sessions in tmux works, but:

- You can't tell which session is working, idle, or blocked on you without visiting each pane.
- Questions and approvals get buried at the end of long turns in panes you aren't looking at.
- Coordination lives in chat. Two sessions can both believe they own the same PR, and nothing stops them.
- Opening, naming and tracking sessions is manual.
- At that speed it's hard to keep in mind what's in flight, what's next, and what you've already finished.
- Subagents that sessions spawn on their own are invisible.

Dovetail keeps the parts that work (Claude Code, `agy`, native cross-session messaging, a neovim-style workflow) and adds the missing layer: task tracking, real status, one inbox, and enforced coordination.

## What it does

- **Tracks your tasks.** Each project has a task list: status, dependencies, notes and a linked PR. Tasks can exist before any agent touches them (ideas, follow-ups). This is the main view, also as a full-screen tree of efforts, their tasks and agents (`<leader>e`).
- **Shows every agent under its task.** Full sessions and the subagents they spawn appear in one tree. Background subagents show their progress, summary and cost; sessions and foreground subagents also show their to-do items from the agent's native task list.
- **Uses the right kind of agent.** Quick, self-contained work runs as subagents, chosen by the parent session. Areas, each with its part of the code and its notes, and helpers for small work run as full sessions.
- **Runs sessions headless across drivers.** The app drives each session over structured protocols behind `SessionDriver` — Claude Code (stream-json) and `agy` (ACP JSON-RPC 2.0) — so it sees messages, tool calls and permission requests as events instead of screen text. Switch drivers and models from the grouped model picker (`/model`) and check per-driver usage limits (`/usage`).
- **Coordinator first.** The coordinator runs in the project's working directory (with `.dovetail/`), with project repos attached for reading (`--add-dir`) rather than editing checkouts directly (ADR 0031). It gets the main pane and is always running, and a focus mode shows nothing else. Other agents come to you when they need something.
- **Two-tier inbox.** "Needs you" holds permission requests, questions, finished turns and errors. A separate Activity feed holds pushes, CI and messages between sessions.
- **Quiet by default.** Sessions run in Claude Code's auto mode, where a classifier approves routine actions, so few requests reach you. Any agent can be switched to a stricter mode with one key.
- **Inline approvals.** Answer the requests that do come up from the inbox with a single key, with the request's context shown alongside.
- **Code copies.** Work is done in git worktrees inside the repo, at `<repo>/.worktrees/` (ADR 0034), which workers borrow for a job. On a slice from before that in the task tree, `e` opens it in your editor, `y` copies its path and `dd` archives the slice (the core removes the worktree, asking first if work is unpushed).
- **Quick capture.** `<leader>t` (or `dovetail add [--project <id>]` from a shell) turns one line like `fix eval key leak !p1 @now #1231` into a task. Anything without an effort lands in the Unsorted effort, to be sorted later.
- **Built for reading.** Conversations render in an 88-column centred prose column with 4-column margins, real spacing, markdown styling plus a colour for each kind of emphasis on soft off-white text, box-drawn fitted tables, folded tool chatter and turn-by-turn navigation (D49). Wide tables, code and diagrams never wrap: they scroll sideways (syntax-highlighted code blocks are planned for the TUI renderer update). Your terminal's own background shows by default, with solid backgrounds on content panes as a toggle (ADR 0030 §5). Kitty graphics are used for reading-mode figures and degrade quietly elsewhere. Anything a terminal draws badly will open in a local reader page in your browser.
- **Fresh context, never lost work.** Dovetail shows how full each agent's context is. A full coordinator is replaced by a fresh session seeded with a written handoff. Handoffs are internal and short-lived; nothing is kept as a daily journal (ADR 0032).
- **Remembers for you.** Each task keeps your notes and a log of decisions, written by you and by the agents as they decide things. One search (`<leader>/`) covers notes, decisions, inbox, messages and conversation text, and keeps history after Claude Code clears old transcripts.
- **A helper for grilling sessions.** When the coordinator starts grilling you, a read-only side chat opens next to it in the side panel for quick lookups, so the grill keeps going and the coordinator's context stays clean.
- **Enforced coordination.** A small set of tools the sessions call, served by the app over MCP and grouped in suites per role: `core_ask_user`, `core_add_option`, `core_withdraw_question`, `core_report_status`, `core_log_decision`, `tasks_*`, `project_*`, `research_*`, plus `coordination_*` for reporting and claiming acceptance criteria. Inspect and manage MCP servers from the Telescope-style `/mcp` (`:mcp`) menu.
- **Take over any session.** Drop into native `claude --resume` for hands-on work, then hand it back.
- **Project persistence.** Close everything at the end of the day; reopen tomorrow and your tasks, agents, ownership and conversations are all back.

## Install & quick start

```bash
# 1. Create Dovetail's directories, install role prompts and project recipe, and check prerequisites
scripts/bootstrap.sh

# 2. Build and install `dovetail` (with the `dvtl` symlink) and the window, `dovetail-gui`, into ~/.local/bin
scripts/install.sh

# 3. Launch Dovetail (opens Home outside a project, or the current project inside one)
dvtl
```

Make sure `~/.local/bin` is on your `PATH`. To rebuild and install a newer `origin/main` later, run `dovetail upgrade` from a shell or `:upgrade` inside the TUI.

To see what used up your Claude and Gemini limits in the last week, and what went wrong, run `dovetail usage`. It works while Dovetail is open.

- `--days 30` looks further back.
- `--by agent` or `--by model` splits the use another way.
- `--features` shows how often each command and tool was used.

### The window

`scripts/install.sh` also installs `dovetail-gui`, Dovetail in a window of its own. It can join a project that is open in the terminal app. Start it from the app menu on Linux ("Dovetail"), or with `dovetail-gui` in a terminal.

Building it needs two things more:

- **Node.js** 22 or newer, with npm.
- **On Linux, WebKitGTK 4.1** with its development files: `webkit2gtk-4.1` on Arch, `libwebkit2gtk-4.1-dev` on Debian and Ubuntu.

Without them the script says what is missing and installs the terminal app alone.

On Linux the processor draws the window, which saves memory. To use the graphics driver instead, add this to `~/.config/dovetail/config.toml` and open the window again:

```toml
[window]
graphics_driver = true
```

### On macOS

Dovetail runs natively on a Mac (ADR 0037), built from source. You need:

- **Apple's command-line tools:** `xcode-select --install`
- **Rust**, from [rustup.rs](https://rustup.rs)
- **[kitty](https://sw.kovidgoyal.net/kitty/)**, the supported terminal
- **Claude Code** v2.1.224 or later, logged in: run `claude` once

Then, in kitty:

```bash
git clone https://github.com/ashkree/Dovetail.git
cd Dovetail
scripts/bootstrap.sh
scripts/install.sh
dvtl
```

If `dvtl` is not found, add `~/.local/bin` to your `PATH` and open a new window:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zprofile
```

The folders are the same as on Linux: `~/.config/dovetail`, `~/.local/share/dovetail` and `~/.local/state/dovetail`. Only the sockets move, to `~/.local/state/dovetail/run/`. To keep your settings, copy `~/.config/dovetail/config.toml` from the other machine, then add your projects again; projects and history do not move between machines. `agy` sessions are not supported on macOS yet.

## Interaction model

Modal, neovim-style, no mouse required.

| Keys | Action |
| --- | --- |
| `h` `j` `k` `l` | Move between panes |
| `i` / `Esc` | Chat with the focused session (coordinator by default) / back to Normal |
| `:` | Command mode |
| `Space` | Leader. Mnemonic groups with a which-key popup |
| `<leader><leader>` | Picker over sessions, inbox and messages |
| `<leader>c` / `<leader>n` | Jump to coordinator / inbox |
| `<leader>ss` | Telescope-style agent switcher with a live conversation preview |
| `<leader><Tab>` | Toggle between the current agent and the previous one |
| `<leader>s…` | Sessions: new helper, take over, interrupt, cycle permission mode |
| `<leader>e` / `<leader>z` | Efforts tree / focus mode |
| `<leader>h` / `:home` | Home: recent projects on `1`–`9` and one-key actions (also the first screen outside a project) |
| `<leader>t` | Quick capture a task |
| `<leader>/` | Search everything |
| `<leader>r` | Reading mode: library, report and Ask side by side |
| `]s` / `[s` · `gd` · `gx` | In reading mode: next / previous citation · open the cited finding or source · open the source in a browser |
| `<leader>sq` / `:ask` · `<leader>?` | Ask a read-only side chat · show or hide the side panel with your side chats |
| `/model` / `:model` | Grouped model and driver picker (with effort level) |
| `/mcp` / `:mcp` | Telescope-style MCP server menu (status, tools, reconnect, log in) |
| `/usage` / `:usage` | Per-driver usage limits for Claude Code and `agy` |
| Inbox: `y` `A` `d` `D` `r` `x` | Allow once, always allow (Shift-a), deny, deny with reason, reply, dismiss |

## Design principles

- **Low memory.** Built for a 16 GB machine. The app itself is small; the real cost is agent processes, so quick work runs as subagents inside their parent's process (measured at about 20–25 MB each, against about 210 MB per separate Claude Code session), each session runs under a hard memory cap, and memory use is shown per session.
- **Isolated working directories and worktrees.** The coordinator runs in the project's working directory (`.dovetail/`) with project repos attached read-only via `--add-dir` (ADR 0031). Each job runs in its own git worktree at `<repo>/.worktrees/` (ADR 0034), so no two agents edit the same files; isolation checks block edits back into the main checkout. Files like `.env` are symlinked into each new worktree, and an optional setup command runs before the slice starts.
- **No tracked files in your repos.** Both `.dovetail/` and `<repo>/.worktrees/` are hidden through `.git/info/exclude`; Dovetail never edits `.gitignore` or any tracked file. All other state (`registry.db`, `usage.db`, `state.db`, logs) lives under `~/.local/share/dovetail/`, and role prompts and per-project setup under `~/.config/dovetail/`. Hooks, settings, MCP config and role prompts are passed to sessions at launch.
- **One project at a time.** Focus on the feature in front of you.
- **Built to grow.** The core sits behind an internal API, so it can later run as a daemon on a remote dev box with the TUI attached over SSH.

## Architecture at a glance

```
TUI (buffers, modes, keymap)
   │ actions
Core ── SQLite (registry.db, usage.db + state.db per project)
   │ stream-json / ACP over stdio     ▲ unix socket
Agent sessions (Claude Code / agy) ──MCP tools──► MCP bridge (dovetail mcp, one per session)
   └── native messaging between sessions (per-session unix sockets)
```

- **Language:** Rust (ratatui, tokio, rusqlite, nucleo)
- **Storage:** SQLite; conversations stay in each driver's own transcripts and are referenced, not copied
- **Session driver:** `dovetail-driver` implements `SessionDriver` directly for Claude Code (stream-json) and `agy` (ACP JSON-RPC 2.0), plus a `FakeDriver` for fixture-based tests
- **Diagrams:** left to external tools such as Excalidraw MCP; Dovetail's built-in maps were dropped (ADR 0032)

## Requirements

- Linux (cgroup memory caps use `systemd-run --user`), or macOS (see [On macOS](#on-macos))
- Claude Code v2.1.224 or later (native cross-session messaging); `agy` (Antigravity) is optional for ACP sessions
- A terminal emulator. Kitty is the target (reading-mode figure graphics); other terminals work and degrade quietly
- A browser, for the reader page and canvases (planned)

## Roadmap

- **v1:** task tracker with a kanban board (since replaced by the efforts tree, ADR 0032), P-levels, Now / Next / Later buckets and quick capture; agent tree with subagent progress; to-do items from Claude's native task list; headless sessions in auto mode with a per-agent mode switch; one worktree per slice with its worktree opened from the tree; fixed layout and focus mode; Telescope-style session switcher; inbox with inline approvals; take-over; project persistence; memory caps and context fill per agent; readability theme; `core_ask_user` and `core_report_status`; role prompts for coordinator and slices
- **v1.1:** **research first** (automatic capture of every research subagent's full output and the sources it read, rounds with a `brief.md`, cited reports, ideas and decisions as inbox proposals with evidence, reading mode, tangents, and tool suites; see `docs/research.md`), then fresh starts with handoffs (the daily review cycle was retired, ADR 0032), side-chat helper for grilling, task notes and decision log, search across everything, PR ownership tools, configurable keymap and theme, Dovetail plugin with skills for procedures
- **v2** (`docs/design-v2.md`, ADR 0030), in order: terminal readability (88-column centred prose, 4-column margins, box-drawn fitted tables, sideways-scrolling wide blocks, syntax-highlighted code blocks, transparent default with solid-background toggle) and a TUI design session; then efforts in the TUI (project → efforts → tasks → agents, one project chat with effort tags, an effort screen; buckets dropped); then one local page the core serves, a reader for long reports and diagrams and then canvases; then the daemon, `dovetail serve`, for remote attach over SSH and tmux
- **Later:** automation rules, window splits, Visual mode, Lua configuration, idle reaping of slice sessions, checklists for background subagents, a neovim-based editor and file tree for reviewing agent work
- **Backlog (after v1):** cost and budget caps, long-running jobs view, PR panel, task templates, summary cards, desktop notifications, read aloud, PR stack view, quiet hours, broadcast to slices

## Status and open items

All design decisions are made; the full design and decision log live in the design docs. The order of work is in `docs/adr/0030-tui-main-client.md` and `docs/implementation-plan.md`.

- **Built on `main`:**
  - v1 milestones M1–M15 (TUI, storage, driver, permissions, slices, MCP tools, self-hosting, subagents, caps, take-over; the kanban board and built-in maps were later dropped, ADR 0032)
  - Reading mode and research (ADRs 0015–0018), side chats (ADR 0011), handoffs (ADR 0012, daily journal retired by ADR 0032), `:upgrade` (ADR 0014), tool suites (ADR 0016)
  - `agy` driver over ACP with driver switching, grouped `/model` picker, per-driver `/usage` limits and subagents
  - Home screen (`<leader>h` / `:home`), Efforts tree (`<leader>e`), Telescope-style `/mcp` menu
  - Project working directory (ADR 0031), project repo management (`move`, `merge`, `add-repo`, `set-dir`, `rename-repo`; ADR 0033), `<repo>/.worktrees/` slice worktrees (ADR 0034), and the domain-structured crate layout
- **Next:** a new GUI as the main client, React in a Tauri window (ADR 0039). The terminal UI keeps working and gets fixes until the GUI is ready. An earlier GUI is on the `gui-shelved` branch.
- **Open:** daily-driver polish of the TUI, the 100 MB RSS target, and S6 (does a short role prompt make agents use `core_ask_user` reliably).

## Repository layout

- `crates/dovetail-api/` — plain-data protocol between core and UI: `Snapshot`, `Event`, `Command` and the `apply()` reducer
- `crates/dovetail-tools/` — MCP tool catalogue and unix-socket RPC between agents and core
- `crates/dovetail-mock/` — `MockCore`, a seeded stand-in for the core that speaks the same protocol
- `crates/dovetail-platform/` — what differs between Linux and macOS: folders, process facts, clipboard, link opener
- `crates/dovetail-core/` — sessions, storage, worktrees and MCP tool handlers
- `crates/dovetail-driver/` — `SessionDriver` implementations for Claude Code (stream-json), `agy` (ACP), and `FakeDriver`; recorded stream fixtures in `tests/fixtures/`
- `crates/dovetail-tui/` — the terminal UI; depends only on `dovetail-api`
- `crates/dovetail/` — the `dovetail` binary (TUI, `add`, `login`, `upgrade`, `project`, `worktrees`, `mcp`, `hook`); `scripts/install.sh` adds a `dvtl` symlink
- `scripts/` — `bootstrap.sh`, `install.sh`, `check.sh`, `dev.sh`, `live-checks.sh`, `rss-check.sh`
- `config/` — role and stage prompts, the stages of work (`pipeline.toml`) and the project recipe that `bootstrap.sh` installs
- `spikes/` — throwaway spike programs, outside the workspace
- `docs/design-v2.md` — v2 baseline (efforts, multi-repo projects, canvases)
- `docs/architecture.md` — map of crates and data flow
- `docs/implementation-plan.md` — v1 milestones and dependency table
- `docs/ui-session-brief.md` — detailed UI spec
- `docs/design.md` — snapshot of the v1 design doc (decision log, architecture, spike results)
