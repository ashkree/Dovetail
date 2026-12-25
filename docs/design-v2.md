# Dovetail v2 — Design

Agreed with the user in the grilling session of 2026-11-15. This is the new baseline. `docs/design.md` stays as the frozen v1 baseline and is never edited; where the two differ, this file wins. ADRs written after this file win over it on the decision they name.

ADR 0030 (2026-11-18) made the TUI the main client again and shelved the GUI. §1, §2, §7, §8 and §9 are rewritten to match it.

**ADR 0039 (2026-12-25) wins over this document on the client:** a new GUI becomes the main client, and the web page is dropped. **ADR 0038 wins on workers:** areas replace slices once built.

Anything this file does not decide is listed under [Open points](#open-points). Do not fill those in from guesswork.

---

## 1. Goal

By **mid-December 2026** the user's daily brainstorming and coding run in Dovetail's TUI, including building Dovetail itself.

- **The TUI is the main client** (ADR 0030). It is no longer frozen: polishing it comes first, and new features are built in it.
- **Long reading and canvases** go to one local page the core serves (§7).
- **SSH and tmux use** come with the daemon, `dovetail serve`, which is built last.
- **Open v1 checks:** only those that test the core stay open: worktree cleanup, out-of-memory recovery, subagent cost. M16's working week stays dropped. The 100 MB RSS target is back.

## 2. App

| | v2 |
| --- | --- |
| Client | The TUI (`ratatui` + `crossterm`). The target terminal is kitty; other terminals fall back quietly |
| Page | One local web page served by the core on `127.0.0.1`: the reader, then canvases (React + TypeScript, React Flow) |
| Core | Hosted **in-process** by the TUI. `dovetail serve` comes last |
| Input | Keyboard-first, modal (Normal / Insert, Space leader), one `Action` table. In the TUI the mouse wheel scrolls the pane under the pointer, and the mouse does nothing else. On the page the mouse is welcome on the canvas but is never the only way |
| Memory budget | About 100 MB RSS for the TUI with its core. The browser tab is the user's own and is not budgeted |

ADR 0030 supersedes ADR 0019's Companion, ADR 0020's GUI and ADR 0023's Tauri shell. A GUI may come back later as one more client of the core.

```
TUI process (dovetail, also dvtl)
├── TUI (ratatui)                      ── Commands in / Snapshot + events out
├── page server (127.0.0.1, planned)   ── reader and canvases in a browser tab, same API types
└── core (Rust, in-process)
      ├── SQLite on one DB thread
      ├── SessionDriver ── headless Claude Code sessions (NDJSON)
      └── dovetail mcp  ◄── MCP tools from the sessions
```

## 3. Structure

### Terms

- **Home**: the first screen. It lists all projects, like the Google Docs file list. Entering a project opens its workspace. In the TUI it is a provisional start screen: `dvtl` opens it and `dvtl <project>` goes straight into a project (ADR 0030; the design session settles it).
- **Project**: a named workspace. It holds one optional working directory, any number of repos (including none) and one Claude account (ADR 0031). Opening Dovetail in its working directory or one of its repos finds it; a moved repo is re-pointed, never re-registered (ADR 0033).
- **Repo**: a git repository attached to a project.
- **Account**: the Claude Code account a project's sessions run under (v1's "profile", ADR 0009).
- **Effort**: one line of work in a project. It has a kind (feature, fix, cleanup, research, experiment), a defining question or goal, and acceptance criteria.
- **Task**: every task belongs to an effort.
- **Slice**: works in exactly one repo, with one worktree. An effort may have slices in several repos.
- **Coordinator**: one per project. It runs in the project's state folder with every repo attached as an extra directory.
- **Inbox**: per project. A cross-project or per-account inbox is later.

Tree: **project → efforts → tasks → agents**.

### Example: a project with two repos

```
Home
├── Shopfront                       account: work
│   repos: shopfront-api, shopfront-web
│   coordinator  (cwd: Shopfront's state folder; both repos attached)
│   │
│   ├── Effort  "Guest checkout"    kind: feature
│   │   goal: a buyer can pay without an account
│   │   criteria: [ ] pay as guest end to end   [ ] order email sent
│   │   ├── Task  API: guest order endpoint
│   │   │     └── slice  (repo shopfront-api, own worktree)
│   │   └── Task  Web: guest checkout form
│   │         └── slice  (repo shopfront-web, own worktree)
│   │
│   └── Effort  "Which payment provider?"   kind: research
│       └── Task  Compare three providers
│             └── subagents (under the coordinator)
│
├── Market notes                    account: personal
│   repos: none                     (research only)
│
└── Dovetail                        account: personal
    repos: dovetail
```

### Migration from v1

- Each existing project becomes a one-repo project (its repo is the v1 project's repo).
- Existing tasks move into an effort called **Unsorted**, which the user sorts by hand.

## 4. Staying on track

The user's drift is context switching: they start new lines of work while agents run and lose the thread on return. Everything in this section serves that.

### One chat per project, every message tagged

- One coordinator chat per project, not one per effort.
- Every message carries an **effort tag**.
  - The user's messages get the **focused effort**. One key changes the tag before sending.
  - Slice reports are tagged by Dovetail from the slice's task. They show as one collapsed line.
- A filter shows one effort's messages as that effort's thread.

Example (one project chat, two efforts):

```
[Guest checkout]   you          Start the web form once the endpoint is merged.
[Guest checkout]   coordinator  Will do. The API slice is on the endpoint now.
[Payment provider] you          Add Paddle to the comparison.
[Guest checkout]   ▸ slice api-guest-order: PR #41 open, tests pass      (collapsed)
[Payment provider] coordinator  Added. Paddle's fee card is in incoming.

Filter "Guest checkout" →
[Guest checkout]   you          Start the web form once the endpoint is merged.
[Guest checkout]   coordinator  Will do. The API slice is on the endpoint now.
[Guest checkout]   ▸ slice api-guest-order: PR #41 open, tests pass
```

### Unique session names, reports through Dovetail

- Sessions get unique names that include the project and the effort.
- Slice reports go through Dovetail's own tools, not native messaging. Why: today a slice in project A sometimes messages project B's session, because both are named "coordinator".

### "Where was I" card

Each effort keeps one card:

```
┌ Guest checkout · where was I ─────────────────────┐
│ What it is   Pay without an account               │
│ Last done    API endpoint merged (PR #41)         │
│ Waits on you Approve merge of PR #42              │
│ Next step    Order email after the form lands     │
└───────────────────────────────────────────────────┘
```

- The agent updates it every turn.
- It shows first when the user switches back to the effort.
- A fresh coordinator gets all cards as its full handoff.

### Running efforts

A soft count of running efforts against a per-machine limit set in config. It shows; it never blocks.

### Task status, set by Dovetail

```
 To do ──agent starts on it──► In progress ──agent finishes / opens PR──► Review ──user approves merge──► Done
```

- Starting an agent requires naming a task.
- Subagent work without a task shows as **untracked** under its effort.

Example: the user asks the coordinator to start "Web: guest checkout form". Dovetail starts a slice for it and the task goes **To do → In progress**. The slice opens PR #42: **→ Review**. The merge approval appears in the inbox; the user approves: **→ Done**.

### Acceptance criteria

```
agent claims "criterion met" + evidence ──► user approves ──► coordinator ticks it
```

- An effort never closes without the user's review.
- A task that serves no criterion is flagged.
- No dates, deadlines or estimates anywhere.

## 5. Coding

- A **code landscape** tool gives the coordinator the module dependency graph, the files each running or planned task touches, and where they overlap, so it can judge order and parallel work.
- Built cheaply first: build-tool dependencies, worktree diffs, and files a task declares up front. Later reused for the code map.
- The coordinator proposes merge order; the user approves each merge in the inbox.

## 6. Canvas

- Any number of canvases per effort. Each starts from a framework:

```
Question tree                  Options compare                 Free board
                               
      Q: which provider?              Stripe  Paddle  Adyen      (cards anywhere)
     ┌──────┴──────┐           fees    [card]  [card]  [ ]
  Q: fees?     Q: EU tax?      EU tax  [card]  [ ]     [card]
   [finding]    (open)         setup   [ ]     [card]  [ ]
```

  - **Question tree**: the question at the root, sub-questions as branches, findings attached to the branch they answer. Unanswered branches stay visibly open.
  - **Options compare**: options as columns, criteria as rows, evidence cards in the cells.
  - **Free board**.
- **Card kinds:** finding, source, idea, decision, question (maps dropped, ADR 0032).
- Research output arrives as cards in an **incoming** strip. The agent adds and links cards but never moves the user's.
- Each card has a button that inserts its identifier into the chat and attaches its content. Any chat reply can become a card.
- Long reports keep a reading view. Findings are cards only.

## 7. Reader page

The reader is the escape hatch for anything a terminal draws badly (ADR 0030 §4).

- It shows the focused conversation, report, block or document with real typography: proportional fonts, true heading sizes, line spacing, rendered tables, highlighted code and rendered diagrams.
- It follows the TUI's focus. One key in the TUI opens it, or brings an open tab up to date.
- The user still reads chat in the TUI.
- Canvases (§6) live on the same page and are built after the reader.
- The page is a client like the TUI: it receives events and sends `Command`s through the API types. Until the daemon lands, the TUI's in-process core serves it.

**Previews are dropped** (ADR 0026 withdrawn): no preview viewer, no declared variants, no preview command in the recipe. The user's design-iteration skill owns previews.

## 8. Order of work

ADR 0030 §7:

1. **A readability spike and a TUI design session, in parallel.** The spike covers ADR 0030 §5 on real transcripts. The design session covers the user's declutter audit, the main layout, the effort screen and Home. No screen code until the design session is done.
2. **v2 views in the TUI.** The tree becomes project → efforts → tasks → agents. The Now / Next / Later buckets are dropped, and existing tasks move to the Unsorted effort. There is one project chat with effort tags and a filter for one effort's thread. Efforts get a screen of their own.
3. **The page:** the reader, then the canvas.
4. **The daemon** (`dovetail serve`).

| | |
| --- | --- |
| **Later** | Tangents, side chats, take-over, quick capture, cross-project inbox, Home counts. What TUI v1 already has keeps working meanwhile |
| **Dropped** | Focus mode, message timeline, previews and declared variants; the kanban board (replaced by the efforts tree), the worktree view, built-in maps and the daily review (ADR 0032) |
| **Not built** | Provisions for messages from outside agents |

## 9. What v2 replaces, refines and keeps

### Replaced or refined

| v1 item | Was | In v2 |
| --- | --- | --- |
| Decision 4b, process ownership | Single TUI app; daemon later | The TUI hosts the core in-process; `dovetail serve` last (ADR 0030) |
| Decision 6a, pane model | Buffers, fixed layout, splits later | Settled in the TUI design session (ADR 0030 §7) |
| Decision 6b, project focus | One active project | Home lists all projects: a provisional start screen in the TUI (ADR 0030) |
| Decision 11, tasks | User tasks with agents under them; In progress when a slice starts, Done when the user marks it | Every task belongs to an effort; Dovetail sets status (To do → In progress → Review → Done); starting an agent needs a task; Now / Next / Later buckets dropped (ADR 0030) |
| Decision 12, worktrees | Coordinator in the main checkout | Coordinator in the project's working directory (or its state folder when none) with every repo attached; a slice works in exactly one repo, in `<repo>/.worktrees/` (ADRs 0031, 0034) |
| Decision 15, layout B (+ ADR 0006, ADR 0008) | Conversation left, inbox over tree right | Binds the TUI as built; the design session settles the new main layout |
| Decision 16, extra views | Board, worktree view, focus mode | Board replaced by the full-screen efforts tree; worktree view dropped, its actions on slice rows (ADR 0032); focus mode dropped |
| Decision 16a–c, readability | Terminal cells, 120-col column, transparent | Refined by ADR 0030 §5: kitty target, centred column, heading sizes, wide blocks scroll sideways, solid backgrounds on content panes |
| Decision 17, daily cycle | Morning review, end-of-day | Dropped; handoffs are internal and short-lived (ADR 0032) |
| Decision 21, quick capture | `<leader>t`, `dovetail add`, Unsorted | Later; "Unsorted" is now an effort |
| Decision 22, context fill / handoff | Coordinator writes a handoff | A fresh coordinator gets every effort's "where was I" card as its handoff |
| Decision 23, visual maps | Kitty image canvas + outline | Dropped; diagrams come from external tools such as Excalidraw MCP (ADR 0032) |
| Message timeline (Decisions 3, 8; digest §8) | Planned buffer | Dropped |
| ADR 0005, explicit projects, any folder | A project is a folder, found from the current folder | Project is a named workspace with an optional working directory and 0..n repos, found from either (ADRs 0031, 0033) |
| ADR 0009, profiles | A profile per project | Same mechanism, now called the project's **account** |
| ADR 0011, side chats; ADR 0017, tangents | Built in the TUI | Later |
| ADR 0012, end-of-day handoff | | Dropped: the daily journal is retired; `:handoff` and driver-switch handoffs stay internal (ADR 0032) |
| ADR 0013, focus mode | | Dropped |
| ADR 0015, research capture | Research-only project kind; finding = raw report | Research output arrives as canvas cards; long reports keep a reading view; project kind see Open points |
| ADR 0018, reading mode | TUI layout preset | TUI readability per ADR 0030 §5; long reading goes to the reader page (§7) |
| ADR 0019, Companion (egui) | Optional window; never the only way | Superseded (ADR 0030) |
| ADR 0020, GUI main client | egui GUI, TUI remote kit, `dovetail serve` | Superseded on the client by ADR 0030: the TUI is the main client; `dovetail serve` kept, built last |
| ADR 0023, Tauri shell hosts the core | | Superseded by ADR 0030; the GUI is shelved on the `gui-shelved` branch |
| ADR 0026, slice previews and declared variants | | Withdrawn by ADR 0030 |
| AGENTS.md: `ratatui` + `crossterm` | The UI toolkit | The main client's toolkit |
| AGENTS.md: "any terminal", kitty graphics | Hard constraint | Kitty is the target; elsewhere, kitty-only features fall back quietly |
| AGENTS.md: TUI redraw rules, 100 MB RSS target | Hard constraint | Kept |
| AGENTS.md: transparent terminals | Hard constraint | Transparent by default; solid backgrounds on content panes as a toggle (ADR 0030 §5) |
| v1 open checks | All of them | Only core checks stay: worktree cleanup, out-of-memory recovery, subagent cost. M16 working week dropped |

### Client history

- **2026-11-15, ADR 0020:** an egui GUI as the main client, the TUI cut to a remote kit, and `dovetail serve`.
- **2026-11-15, v2 grill:** Tauri 2 + React replaced egui, because in-app web previews needed a browser engine. The GUI process hosted the core, and the TUI was frozen.
- **2026-11-18, ADR 0030:** the GUI proved a step back for daily use, and previews moved to the user's own skill. The TUI is the main client again, a page served by the core takes long reading and canvases, and `dovetail serve` returns as the last step. The 500 MB GUI budget is withdrawn.
- **Kept throughout:** keyboard-first, one keymap table shared through `Action`s, and the mouse never the only way.

### Kept

- Core and UI talk only by message-passing: `Snapshot` and events out, `Command`s in, `apply()`.
- Claude Code behind the `SessionDriver` trait; protocol JSON parsed in `dovetail-driver`; the stream rules (digest §3–§6).
- Worktree rules: one worktree per slice, created by Dovetail's hook in `<repo>/.worktrees/` (ADR 0034), cleaned up by Dovetail.
- Nothing in user repos (with ADR 0015's opt-in research folder exception). Hooks, settings, MCP config and role prompts are launch flags. Never bare mode.
- One DB thread; `rusqlite` bundled, WAL.
- MCP tool handlers in the core; tool suites (ADR 0016).
- Headless sessions, `--permission-mode auto`, approvals over the control protocol.
- Keys and commands resolve to one `Action` enum through one keymap table.
- Per-session cgroup memory caps.

## 10. Database (proposed shape)

Approved by the user as the direction. Column names and types are for the implementation plan to finalise. Migrations only add: nothing existing is deleted or rewritten.

### Today (checked against `crates/dovetail-core/src/db/migrations/`)

```
registry.db
└── projects (id, name, kind code|research, repo_path, git_common_dir, last_opened_ms)
              └─ one repo baked into the project row (registry 0001–0003)
    (the profile is not here: it is set in the project's recipe TOML, ADR 0009)

state.db (per project)
tasks ◄── agents.task_id              (nullable)
      ◄── research_rounds.task_id
      ◄── findings.task_id            (+ round_id)
      ◄── reports.task_id
      ◄── decisions.task_id
      ◄── maps.task_id                (legacy rows, ADR 0032)
conversation_entries (agent_id, …)    ─┐ only agent_id: a chat line does not
inbox_items          (agent_id, …)    ─┘ know which line of work it belongs to
```

### v2

```
registry.db
├── projects (id, name, …, account)           + account
└── repos    (id, project_id, name, path)     NEW, 0..n per project

state.db
efforts (id, title, kind, question_or_goal, status, where_was_i)          NEW
├── criteria (id, effort_id, text, state open|claimed|met, evidence)      NEW
├── tasks    + effort_id, + criterion_id
│   ├── agents + repo_id
│   └── research_rounds / findings / reports / decisions   (unchanged, still on task_id)
├── conversation_entries + effort_id                          (the effort tag)
└── canvases (id, effort_id, title, framework)                            NEW
    └── cards (id, canvas_id, kind, x, y, ref_id, text)                   NEW
        └── card_links (from_card, to_card, label)                        NEW
```

### What each addition is for

| Addition | For |
| --- | --- |
| `repos` | A project holds zero or more repos. The repo columns leave `projects` (moved into `repos`) |
| `projects.account` | The project's Claude account, recorded on the project |
| `efforts` | One line of work; `where_was_i` holds the "where was I" card |
| `criteria` | Acceptance criteria. `claimed` = the agent says it is met and it waits for the user's approval |
| `tasks.effort_id` | Every task belongs to an effort |
| `tasks.criterion_id` | Which criterion a task serves; NULL is the drift flag |
| `conversation_entries.effort_id` | The effort tag, so the chat filter is a lookup |
| `canvases`, `cards`, `card_links` | Canvases per effort, their cards and the links between cards |
| `agents.repo_id` | Which repo a slice's worktree belongs to |

### Example rows

| Table | Row |
| --- | --- |
| `efforts` | 7 · "Payment providers" · research · "Which provider fits EU cards?" |
| `criteria` | 3 · effort 7 · "Fees compared for 3 providers" · claimed · evidence: finding 41 |
| `tasks` | 52 · "Compare Stripe, Adyen, Mollie" · effort 7 · criterion 3 |
| `findings` | 41 · task 52 (as today) |
| `canvases` | 4 · effort 7 · "Providers" · options compare |
| `cards` | 90 · canvas 4 · finding · ref 41 · text NULL |
| `conversation_entries` | coordinator line "Fees are in; Mollie is cheapest for EU cards." · effort 7 |

```
effort 7 ──► criterion 3 (claimed, evidence finding 41)
   │              ▲
   └──► task 52 ──┘ serves
          └──► finding 41 ◄── card 90 (canvas 4, ref 41)
chat line ── effort_id 7 ──► shows in the "Payment providers" thread
```

### Design choices

1. **Cards point, they do not copy.** A card points at a row (finding, source, decision, task) through `ref_id`. Only ideas and questions, which exist nowhere else, keep their own `text`.
2. **Research stays attached to tasks.** A research effort holds one or more question tasks; rounds, findings and reports hang off those as today. No research data moves.
3. **Migration adds, never converts.** Each project gets one "Unsorted" effort and every existing task gets its id. Existing chat lines get no tag and show under "All".

Note for the plan: SQLite cannot drop or relax columns in place, so moving the repo columns out of `projects` needs the table rebuild that registry migrations 0002 and 0003 already used. `inbox_items` gains no `effort_id` in this shape.

## Open points

Not decided yet. Do not build on a guess.

1. **TUI layout and keymap.** The main layout, the effort screen and Home are settled in the TUI design session (ADR 0030 §7). Its result goes into `docs/ui-session-brief.md` and `docs/screens/ui/`.
2. **Multi-repo coordinator launch.** How the coordinator is started in the state folder with every repo attached as an extra directory (flags, what happens when a repo is added or removed while it runs, role prompt wording).
3. ~~How variants are declared.~~ Dropped with previews (ADR 0030).
4. **Session naming scheme.** Names must be unique and include project and effort; the exact format is open.
5. **Project kind.** ADR 0015's `code` / `research` project kind against "a project holds any number of repos, including none": whether the kind stays.
6. **Research findings vs finding cards.** How ADR 0015's stored findings, sources and reports map onto finding and source cards and the reader page.
7. **P-levels** (Decision 17e). Buckets are dropped (ADR 0030); whether P-levels stay alongside efforts is open.
8. **Where the recipe lives** now that a project can hold several repos. (The preview command is dropped.)
9. **Running-effort limit**: what counts as a "running" effort, and the config key.
10. **Code landscape tool**: its MCP name, suite and output shape.
11. **Memory spikes**: `serve-page-memory`, the cost of the page server in the core, against the TUI's 100 MB target.

### Proposed: brainstorming on the canvas (not decided)

The user wants brainstorming in Dovetail to work like the grilling session that produced this design, with diagrams central to following a design. These are proposals, not decisions. Items 1 and 5 go beyond what was agreed: a new framework and a new card kind.

1. **"Decision rounds" framework** (new, a fourth framework). Question cards, each with the agent's recommended answer and a state: open, settled, needs explanation, parked. Questions are asked in rounds. A partial answer moves a question to the next round without blocking the rest. Answers may reshape later questions.
2. **Settled column.** It fills as questions close, and doubles as the effort's "where was I" card.
3. **"Explain" on a question card.** The agent attaches a diagram and one worked example to that card.
4. **Glossary card.** Pinned on every canvas, created at the start, holding the agreed keywords.
5. **Diagram card kind** (new). Shows today vs proposed; where the subject is code, the "today" side is drawn from the code landscape tool.
6. **"Write this up" on the settled column.** Starts a cheaper session with the settled summary as its brief.

```
round 2                                         settled
┌ Q: one chat per effort? ────────┐             ┌──────────────────────────┐
│ recommend: one per project      │             │ ✓ project holds 0..n repos│
│ state: needs explanation  [explain]           │ ✓ inbox per project       │
└─────────────────────────────────┘             │ ...                       │
┌ Q: task status by hand? ────────┐             └── [write this up] ────────┘
│ recommend: Dovetail sets it     │
│ state: open                     │             glossary (pinned)
└─────────────────────────────────┘             effort · repo · slice · ...
```

### Edits other docs will need

Not made yet. `AGENTS.md`, `docs/architecture.md`, `README.md` and `GLOSSARY.md` were brought in line with ADR 0030 on 2026-11-18.

**Role prompts**

- `config/roles/`: describe efforts, effort tags, "where was I" cards and the multi-repo coordinator.

**`docs/implementation-plan.md`**

- The "GUI track" G1–G7 was written for egui and `dovetail serve`; replace it with ADR 0030's order of work (v2 views in the TUI, the page, the daemon).

**`docs/design-digest.md`**

- Header: point to `docs/design-v2.md` as the baseline that wins.
- §1 decision log: mark the replaced decisions from the table above.
- §2 architecture diagram: the TUI hosting the core, the page server, `dovetail serve` last.
- §7 data: a project with an optional working directory and 0..n repos (ADR 0031); efforts; a repo is identified by its git common dir and fingerprint, so a moved repo keeps its project (ADR 0033).
- §8 coordination: slice reports through Dovetail's tools; message timeline dropped.
- §10 UI essentials: Layout B replaced (pending the mock).
- §12 roadmap: v2 release split.
