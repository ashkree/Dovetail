# Dovetail architecture guide

How Dovetail works inside, for someone who built it through agents and never read the code. Part 1 is the code as it is today. Part 2 sets each layer against the v2 design (`docs/design-v2.md`) and says how much changes.

Every claim links to the file that proves it. Read the keywords first; the rest uses them without explaining again.

## Keywords

| Word | What it is | Where |
| --- | --- | --- |
| **Core** | The one part that knows and changes everything: sessions, tasks, inbox, database. It runs on its own thread. | [`engine/mod.rs`](../crates/dovetail-core/src/engine/mod.rs) |
| **Core loop** | One `loop` inside the core. Everything that changes state passes through it, one item at a time. | `Core::run` in [`engine/mod.rs`](../crates/dovetail-core/src/engine/mod.rs) |
| **Input** | One item the loop handles: a command from the UI, an event from a session, a tool call, a finished background job. | `enum Input` in [`engine/mod.rs`](../crates/dovetail-core/src/engine/mod.rs) |
| **Snapshot** | The whole state the UI may see, as one plain value: tasks, agents, inbox, chat tails. | `struct Snapshot` in [`snapshot.rs`](../crates/dovetail-api/src/snapshot.rs) |
| **Event** | One change to the snapshot, sent by the core, with a number (`seq`). | `enum Event` in [`wire.rs`](../crates/dovetail-api/src/wire.rs) |
| **`seq`** | The event's number. Each is one more than the last, so the UI can tell when it missed one. | [`apply.rs`](../crates/dovetail-api/src/apply.rs) |
| **Command** | One request from the UI to the core ("send this prompt", "allow this"). | `enum Command` in [`wire.rs`](../crates/dovetail-api/src/wire.rs) |
| **`apply()`** | The one function that folds an event into a snapshot. The UI's copy changes no other way. | [`apply.rs`](../crates/dovetail-api/src/apply.rs) |
| **CoreLink** | The UI's end of the wire: a channel to send commands, a channel to receive the snapshot and events. | `struct CoreLink` in [`wire.rs`](../crates/dovetail-api/src/wire.rs) |
| **Session** | One running agent CLI process (`claude` or `agy`) that Dovetail drives without a terminal. The coordinator, areas and helpers are sessions. | [`sessions/mod.rs`](../crates/dovetail-core/src/sessions/mod.rs) |
| **Agent** | A row in the tree: a session, or a subagent running inside one. | `struct Agent` in [`agents/agent/mod.rs`](../crates/dovetail-api/src/agents/agent/mod.rs) |
| **Driver** | The `SessionDriver` trait and its implementations (`ClaudeDriver` for Claude Code, `AgyDriver` for agy) held in the core's `Drivers` map. The core sees typed events, never JSON. | [`dovetail-driver`](../crates/dovetail-driver/src/lib.rs), [`sessions/drivers.rs`](../crates/dovetail-core/src/sessions/drivers.rs) |
| **Stream** | What a session prints: one JSON object per line (Claude Code `stream-json` NDJSON, or `agy` ACP JSON-RPC 2.0). | [`claude/parse.rs`](../crates/dovetail-driver/src/claude/parse.rs), [`agy/conversation.rs`](../crates/dovetail-driver/src/agy/conversation.rs) |
| **Control request** | A request where a session asks permission (Claude `control_request` or ACP `session/request_permission`) and waits for an answer. | `PermissionRequest` in [`event.rs`](../crates/dovetail-driver/src/event.rs) |
| **MCP bridge** | A tiny program (`dovetail mcp`) that each session starts beside it. It passes Dovetail's tool calls to the core. | [`mcp/mod.rs`](../crates/dovetail/src/mcp/mod.rs) |
| **Socket** | A local connection file, one per open project. The bridge and `dovetail add` reach the core through it, and a second screen joins there (`attach`, ADR 0039). | [`mcp/socket.rs`](../crates/dovetail-core/src/mcp/socket.rs) |
| **DB thread** | The one thread that touches SQLite. Everyone else sends it a request and waits for the answer. | [`storage/mod.rs`](../crates/dovetail-core/src/storage/mod.rs) |
| **Migration** | A numbered SQL file that moves a database one version forward. Never edited after release, never run backwards. | [`storage/migrations/`](../crates/dovetail-core/src/storage/migrations/) |
| **`registry.db`** | One small database for the whole machine: the list of projects. | `~/.local/share/dovetail/registry.db` |
| **`state.db`** | One database per project: tasks, agents, chat, inbox, research. | `~/.local/share/dovetail/projects/<id>/state.db` |
| **`usage.db`** | One database for the whole machine: what each finished turn used, how the account limits moved, which commands and tools are used, and what went wrong. Numbers and names only. | `~/.local/share/dovetail/usage.db` |
| **Worktree** | A second checkout of a repo on its own branch. Areas and helpers borrow one for a job (a **code copy**), in `<main checkout>/.worktrees/<name>`, hidden from git through `.git/info/exclude` (ADR 0034). | [`code/worktree.rs`](../crates/dovetail-core/src/code/worktree.rs) |
| **Area, job** | A lasting part of the project with its notes, and one piece of work it does through its stages, such as build, review and land (ADR 0040). Dovetail moves the job on; the sessions only say how their stage ended. | [`agents/area/run.rs`](../crates/dovetail-core/src/agents/area/run.rs) |
| **Build** | An effort's planned work: the plan, the user's go, its jobs, and "To try" until the user says "good" (ADR 0040). Only the user moves it out of its plan and out of "To try"; the rest follows from its jobs. | [`agents/area/builds.rs`](../crates/dovetail-core/src/agents/area/builds.rs) |
| **Idea** | A chat that sees the project's notes and not its code, and the page it writes (ADR 0040). It runs from Dovetail's data folder; the notes are opened and the code is closed by permission rules made at each start. Only the user's "Send to coordinator" makes the page known to another agent. | [`agents/ideas/mod.rs`](../crates/dovetail-core/src/agents/ideas/mod.rs) |
| **Try it** | Runs the recipe's `try` command in a free code copy, on the build's commit. | [`agents/area/trying.rs`](../crates/dovetail-core/src/agents/area/trying.rs) |
| **Whose turn it is** | Which job starts next, with which code copy, and who gives one back. `start_next_job` runs after every input and starts what the limits leave room for. An area's stored row names its copy, so that outlives a crash. | [`agents/area/pool.rs`](../crates/dovetail-core/src/agents/area/pool.rs) |
| **Code copy** | A worktree jobs work in, kept between jobs: `<main checkout>/.worktrees/copy-1`, `copy-2`. | [`code/copies.rs`](../crates/dovetail-core/src/code/copies.rs) |
| **Pipeline** | The sizes of work and their stages, from `pipeline.toml` and the project's own file, checked when read. The last good version stays in use, also over a restart. A build and a job keep the stages they were given. | [`settings/pipeline.rs`](../crates/dovetail-core/src/settings/pipeline.rs), [`settings/live_pipeline.rs`](../crates/dovetail-core/src/settings/live_pipeline.rs) |
| **Hook** | A command Claude Code runs at a set moment. Dovetail's hook creates the worktree for Claude slices (`agy` slices create theirs in the core before launch). | [`hook.rs`](../crates/dovetail/src/hook.rs) |
| **Recipe** | A per-project TOML file: how to set up a worktree, extra environment, which Claude profile. | [`settings/recipe.rs`](../crates/dovetail-core/src/settings/recipe.rs) |
| **Inbox** | "Needs you": permission requests, questions, finished turns, errors. | [`activity/inbox.rs`](../crates/dovetail-core/src/activity/inbox.rs) |
| **Waiter** | What is held open behind an inbox item, such as the session's pending permission request. Lives in memory only. | `enum Waiter` in [`activity/inbox.rs`](../crates/dovetail-core/src/activity/inbox.rs) |

---

# Part 1: today

## 1. The parts

```
 ┌──────────────────────────── one process: `dovetail` ────────────────────────────┐
 │                                                                                 │
 │   dovetail-tui  (terminal UI; api only, never dovetail-tools)                   │
 │        │  ▲                                                                     │
 │ Command│  │ Snapshot, then Event(seq)          = CoreLink (two channels)        │
 │        ▼  │                                                                     │
 │   dovetail-core  (one thread, one loop)                                         │
 │        │           │                  │                    ▲                    │
 │        │ requests  │ start / send     │ git, gh,           │ tool calls,        │
 │        ▼           ▼                  ▼ worktrees          │ `dovetail add`     │
 │   DB thread    dovetail-driver    blocking tasks        unix socket             │
 │   (SQLite)      (`Drivers` map)                               ▲ (dovetail-tools)   │
 └────────────────────┼──────────────────────────────────────────┼────────────────────┘
                      │ stdin / stdout, JSON lines (stream-json / ACP)
                      ▼                                          │
                `claude` / `agy` process ── starts ──► `dovetail mcp` (the bridge)
                (one per session)                        one per session
```

| Crate | Job | Knows about |
| --- | --- | --- |
| [`dovetail-api`](../crates/dovetail-api/src/lib.rs) | The vocabulary between core and UI: `Snapshot`, `Event`, `Command`, `apply()`. Data only, no behaviour beyond `apply`. | nothing else |
| [`dovetail-tools`](../crates/dovetail-tools/src/lib.rs) | The agent-to-core vocabulary: the MCP tool catalogue, role/suite gating, input validation, and unix-socket messages. Data and validation only. | api |
| [`dovetail-driver`](../crates/dovetail-driver/src/lib.rs) | Runs Claude Code (`stream-json`) and `agy` (ACP JSON-RPC) behind `SessionDriver`, turns output into typed `DriverEvent`s, writes requests back, and probes usage (`SessionDriver::usage`). A fake driver replays recorded streams for tests. | api, platform |
| [`dovetail-platform`](../crates/dovetail-platform/src/lib.rs) | What differs between Linux and macOS: folders, process facts, clipboard, link opener (ADR 0037). | nothing else |
| [`dovetail-core`](../crates/dovetail-core/src/lib.rs) | The loop, the database, sessions, inbox, workers, worktrees, tool handlers. | api, tools, driver, platform |
| [`dovetail-mock`](../crates/dovetail-mock/src/lib.rs) | A pretend core with scripted data. Hands out the same `CoreLink`, so the UI cannot tell. | api |
| [`dovetail-tui`](../crates/dovetail-tui/src/lib.rs) | The terminal UI. Keeps its own snapshot, draws it, sends commands. Must not depend on `dovetail-tools`. | api only |
| [`dovetail-gui`](../crates/dovetail-gui/src/main.rs) | The window, being built: a React page in Tauri. Rust keeps the snapshot and sends the page small views of it. Joins the core that runs the project, or starts one. | api, core, mock |
| [`dovetail`](../crates/dovetail/src/main.rs) | The binary. With no subcommand it wires core and TUI together. Subcommands: `mcp` (bridge), `hook` (worktree), `add`, `login`, `upgrade`, `usage`, `worktrees migrate` (one-off, ADR 0034), `project move` (ADR 0033). | all |

Three rules hold the design together:

1. **The UI and the core never share memory.** They exchange plain values over `CoreLink`. That is why a mock core, and later the page, can stand in without the other side changing.
2. **The UI never depends on `dovetail-tools`.** `dovetail-tui` (and `dovetail-mock`) depend only on `dovetail-api`, keeping agent tool schemas and unix-socket RPC out of client code.
3. **One loop changes state.** Slow work (git, the clipboard, a build) runs elsewhere and comes back to the loop as an `Input`. So two things never change the same state at once, and there are no locks to get wrong.

**Example.** The TUI never reads `state.db`. To show tasks it reads `snapshot.tasks`; to add one it sends `TaskCommand::Create`; the new task arrives as `TaskEvent::Upserted`. `scripts/check.sh` fails the build if the TUI writes a file or starts a process.

## 2. One chat message, end to end

You type "Start the web form" to the coordinator and press Enter.

```
 TUI                         core loop                      driver          claude / agy
  │ ConversationCommand::Prompt ─►│                           │                 │
  │                           │ prompt()                      │                 │
  │                           │  ensure_live()  (start or resume if not running)│
  │                           │  session.send(text) ─────────►│ write a line ──►│
  │                           │  add_entry_with(User)         │                 │
  │                           │   ├─► DB thread: upsert_entry │                 │
  │◄─ Event(41) Conversation(Appended)                        │                 │
  │◄─ Event(42) Agent(Upserted) (status: working)             │                 │
  │                           │                               │◄── text chunks ─│
  │                           │◄── Input::Driver(TextDelta) ──│                 │
  │                           │ queue_delta()  (held ≤ 33 ms) │                 │
  │◄─ Event(43) Conversation(AssistantDelta "Will do. ")      │                 │
  │◄─ Event(44) Conversation(AssistantDelta "The API slice…") │                 │
  │                           │◄── Input::Driver(TurnResult) ─│◄── result ──────│
  │                           │ on_result()                   │                 │
  │◄─ Event(45) Inbox(Upserted) (finished turn)               │                 │
  │◄─ Event(46) Agent(Upserted) (status: idle)                │                 │
```

Step by step, with the real names:

1. **TUI.** The chat bar pushes `ConversationCommand::Prompt { agent, text, attachments, effort }` ([`app/mod.rs`](../crates/dovetail-tui/src/app/mod.rs)); the event loop sends it on `CoreLink.commands` ([`event_loop.rs`](../crates/dovetail-tui/src/event_loop.rs)).
2. **Into the loop.** A small thread forwards it as `Input::Command` (`spawn` in [`engine/mod.rs`](../crates/dovetail-core/src/engine/mod.rs)). `Core::run` picks it up and calls `Core::command`, which calls `Core::prompt` ([`sessions/mod.rs`](../crates/dovetail-core/src/sessions/mod.rs)).
3. **To the session.** `prompt` calls `send_input`, which calls `ensure_live` (looks up the agent's `DriverKind` in `Drivers`, then starts or resumes the `claude` or `agy` process if none runs), then `session.send(...)`. The driver writes a JSON line to the process's stdin ([`claude/mod.rs`](../crates/dovetail-driver/src/claude/mod.rs), [`agy/mod.rs`](../crates/dovetail-driver/src/agy/mod.rs)).
4. **Recorded and shown.** `add_entry_with` gives the message an id, stores it through the DB thread (`Db::upsert_entry`), and emits `ConversationEvent::Appended`. `emit` adds one to `seq` and sends it.
5. **Reply streams back.** The CLI prints JSON lines. The driver's reader parses each ([`claude/parse.rs`](../crates/dovetail-driver/src/claude/parse.rs) or [`agy/conversation.rs`](../crates/dovetail-driver/src/agy/conversation.rs)) into `DriverEvent`s; a task forwards each as `Input::Driver`. `Core::on_driver` handles it. Text chunks go to `queue_delta`, which holds them up to 33 ms so the UI gets at most about 30 updates a second, then sends `ConversationEvent::AssistantDelta`.
6. **Turn ends.** `on_result` raises a "finished turn" inbox item and sets the agent idle. The finished reply is stored once, complete.
7. **TUI.** For each message, `apply(&mut snapshot, seq, event)` ([`apply.rs`](../crates/dovetail-api/src/apply.rs)) folds it in, and the screen is redrawn only because something changed.

**What `seq` is for.** Events 41, 42, 43 arrive. If 44 is lost and 45 arrives, `apply` returns `Gap` and changes nothing; the UI sends `AppCommand::Resync` and gets a fresh snapshot. The UI can never drift silently.

## 3. A tool call and a permission request

These look alike to the user but take different roads.

### A Dovetail tool call (`core_report_status`, `tasks_create`, `areas_start_job`…)

```
 session ──MCP (stdin/stdout)──► dovetail mcp ──unix socket──► core loop ──► handler
         ◄──── tool result ─────              ◄── response ───           (Core::tool)
```

1. At launch the core configures `dovetail mcp` with the agent's id and socket path: an `mcp.json` file for Claude Code, or inline `mcpServers` in `session/new` for `agy` ([`sessions/launch/mod.rs`](../crates/dovetail-core/src/sessions/launch/mod.rs)). Nothing is written into your repo.
2. When an agent calls `mcp__dovetail__core_report_status` (`mcp_dovetail_core_report_status` on `agy`), the bridge checks the arguments and sends `SocketRequestBody::ToolCall { agent, call, .. }` over the socket ([`mcp/mod.rs`](../crates/dovetail/src/mcp/mod.rs), [`socket.rs`](../crates/dovetail-tools/src/socket.rs)).
3. The socket server turns it into `Input::Tool`; the loop calls `Core::tool` ([`mcp/tools.rs`](../crates/dovetail-core/src/mcp/tools.rs)), which checks the agent's role and tool suites, does the work, and replies.

**Example.** A helper calls `core_report_status("writing tests")`. `Core::tool` sets `agent.status_line`, emits `AgentEvent::Upserted`, and answers "Status set." The tree shows the new line.

Tool calls never wait for you. `core_ask_user` puts a question in the inbox and returns at once; your answer arrives later as a normal message (ADR 0007).

### A permission request (a session wants to run `git push`)

```
 session ── permission request ──► driver ── PermissionRequest ──► core: permission_request()
   (waits)                                                            raise() → inbox item + Waiter::Control
                                                                             │
                                              you press y                    ▼
 session ◄── permission answer ─── driver ◄── answer_control() ◄── InboxCommand::AnswerPermission
```

1. The CLI asks permission and waits (a `control_request` from `claude`, or an ACP `session/request_permission` from `agy`). The driver emits `DriverEvent::PermissionRequest`; it never waits itself, so the stream keeps flowing and other requests can arrive meanwhile (stream rule 3).
2. `Core::permission_request` ([`activity/inbox.rs`](../crates/dovetail-core/src/activity/inbox.rs)) calls `raise`, which stores an `inbox_items` row, emits `InboxEvent::Upserted`, and keeps a `Waiter::Control` in memory holding the request's id.
3. You answer. The UI sends `InboxCommand::AnswerPermission { item, answer }`. `Core::answer_permission` resolves the item (`InboxEvent::Resolved`) and calls `session.answer_control(...)`; the driver writes the answer and the session carries on.

**Example.** The coordinator runs `gh pr merge 42`. The launch settings force that command to ask, so an item "Bash: gh pr merge 42" appears in Needs you. `y` lets the merge run; `d` denies it and the session is told why.

**Why the Waiter matters.** The pending request lives inside the session process. If Dovetail restarts, that process is gone, so the request cannot be answered any more. The row in the database is marked "expired at restart" and you get an Activity note instead (section 5).

## 4. The database

Three files. All access goes through the DB thread: callers use typed methods such as `Db::create_task` and never write SQL themselves ([`storage/mod.rs`](../crates/dovetail-core/src/storage/mod.rs)).

```
 ~/.local/share/dovetail/
 ├── registry.db                      one for the machine
 │     projects (id, name, account, working_dir, last_opened_ms)
 │     repos (id, project_id, name, path, git_common_dir, root_commits, remotes)
 │
 ├── usage.db                         one for the machine; safe to delete
 │     turns (one row per model used in a finished turn: project, agent, tokens, cost)
 │     limits (one row per change of an account limit)
 │     features (how often each command and tool was used, per day and project)
 │     problems (crashes, failed turns and the like, kept 30 days; no error text)
 │
 └── projects/<id>/
       ├── state.db                   one per project
       ├── worktrees/<slice>/         slice checkouts from before ADR 0034, until
       │                              `dovetail worktrees migrate` moves them to
       │                              <repo>/.worktrees/<slice>/
       ├── handoff.md                 the latest handoff, short-lived (ADR 0032)
       └── research/                  readable copies of findings
```

### What hangs off what in `state.db`

This is the shape up to version 16. Version 17, added with this guide, puts `efforts` and `criteria` above `tasks`; see Part 2, "Work model".

```
 tasks ─┬─◄ task_deps            (this task waits for that one)
        ├─◄ task_related         (pairs)
        ├─◄ decisions ─◄ decision_evidence ─► findings / sources
        ├─◄ agents               (agents.task_id, may be empty)
        ├─◄ slice_queue          (only read at open: slices that waited at the update)
        ├─◄ maps ─◄ map_versions   (legacy rows, unused since ADR 0032)
        ├─◄ research_rounds ─◄ findings ─◄ finding_sources ─► sources
        └─◄ reports

 agents ─┬─◄ conversation_entries   (agent_id; chat text only, never tool output)
         ├─◄ inbox_items            (agent_id; the item itself is JSON in `payload`)
         ├─◄ activity, messages     (feeds)
         └─◄ todo_items             (who created each native to-do)

 standalone: coordinator_notes (messages held for a coordinator that is not running),
             kept_worktrees, unfiled_findings ─◄ unfiled_finding_sources
```

`A ─◄ B` means "B rows point at an A row".

| Table | One row is | Written by |
| --- | --- | --- |
| `tasks` | One of your tasks: title, status, bucket, notes, PR number | [`tracking/db/tasks.rs`](../crates/dovetail-core/src/tracking/db/tasks.rs) |
| `agents` | A coordinator, area, helper, old slice or subagent, with its driver, session id, transcript path, worktree, cost, status | [`storage/sessions.rs`](../crates/dovetail-core/src/storage/sessions.rs) |
| `conversation_entries` | One chat line of one agent | [`storage/sessions.rs`](../crates/dovetail-core/src/storage/sessions.rs) |
| `inbox_items` | One Needs-you item; `resolved_ms` is set when it is answered | [`storage/sessions.rs`](../crates/dovetail-core/src/storage/sessions.rs) |
| `decisions` | One decision-log entry; never edited, only superseded | [`tracking/db/tasks.rs`](../crates/dovetail-core/src/tracking/db/tasks.rs) |
| `research_rounds`, `findings`, `sources`, `reports` | Research: a round of subagents, what each reported, what each read, the written report | [`research/db.rs`](../crates/dovetail-core/src/research/db.rs) |
| `maps`, `map_versions` | Legacy: maps drawn before ADR 0032 dropped them; kept, never read | migration `0012_maps.sql` |

**Example: one helper's footprint.** A small job on task 52 writes: one `areas` row with `helper = 1`, one `jobs` row (its stages, branch `dovetail/helper-1-9`, brief), one `agents` row (`id = area-7`, `task_id = 52`), `conversation_entries` for what it is told, and sets `tasks.status` of 52 to `in_progress`. When the job is over, `areas.closed_ms` and `agents.closed_ms` are set.

**What is not in the database.** The full transcript (each CLI keeps its own; Dovetail stores its path), tool output (only one summary line per turn), memory use, and the Waiters.

**Migrations.** Each database stores its version number. On open, `migrate` runs every file after that number, each in its own transaction ([`storage/mod.rs`](../crates/dovetail-core/src/storage/mod.rs)). A database from a newer Dovetail is refused, never touched. A test fails the build if the files are not numbered 0001…N in order.

## 5. Start, restart and crash

### Start

```
 dovetail (in a repo)
   1. read config.toml, open registry.db, find the project for this folder   engine/start.rs: start
   2. dovetail_core::spawn → open state.db (run migrations), bind the socket engine/mod.rs: spawn
   3. core thread: Core::load  → agents, chat tails, queue, open inbox items engine/mod.rs: load
   4. send Hello + Snapshot    → the UI can draw                              send_snapshot
   5. reconcile                → deal with what a previous run left behind    sessions/restore.rs
   6. coordinator resumes; old slices resume when first touched (ensure_live)
```

The first frame never waits for git, `systemd` or the CLI: those checks run after the snapshot.

### Quit, then open again

Quitting stops every session; Dovetail waits up to 10 s for them to exit ([`engine/shutdown.rs`](../crates/dovetail-core/src/engine/shutdown.rs)). State stays on disk exactly as it was. On the next open:

| Left behind | What `reconcile` does ([`sessions/restore.rs`](../crates/dovetail-core/src/sessions/restore.rs)) |
| --- | --- |
| An agent stored as "working" | Its turn was cut off. One inbox item with its last prompt. It is **never continued automatically**. |
| A pending permission request | Expired (the process that asked is gone). Activity note. |
| A pending question | Stays; your answer is sent as a normal message. |
| A slice whose worktree folder is gone | Archived, with an Activity note. |
| A worktree no agent owns | One inbox item: `y` removes it, `d` keeps it for good. Nothing is deleted without `y`. |
| Notes for a coordinator that was not running | Delivered when it next starts. |

Sessions resume with their driver's own resume: Claude Code uses the session id Dovetail chose at first start, while `agy` picks its conversation id on its first `Init` and resumes by that id via `session/resume`. Switching the coordinator between drivers (`ModelCommand::SwitchDriver`, confirmed in the grouped `/model` picker) runs through `:fresh` (`agents/journal/`), seeding the new session with the handoff (or Dovetail's facts and the old transcript path when the outgoing session cannot answer) or starting clean. agy's model list is saved in `registry.db` and refreshed in the background by `agy models` (`agents/agy_models.rs`), so the picker has agy rows at start. Usage limits for both drivers are probed on demand via `StatusCommand::LoadUsage` (`:usage` / `/usage`), which runs `SessionDriver::usage` concurrently and returns `StatusEvent::UsageLoaded` ([`activity/usage.rs`](../crates/dovetail-core/src/activity/usage.rs)).

**Example.** You quit while the area `web` is mid-turn and a `git push` approval is waiting. Next open: its job is stopped, with its branch and code copy kept, and the approval has expired, with a note in Activity. You send `web` a message; `ensure_live` resumes its session and the job goes on.

### Crash

A crash of Dovetail is the same as a quit, because nothing important lives only in memory: every chat line, inbox item and agent change is written as it happens. What is lost is small and known: text still streaming (the entry is stored when complete) and the Waiters.

A crash of one session process is handled live: `on_exit` ([`sessions/mod.rs`](../crates/dovetail-core/src/sessions/mod.rs)) raises an Error item with the last lines of its error output. If the kernel killed it for memory, [`sessions/oom.rs`](../crates/dovetail-core/src/sessions/oom.rs) says so and restarts it once.

---

# Part 2: today against v2

The v2 design keeps the skeleton of Part 1: one loop, `Snapshot`/`Event`/`Command`, the driver, the DB thread, the bridge. It changes what a project is and adds a layer above tasks. **On the client, [ADR 0039](adr/0039-gui-main-client.md) (2026-12-25) replaces what this part says about a web page and the TUI as main client:** a GUI (React in a Tauri window, core in the same process) becomes the main client, and the TUI gets fixes only until it is ready.

Size: **S** = days, additive. **M** = about a week, touches existing paths. **L** = more than a week, or changes how something fundamental works.

| Layer | Today | v2 | Change | Size | Decided in |
| --- | --- | --- | --- | --- | --- |
| UI | Terminal UI in the same process | The same TUI, with v2 views and ADR 0030 §5 readability; plus one local page (reader, then canvases) | TUI views after the design session. Page: a small HTTP server in the core on `127.0.0.1`. The Tauri GUI is shelved on `gui-shelved`. | L | ADR 0030 |
| Core / UI seam | Two Rust channels | Channels for the TUI; the same messages as JSON for the page | `apply` in `dovetail-api` is the one reducer. TypeScript generation and a second `apply` were shelved to `gui-shelved` (task #52) and return with the page. | S | ADR 0023, ADR 0030 |
| Process | One process: TUI and core | The same until `dovetail serve`, built last; clients then attach over the project socket | Socket carries commands and an update stream to several clients, a snapshot on attach, a core that outlives its clients | L | ADR 0020, ADR 0030 |
| Project | A folder; one repo in the `projects` row | A name, 0..n repos, one account | New `repos` table; opening by id, not by folder. **Built.** | M | ADR 0021 |
| Coordinator | Runs in the repo's main checkout | Runs in its own folder, every repo attached | New working folder means a fresh coordinator session once. **Built.** | M | ADR 0021 |
| Worker | Worktree of *the* repo | Code copy of one named repo | `areas_start_job` has `repo`; `jobs.repo_id`. **Built.** | S | ADR 0021 |
| Work model | Tasks in buckets | Efforts → criteria → tasks; buckets dropped | New tables, types, commands. **Built in this change.** Dropping buckets comes with the TUI's v2 views. | M | this PR, ADR 0030 |
| Chat | One conversation per agent, no tags | One coordinator chat; every line has an effort tag | `conversation_entries.effort_id`. **Built in this change.** | S | this PR |
| Task status | Set by hand, except "in progress" on slice start | Dovetail sets all of it | New `review` status; PR state drives the transitions. **Built** (stacked PR). | M | ADR 0024 |
| Session names | `coordinator`, same in every project | Unique per project: `<project>.<name>` | Changes what Claude Code sees as the name. **Built** (stacked PR). | S | ADR 0022 |
| Slice → coordinator | Claude Code's own messaging | A Dovetail tool | New tool `coordination_report`; role prompts change. **Built** (stacked PR). | M | ADR 0022 |
| Canvas | None | Canvases with cards that point at rows | New tables, commands and tools | L | ADR 0025 |
| Driver | NDJSON stream behind `SessionDriver` | Same | One new launch flag per attached repo (`--add-dir`). **Built.** | S | ADR 0021 |
| Database engine | SQLite, one thread, forward-only migrations | Same | — | — | — |
| MCP bridge, socket, hooks | As in section 3 | Same | — | — | — |

## Before and after

### Projects

```
 TODAY                                   V2
 registry.db                             registry.db
 └── projects                            ├── projects (id, name, account)
       id, name, kind,                   └── repos (id, project_id, name, path, git_common_dir)
       repo_path, git_common_dir
       (exactly one repo, or none)       "Shopfront" → shopfront-api, shopfront-web
                                         "Market notes" → no repos
 coordinator cwd: the repo               coordinator cwd: projects/<id>/home/, repos attached
 worker: worktree of the repo            worker: code copy of ONE repo, named at start
```

**Example.** Today, starting a worker needs only a task, because there is one repo. In v2 the coordinator calls `areas_start_job { task: 12, brief: "…", size: "small", repo: "shopfront-api" }`. With one repo the argument can be left out, so today's projects behave as before.

### Work model

```
 TODAY                          V2 (built in this change, not shown in the TUI)
 tasks                          efforts ─┬─◄ criteria   (open → claimed → met)
 (bucket: now / next / later)            └─◄ tasks      (tasks.effort_id, tasks.criterion_id)
                                conversation_entries.effort_id   (the effort tag)
```

**Example.** Effort `guest-checkout` (kind feature) has criterion 3 "pay as guest end to end". Task 52 "API: guest order endpoint" serves criterion 3. The agent claims criterion 3 with evidence "PR #41, test `guest_pays`": state `claimed`. You approve: state `met`. Only your command can do that last step; there is no tool for it.

Existing tasks land in one effort named `unsorted`. Existing chat lines keep no tag.

### How the page talks to the core

```
 TODAY                                    V2 (planned, ADR 0030 §4)
 TUI ── std channel ──► core              TUI ── std channel ──► core ◄── Command (JSON) ── page
 TUI ◄── std channel ── core              TUI ◄── std channel ── core ── ServerMsg (JSON) ─► page
        (same process)                     (TUI and core in one process; page in a browser tab,
                                            over HTTP on 127.0.0.1)
```

Nothing new is invented: `ServerMsg` and `Command` already have JSON forms, and the page will need a `CoreLink` ("subscribe", "send") and its own types and `apply`, which come back from the shelved TypeScript code on `gui-shelved`. The page follows the TUI's focus. When `dovetail serve` lands, the TUI moves from channels to the project socket.

### Task status

```
 TODAY   todo ──slice starts──► in_progress ──you mark it──► done
 V2      todo ──agent starts──► in_progress ──PR open──► review ──PR merged──► done
```

The first arrow exists today (`start_next_job` in [`agents/area/pool.rs`](../crates/dovetail-core/src/agents/area/pool.rs)). The core already learns when a PR opens or merges (`on_worktree_gathered` in [`code/worktree_info.rs`](../crates/dovetail-core/src/code/worktree_info.rs)); v2 connects that to the task.

## What was built, and what waits

Built in this change: migration `0017`, the effort and criterion types, their commands and events, `apply`, the core handlers, and the effort tag on chat lines. No screen changes.

Decided and approved, not built yet: ADRs 0021 to 0025 in [`docs/adr/`](adr/), and ADR 0030's v2 TUI views, page and daemon. ADR 0023 (the Tauri shell) is superseded and ADR 0026 (previews) withdrawn.
