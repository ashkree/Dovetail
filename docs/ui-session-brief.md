We're starting the UI for **Dovetail**, a keyboard-driven Rust TUI I'm building to run many Claude Code agents on one feature: a coordinator session I work with directly, plus long-lived "slice" sessions and the subagents they spawn. The design phase is finished. This session builds the **UI shell against mock data**. No Claude Code integration yet.

Before writing any code, read this brief, then propose the crate layout, module plan and milestone order, and wait for my OK.

## What Dovetail is for

I run several Claude Code agents in parallel and lose track of them. Dovetail's job, in order of importance:

1. **Track my tasks** for the current project: what's in flight, what's next, what's waiting on me, what's done. Tasks are the main thing on screen.
2. **Show every agent under the task it works on**: full sessions, and the subagents they spawn.
3. **Bring anything that needs me into one inbox**: permission requests, questions, finished turns, errors.
4. **Let me talk to any agent**, mainly the coordinator, without the mouse.

## Hard constraints

- **Rust**, `ratatui` + `crossterm`. Fuzzy picker with `nucleo`.
- **Low memory.** The target machine has 16 GB RAM. Keep the app lean: no heavy dependencies, and redraw only when something changed.
- **Terminal:** kitty is my default, but Dovetail must work in any terminal. Don't rely on the kitty keyboard protocol; Shift+Enter is a nice extra only, never required. (kitty's graphics protocol will be used later for map images, not now.)
- **Nothing written into user repos.** Irrelevant this session, but don't add anything that assumes it.
- **Linux** is the primary target.

## Architecture rules for the UI

- **Core / UI split.** The UI talks only to a core API: it reads state snapshots and receives events over a channel. The real core will drive Claude Code later, and may later move into a separate daemon process, so the UI must never reach past that boundary. For this session, write a `MockCore` behind the same interface that generates believable activity on a timer: agents changing status, streaming replies, new inbox items, subagents starting and finishing.
- **One action registry.** Every keybinding and every `:` command resolves to a single `Action` enum. The keymap is hardcoded in **one table** for now; it becomes a TOML file later, and Lua after that, so keep it data-like.
- **Buffers.** Every view is a buffer type (task tree, conversation, inbox, activity feed, message timeline, efforts tree). Regions of the layout display buffers, and which buffer a region shows can be swapped (via the picker). v1 uses a **fixed layout**; vim-style splits come later on top of the same abstraction, so don't hardcode a buffer to a region.
- **Movement keys are global; action keys are buffer-local.** For example, `y` approves in the inbox but can mean something else elsewhere.

## Data model (mock it, keep it close to this)

- **Project**: name, tasks.
- **Task**: id, title, status (`todo`, `in_progress`, `done`, `archived`; "needs you" is derived from its agents' inbox items, never stored, per plan B4), dependencies, notes, linked PR (e.g. `#1231`), and the agents attached to it. A task can have no agents yet (an idea or follow-up).
  - **Priority, two fields:** a P-level (`P0`–`P3`, importance) and a bucket (`Now`, `Next`, `Later`, timing), with an order within `Now`.
  - **Tree grouping:** group tasks by bucket (`Now` at the top and expanded, `Later` collapsed with a count), sorted by P-level within each bucket. Show the P-level next to each task. Flag a mismatch (a `P0` in `Later`, a `P3` in `Now`) with a subtle marker.
  - **Unsorted group:** tasks with no bucket yet sit in an `Unsorted` group shown above `Now` (with a count, hidden when empty). They may have no P-level. A task can carry a "follow-up of <task>" marker and a "coordinator-created" marker.
- **Agent**:
  - id, kind (`Coordinator`, `Slice` or `Subagent { background: bool }`; coordinators and slices are sessions), parent agent, task.
  - **Worktree:** each slice session has exactly one worktree (path and branch), and no worktree has two sessions. The coordinator works in the main checkout. Subagents share their parent's worktree. Show the branch next to slice sessions in the tree.
  - status (`working`, `idle`, `needs_you`, `done`, `error`), a one-line status text, memory in MB (sessions only), cost so far. Both figures stay in the data (the core uses memory for caps); the TUI does not show them (task #40).
  - permission mode (`auto`, `acceptEdits`, `manual`); `auto` is the default.
  - `context_pct` for sessions (how full the context is); let `MockCore` raise it over time.
  - **Background subagents** have a description, progress and a final summary, but **no to-do items**.
  - **Sessions and foreground subagents** can have to-do items.
- **TodoItem**: id, subject, status (`pending`, `in_progress`, `completed`), blocked-by ids, created-by agent.
- **InboxItem**:
  - kind: `Permission { tool, input }`, `Question { text }` (never blocking, ADR 0007), `FinishedTurn { preview }`, `Error { text }`.
  - The agent it came from, and a timestamp.
  - "Needs you" items only. Activity (PR pushed, CI status, messages between agents) is a separate feed.
- **Conversation entries** per agent: my message, assistant text (streams in), and a compact tool-call line (e.g. `Edit src/routes.rs`).

## Layout (fixed, v1)

The sketch shows the tree over the inbox on the left; the app mirrors it (conversation left, ADR 0006) and stacks the inbox over the tree on the right, 40/60 (ADR 0008). Since task #69 one overview takes the whole right column in place of the inbox and the tree; the sketch keeps the v1 split.

```
┌ screens ────────────────────────────────────────────┐
│ ␣c session · ␣e efforts · ␣r reading │
├ tasks 3 · agents 2 ──────┬ coordinator ──────────────┤
│ ◐ ◆ coordinator         │ ── You · 10:14 ────────── │
│ ▾ #1231 business surface│ What's blocking slice-7?  │
│   ◐ ◆ slice-4           │                           │
│     ⎇ dovetail/slice-4  │ ── coordinator · 10:14 ── │
│     └ ✓ ◇ rebase        │ It needs FS_EVAL_VIRTUAL… │
│ ▾ ⚠ get_decision 500    │                           │
├ inbox ──────────────────┤                           │
│ ▸ ⚠ slice-7  Bash       │                           │
│   ? slice-4  Question   │ › i to chat               │
├─────────────────────────┴───────────────────────────┤
│ NORMAL  business    opus-5-5 · ctx 62% · 5h 34% │
└─────────────────────────────────────────────────────┘
```

- **Right:** the overview (task #69, decisions #100–#103), one list in four sections, each hidden when empty and headed with its count:
  - **Needs you**, newest first: each item's title (the raising agent's short `title`, else the first sentence of the summary), wrapped to two lines and cut with `…` only past them, then a dim line with the kind and who it is from; no age. Claimed criteria wait here too, sorted with the items by when they were claimed and titled by the claimant's `title`, else their text.
  - **Running now**, grouped by effort (Unsorted last): each slice or effort lead that is working, setting up, waiting on you or has just finished its turn, as `#N task title` with its elapsed time and model on the right, and a second line with its name and status line. The coordinator's background subagents are one row, `coordinator: N helpers running`. A narrow panel drops the model first, then the elapsed time.
  - **Queued**: slices waiting for a slot under `max_slices`, then Now-bucket tasks nobody has started.
  - **Idle**: open efforts with nothing running, one line each with criteria progress (`2/4`); Unsorted's leftover open tasks are one line with a count.
  One cursor runs through the list; `Tab`/`Shift-Tab` jump between sections. `Enter` opens an item (its detail, with the answer keys), switches the main pane to a running agent's chat, folds an effort heading (`o` opens the effort), or shows a queued task (`s` starts a slice on it). Finished and archived work leaves the panel; the full board is the efforts tree (`<leader>e`).
- **Left:** a conversation buffer, full height. It shows the **coordinator** by default and switches when I open another agent.
- **Screens bar (task #20, boxed in task #40):** the top of the screen, a box titled `screens` like the other regions (same block and border style). It lists the views and the leader key of each (`␣c session · ␣e efforts · ␣R research · ␣r reading`), the open one bold and underlined; below 80 columns it keeps only the keys. There is no row above it: the folder line is gone (task #40).
- **Status bar:** the mode badge, the project name and, for a long command (`:eod`, `:fresh`, `:upgrade`), its spinner. The right end is the usage line (decision #25, task #16): `maveron · opus-5-5 medium · ctx 24% · 5h 54% (resets 23:00) · week 76% (resets Sun)`. It leads with the Claude profile of the project in view (ADR 0009), omitted when nothing names its account. The model is the one of the conversation in view, shown short (`claude-opus-5-5` → `opus-5-5`, a trailing date dropped), then its effort once the session has confirmed one. `ctx` is the coordinator's context fill (above 80 % it adds the text `:handoff` after it). The limits are that profile's account's, from the latest `rate_limit_event` of a session running under it; a reset within 24 hours shows as `hh:mm`, a later one as the weekday. Each figure is dim below 70 %, orange from 70 % and red from 90 %. A window whose reset time has passed shows `—` (`5h —`) until the next report. As the row narrows the reset times go first, then the profile and the model, then the week, then the context fill, and the 5-hour figure goes last. There is no key-hint row (the keys are behind `:keys` and the which-key popup), no needs-you count (the inbox is on screen) and no memory total. While the open folder is not a Dovetail project yet (ADR 0005), the warning `⚠ not a Dovetail project yet: :project add keeps it` (cut to `⚠ not a project yet` when narrow, in the needs-you colour) stands before the usage line, only while it applies; the usage shortens before the warning does.
- **Pane titles (task #40):** the side column reads `overview` (task #69). A conversation's heading is the agent's name, with its suffix if any (the side panel adds the tangent label and the chat's place, such as `2/2 ⇥`); status, memory and cost are not shown there, in the tree rows or in the switcher preview. A tree task row starts `#34 Handoff and fresh commands`, the number dim. A slice or subagent row (not the coordinator's) reads, right-aligned, status, then the slice's context fill, then model and effort dim (task #41): `⠋ Dovetailing… 12s 41%  sonnet m` while working (the chat's spinner, label and timer; a subagent with progress keeps its `2 tools · Bash` text), `idle 41%  sonnet m` otherwise. The model is its family (`sonnet`, `haiku`, `opus`, `fable`; an unknown id as given, cut), the effort `l`/`m`/`h`/`xh`/`max`; unknown parts are left out. A narrow pane drops the timer, then the effort, then the model, then the spinner's label for the plain word, then the context fill. The tree animates (the chat's tick, no timer of its own) while a listed agent works.
- **Context fill colors** (the usage line for the coordinator, next to each slice session in the tree; not for subagents): normal up to 60%, amber 60–80%, red above 80%.
- Glyphs (adjust if something reads better): `○` todo, `◐` working, `⚠` needs you, `✓` done, `✗` error. `◆` session, `◇` subagent.

The mocks for every screen are on the layout canvas: https://claude.ai/artifact/D6yQ2Vejy8VEbQeEJWYtQL

## Readability (important: I have poor eyesight)

Dovetail draws all conversation text itself, so tune it for reading (updated 2026-11-27 per D49 readability choice from the #36 spike):

- **Width & margins:** cap the reading column at **88 columns** centred in wider panes, with **4-column margins**. Code blocks and tables may use the full pane width.
- **Spacing:** a blank row between paragraphs, between list items, and around code blocks and headings. Never render a dense block of text.
- **Headings:** non-scaled headings (no OSC 66 scaled headings; Variant A quiet layout). Headings set off with weight, colour and rules.
- **Emphasis by style AND color:** render markdown properly and keep the styling (bold stays bold, italic stays italic, code stays code), but also give each its own color:
  - body text: soft off-white, **never pure white**;
  - bold: a warm accent color;
  - italic: a second, distinct color;
  - inline code and file paths: a third color;
  - headings and speaker labels: the accent color;
  - tool summaries and older turns: dimmed.
  Put all colors in one theme struct so they become configurable later. Use `pulldown-cmark` for parsing. Code blocks have syntax highlighting (paired with Variant A's quiet layout; crate choice decided at adoption).
- **Tables & wide blocks:** wide blocks never wrap. Tables are box-drawn with columns fitted to the space (12-col floor) and per-block sideways panning (`Tab`/`Shift-Tab` focus, `h`/`l` pan). Diagrams (box-drawing or arrows) preserve alignment without wrapping.
- **Background:** my terminal is transparent and I want to keep that, so don't paint backgrounds by default. A solid-background toggle on content panes is available for legibility when needed (ADR 0030 §5).
- **Message headers:** each message opens with a blank row and a header rule as wide as the reading column, `── <name> · hh:mm ───`. The name is bold in the speaker's colour, the rule dim. `You` for my messages; agents are named exactly as in the tree (e.g. `coordinator`, `slice-4`). Tool summaries, notices and later reply chunks stay under the agent's one header, and the streaming `◐` sits in it (task #6, 2026-11-09).
- **Fold the noise:** tool activity in a turn collapses into one summary line (e.g. `Edited 3 files · ran tests ✓ · 42 s`), expandable. Hide thinking. Truncate long output with a "show more".
- **Reading keys** (buffer-local in a conversation, Normal mode): `j`/`k` scroll, `gg`/`G` top and bottom, `]]`/`[[` next and previous turn, `zc`/`zo` cut and show in full the entry under the cursor (a `▎` bar in the margin marks it; it is the entry at the middle of the view, or the one `zc`/`zo` last acted on, until the next movement key; `zo` on a folded turn opens the turn), `zC`/`zO` fold and unfold the whole turn. Replies over 60 lines are cut to 40 only once a newer reply exists; the newest is never cut unless you `zc` it.

Give the mock replies realistic markdown (bold leads, lists, code, file paths) so the theme can be judged.

## Modes and keys

| Mode | Purpose | Enter / leave |
| --- | --- | --- |
| Normal | Navigate and act | Default; `Esc` returns here |
| Insert | Type to the focused agent | `i` |
| Command | Ex-style commands | `:` |

Visual mode comes later; leave room for it.

**Global (Normal mode):**

| Keys | Action |
| --- | --- |
| `h` `j` `k` `l` | Move focus between regions (`j`/`k` move within lists when a list is focused, so decide and tell me how you'll resolve this) |
| `i` | Insert mode for the focused agent. From the tree or inbox it targets the **coordinator**, unless an agent is selected in the tree |
| `Esc` | Back to Normal |
| `:` | Command mode (`:q` quits; add a few mock commands, e.g. `:spawn <name>`) |
| `:eod` | Close the day: the coordinator writes its handoff, Dovetail adds the facts, into `journal/YYYY-MM-DD.md` (ADR 0012). The next morning's open starts a fresh coordinator only if that journal is at least as new as the coordinator's last use; otherwise it keeps the old coordinator and Needs you says "<Day> wasn't closed; kept that coordinator. `:eod` to close it." (ADR 0012 amendment, 2026-11-11) |
| `:handoff` (also `/handoff` in the chat bar) | A fresh coordinator mid-day, seeded with a handoff: asks for the same handoff as `:eod` (refused while a turn runs), appends it to today's journal as "Handoff (fresh start HH:MM)", and starts a new coordinator seeded with it and the open tasks. No Needs-you item: the previous transcript stays on disk and the chat notice names its path (task #38; ADR 0012 amendment). Coordinator only; with another session focused it says so and sends nothing. The chat bar takes only the exact `/handoff`; with text after it, nothing is sent and the text stays in the bar. Never reaches Claude Code, so it hides the user's `handoff` skill; no key is bound |
| `:fresh` (also `/fresh`) | A fresh coordinator mid-day with no handoff and no seed message: the previous transcript stays on disk, with no Needs-you item. Nothing is written to the journal. Same refusals and same chat-bar rule as `:handoff` (task #34) |
| `:q` on a day with no journal | "Close the day? y: handoff and journal, then quit · n: quit now · Esc: later". `y` runs `:eod` and quits once the file is written; `n` quits as `:q` does (asking if a turn runs); `Esc` cancels. Asked only in a registered project (ADR 0012) |
| `Ctrl-C` `Ctrl-C` | Quit in two steps, in every mode: the first press shows "Press Ctrl-C again to exit" for 2 s, and any other key cancels it. The second press quits like `:q`: if a turn is running it asks "A turn is running. Quit anyway?" (`y` quits). Interrupting a turn stays on `<leader>sx`. SIGINT also quits like `:q` (a second SIGINT answers yes); SIGTERM and SIGHUP quit at once: SIGHUP (a closed terminal) is treated like SIGTERM, since nothing is left to answer a prompt (decision #23; task #13, 2026-11-09) |
| `/` `n` `N` | Search in the current buffer |
| `Space` | Leader key (Normal mode only) |
| `<leader><leader>` | Picker over tasks, agents, inbox items |
| `<leader>c` | Jump to the coordinator |
| `<leader><Tab>` | Toggle between the current agent and the previous one (vim's alternate buffer) |
| `<leader>n` | Jump to the inbox |
| `<leader>m` | Message timeline buffer |
| `<leader>a` | Activity feed buffer |
| `<leader>e` | Efforts tree: efforts, their tasks and their agents, full width in the main region |
| `<leader>h` | Home: recent projects and one-key actions (`:home`) |
| `<leader>z` | Focus mode: the conversation alone |
| `<leader>sq` / `:ask` | Open a side chat (ADR 0011) in the side panel |
| `<leader>?` | Show or hide the side panel (side chats and tangents) |
| `T` in the side panel / `:tangent [question]` | Ask a tangent: a question that does not belong to this project, answered read-only in Tangents with its sources, shown in the side panel (ADR 0017) |
| `:tangents` | The tangents list: triage (`⏎` read, `f` file into a project, `s` start a task, `a` attach to a task, `d` drop) |
| `<leader>r` / `:read` | Reading mode on or off: library, reading column, Ask (below) |
| `<leader>fr` | In reading mode only: browse another project's library, read-only (below) |
| `<leader>ss` / `sn` / `st` / `sx` | Pick agent / new slice / take over (stub) / interrupt |
| `<leader>pp` / `pr` | Switch project (the project switcher, below) / add a folder (`:project add <path>`) |
| `<leader>sm` | Cycle the focused agent's permission mode: `auto` → `acceptEdits` → `manual`. Show a small badge in the tree for any agent not in `auto` |
| `<leader>t` | Quick capture: a one-line overlay. Anything that isn't a token is the title; `!p0`–`!p3` sets P-level, `@now`/`@next`/`@later` the bucket, `#1231` a PR. No bucket → `Unsorted`. When a task (or an agent on one) is focused, show "linked to: <task>" under the line, on by default, `Ctrl-l` to unlink. `Enter` saves and returns to where I was; `Tab` opens the full task detail view |

**Session switcher (`<leader>ss`), Telescope-style.** I mostly chat with the coordinator and visit other agents briefly, so this needs to be fast.

```
┌ Switch ────────────────────────────┐┌ Preview ─────────────────────────────┐
│ › eval                        3/7  ││ ◐ Helix Business release eval run     │
├ Agents ────────────────────────────┤│   slice · dovetail/eval · 412 MB      │
│ ⚠ Business home raise judge   2m   ││                                       │
│▌◐ Helix Business release eval  now ││ Claude                                │
│ ◐ └ rebase onto #1229  sub     1m  ││ The second full eval (business@4) is  │
│ ✓ Triage group A           18m     ││ running on 723f41738 with the same    │
│ ○ plan_product triage       1h     ││ settings as before...                 │
└────────────────────────────────────┘└───────────────────────────────────────┘
```

- A floating overlay: search prompt and results list on the left, preview on the right.
- Rows: status glyph, agent name or task title, worktree branch, time since last activity. Subagents indented under their parent.
- Empty search: agents that need me first, then most recently active. Typing switches to fuzzy ranking with `nucleo`.
- Preview: the agent's last few turns, rendered like the main pane. For a background subagent, its description, progress and summary. A session whose subagents used tokens adds `N tokens in subagents` to its facts line, summed from their task events (M11, task #17).
- Keys: type to filter; `Ctrl-j` / `Ctrl-k` or arrows to move; `Enter` opens the agent in the main pane; `Esc` closes.
- Lists Dovetail's agents only.
- `<leader><leader>` is the same overlay over everything (tasks, agents, inbox items), so build one picker component and reuse it.

**Project switcher (`<leader>pp`, `:project`).** The same picker over every registered project, most recently opened first. Each row is the project's name, then its folder for a code project, or `research` for a research-only project, whose row is also marked `◇` (in the citation colour; code projects get a dim `·`). Tangents, the built-in research project (ADR 0017), is always listed last, marked `↗` and described `built in · your tangents`. The open project's row starts its right-hand text with `open ·`. The preview says what the project is and where its sessions run. `Enter` asks "Open <name>? This project's sessions stop and resume when you come back." (prefixed "A turn is running." or "This folder is not a project yet, so its chat is lost." when that applies); `y` quits this project and the app starts again on the chosen one in the same terminal (B24; `dovetail project <id>` does the same from a shell). Choosing the open project only says it is already open. Research-only projects, decided 2026-11-11:

- `:project new <name> --research` creates and registers one; the name may have spaces, its id is the name's slug. It has no repo: its sessions run in `~/.local/share/dovetail/projects/<id>/`, its research files go in `research/` there. The open project stays open; `<leader>pp` lists the new one, and once it is made the status bar asks "Open <name> now? (y/n)": `y` switches to it as the project switcher does, `n` stays. Quick capture into a research project, which has no folder to run `dovetail add` from: `dovetail add --project <id> "title !p1"`. Without `--research` the command only explains itself: a code project is a folder of yours, added from inside it with `:project add`.
- In a research project there are no slices (`:spawn` and `project_start_slice` say why), `:upgrade` is refused. Rounds, findings, reports, `:eod` and the morning coordinator work as in any project.

**Moving a repo (`:project move [<repo>] <path>`, ADR 0033).** After you move a repo's folder yourself, this re-points the open project's repo to `<path>` (`~` works; the repo name is needed when the project has several, and the first word counts as one only when it is a repo name). Dovetail never moves the folder. It refuses when `<path>` is not the top of the same repo (shared root commit or remote), when the old path still holds the repo ("it hasn't moved"), when another project has it, and while the coordinator or one of that repo's agents has a turn running, naming them. Otherwise it repairs the repo's worktrees, re-points their recorded symlinks, rewrites recipe paths, carries Claude Code's per-folder state, and moves the working directory too when it was inside the repo; the coordinator restarts resumed, agents whose folder changed resume there next time. The status bar shows what was done ("moved <repo> from <old> to <new> (…)"), which is also the Activity note. When the old path is a symlink to the new one, it asks "Remove the symlink at <old>? (y/n)". A repo with nothing to compare (no commits, no remote) moves only from the CLI with `--force`.

**Adding a project (`:project add [<path>]`, `<leader>pr`, `a` on Home).** Registers `<path>` (`~` works), or on Home without one the folder `dvtl` was started in, then says so and asks whether to open it. In a folder that is not a project yet it registers that folder and, when the project has no recipe yet, writes a starter one at `~/.config/dovetail/projects/<id>.toml` (task #31): the name, with `profile`, `[worktree]` and `[env]` commented out under one-line hints. An existing recipe is never touched. When `config.toml` lists profiles and a starter was written, the picker opens titled `Profile for <name>`: `(none: use default)` first, then each profile name; the preview says what choosing the row writes into which file. Choosing a profile uncomments `profile = "<name>"` in the starter; the first row or `Esc` leaves it commented, and the status bar names the recipe's path. Without profiles there is no picker, only that status note. The coordinator's `project_add` tool writes the starter with the profile commented out and opens no picker (decision #74).

**Other views.**

- **Home (`<leader>h`, `:home`; `docs/plan/home-screen.md`):** the first screen when Dovetail starts in a folder that is not a project yet; inside a project the app opens on the coordinator as before, and a later snapshot never brings it back. It takes the full screen (hiding the screens bar, side panes and status bar; only the bottom prompt row appears while typing a `:` command or answering an inline confirm), centred: a dovetail joint (the top board's tails, accent, flaring down into the bottom board's pins, dim), the word `d o v e t a i l` and the date; when that does not fit, one line `▓░ dovetail`. Below, **Recent projects** (up to 9, the switcher's order and rows: glyph, name, folder with `~` for home; Tangents left out) on keys `1`–`9`, then **Actions**: `a` add this folder as a project (only shown in an unregistered folder), `n` new research project (opens `:project new `), `p` all projects (the switcher), `c` chat with the coordinator, `?` keys, `q` quit. `j`/`k` move a cursor over all rows, `Enter` runs the row, `Esc` or `<leader>h` goes back. Every action is the app's own, bound in the one keymap table (`HOME_ACTIONS`); opening a project asks first, as the switcher does.
- **Efforts tree (`<leader>e`, `:efforts`, the `efforts` tab; ADR 0032 §3, replacing the v1 board):** the project's efforts, each with its tasks and their agents, across the main region's full width. It shares the side column tree's rows, cursor and folds; a blank row separates efforts, and each level has its own indent. Efforts are listed open first, then closed (folded by default), each in id order, then `unsorted` last, hidden when it holds no task (a task whose effort the snapshot does not list shows there too). An **effort row** shows its name, kind and status (`feature · open`), its goal (dim, the first thing dropped when narrow) and on the right its criteria met (`criteria 1/3 met`) and running slices (`2 running`). A **task row** shows its glyph (`⚠` when it needs you; done wins, B4), its status word in a column of its own (`to do`, `in progress`, `review`, `done`), `#id`, the title and the P-level, then on the right `needs you`, the drift flag `⚑ no criterion` (a task serving no criterion in an effort that has criteria), its research counts and its PR. Tasks list review, in progress, to do, then done, by P-level within each. An **agent row** shows the side tree's agent line plus its kind (`slice`, `subagent`), `repo ⎇ branch` and its cost; its to-do items and subagents fold under it. Narrow panes drop the goal and branch first, then the fuller right sides. Keys: `j`/`k` move, `h` folds (or goes to the parent), `l` unfolds (or steps onto the first child; on a leaf `h`/`l` keep their focus movement, B2), `o` toggles, `Enter` opens an agent's conversation or a task's detail (`Esc` there returns to the tree) and folds an effort, `a` quick capture, `e` edit title (on a slice row: open its worktree, as below), `y` copy a slice's worktree path, `s`/`b`/`p` cycle status, bucket, P-level, `dd` archives the task (or closes a slice on its row), `Esc` or `<leader>e` back.
- **Slice worktrees (ADR 0032 §2):** there is no worktrees view; the actions are on the slice in the efforts tree (`e` also on a running slice in the overview). `e` on a slice row opens its worktree in `$EDITOR` (`:worktree`; on a task row `e` still edits the title; the core checks the path before the screen is given up, so a missing worktree only shows a note), `y` copies the worktree path (`:worktree-path`), `dd` archives the slice (the core removes a clean, pushed worktree at once and asks first when work is unpushed or uncommitted). Both actions (`OpenSliceWorktree`, `CopySliceWorktreePath`) act on the slice in focus: the tree row, the open conversation or the selected inbox item's agent. Any other agent says "no slice worktree here".
- **Side panel (`<leader>?`):** side chats in the side column, below the overview (task #69); the overview stays on top and the coordinator's conversation stays full height on the left (Layout B). It shows one side chat at a time, with its own chat bar: `i` or `Ctrl-j` types to it, `Ctrl-k` leaves the chat bar, `Tab`/`Shift-Tab` switch side chats (the title shows `2/3 ⇥`), `dd` closes the one shown (its session stops). `<leader>sq` and `:ask` open the new side chat here. `h` goes to the conversation and `l` back, `Ctrl-k` up to the overview and `Ctrl-j` down again. `<leader>?` again gives the whole column back to the overview. Focus mode hides it; it is still open afterwards. Side chats cannot change files: Edit, Write and NotebookEdit are off, and Bash runs only read-only commands (`git log`/`show`/`diff`/`status`/`blame`, `rg`, `grep`, `ls`, `cat`, `head`, `tail`, `wc`, `find` without `-exec`/`-delete`, `cargo tree --locked`, `cargo metadata --locked`, only with `--locked`); anything else is denied without asking. They get only the core tool suite whatever `[suites]` in `config.toml` says (a longer list is ignored, with a status-bar warning). Their mode does not cycle, and the tree shows them `read-only`. Decided 2026-11-11.
- **Tangents (ADR 0017, built in M22):** a question that does not belong to the open project. `T` in the side panel (or `:tangent [question]`) asks one: it is saved as a task in Tangents' Unsorted list (the built-in research project) and answered by a read-only session in Tangents' folder (side chats' rules, its own role prompt `tangent.md`), which opens in the side panel next to the side chats, titled `tangent-<n> · … · ↗ tangent · a attach`; `Tab` reaches it like a side chat, `dd` closes its session (the tangent stays). The tree does not list it. Each answer is kept in Tangents with the sources it reached (and its research subagents' findings). Where an answer goes: by default it stays in Tangents; `a` attaches it to the task in focus (the open task detail, else the tree's selection; a task picker when there is none) after "Attach the tangent … to #N …? y/n": its answers and sources become quick findings of that task and the tangent leaves Tangents. On the first open of a day, Needs you shows "N new tangents · ⏎ triage" when Tangents has untriaged ones (still to do, in Unsorted); `y` or `Enter` opens the tangents list in the main region, as `:tangents` does any time: new ones first, with their state (`new`, `answering`, `started`, `kept`), counts and notes. `Enter` reads the latest answer in reading mode, `f` files it into a project (a picker without Tangents; it becomes a task there with its answers and sources), `s` starts a task from it in a project (linked in the notes; the tangent stays, done), `a` attaches it, `d` drops it after a y/n. A tangent that leaves Tangents is archived there with a note saying where it went; nothing is deleted. The item counts down as tangents are triaged and goes at zero; `x` puts it away.
- **Reading mode (`<leader>r`, `:read`; ADR 0018, decided 2026-11-11):** a second layout preset in place of Layout B, which comes back exactly as it was. Three columns: the **library** (left, about 18 %: projects with research ones marked `◇`, the open project's research tasks → report, rounds with brief and findings, quick findings, sources; then Decisions and Docs · ADRs, the repo's `docs/` markdown, read-only and left out for a research project; then Tangents, every tangent whatever project is open, folding to its answers, findings and sources, `⏎` on one reading its latest answer, with `]s`/`gd`/`gx` resolving against its own sources; left out when Tangents is the open project), the **reading column** (middle: text at most 96 columns wide, padded 3 columns a side and 1 row top and bottom, centred, no background; the task detail's research document view is the same) and **Ask** (right, about 24 %). `h`/`l` move between columns. Library: `j`/`k`, `⏎` reads the row (a task row opens its report; another project's row browses it, below), `o` folds; `i` does nothing. **Browsing another project (`<leader>fr`, decided 2026-11-11 later):** `<leader>fr` in any of the three columns opens the project picker (the rows of `<leader>pp`: `◇` research, `open ·` the open one); picking a project re-roots the library to its research, decisions and docs (code projects only), read-only, without switching the app; picking the open project comes back. `⏎` on a project row does the same. The library's title reads `library · <name> · not open` and that project's row is highlighted. It is loaded when picked and not refreshed (pick it again to reload), and not remembered: reading mode always opens on the open project. Ask is off meanwhile (`i` says "Ask works in the open project; switch with <leader>pp to ask about this."). The Tangents section stays, as it is the same whatever project is shown. `<leader>pp` stays the only way to switch projects. Reading column: `]s`/`[s` select the next or previous citation id (each id of `[F1, S2]` is a stop; the status bar shows `[F1] 1/7`), `gd` opens the cited finding or source, `gx` opens a web source in the browser (the core runs `$BROWSER` or `xdg-open`; on a web source with no citation in view, `gx` opens that page), `Ctrl-o` goes back, `]]`/`[[` jump between headings, `zc`/`zo` fold a section, `/` searches, `i` asks. HTML is converted to markdown; local PNG images show with kitty graphics where the terminal has them, else as a `▣ image: alt · path` line. Ask: `i` (or `Ctrl-j`) types a question about the open report; its answers cite with the same markers, colour them, and `]s`/`[s`/`gd`/`gx` work on the latest answer; `dd` closes the session. `Esc` in Normal mode leaves reading mode from any column; in Ask's chat bar `Esc` only returns to Normal mode. Actions that show something in Layout B (the board, the inbox, an agent picked in the switcher, …) leave reading mode first.
- **Focus mode (`<leader>z`, `:focus`):** only the conversation and the input, full width, background unchanged (ADR 0013); the screens bar is hidden too. It keeps the agent in view (the coordinator, a slice or a side chat). `<leader>z` again, or any move to the side column (`l`, `<leader>n`, `Ctrl-j`/`Ctrl-k` outside the conversation), leaves it. As built 2026-11-10.

**Buffer-local:**
- **Inbox:** `y` allow once, `A` (Shift-a) always allow, `d` deny, `D` deny with a reason (opens input), `r` reply to a question, `x` dismiss a finished turn or error, `Enter` open the item in full. `n`/`N` stay global search. Rows stay one line; the selected item shows no preview.
- **Inbox item detail:** `Enter` on an inbox item opens it in an `InboxDetail` buffer in the main region: the whole text in the reading column (questions and briefs as markdown; for a permission request, the tool and its full input). The same `y A d D r x` keys work there, `⏎` opens the agent, and `Esc` goes back to the inbox. Exception: `Enter` on a finished turn opens the agent's conversation, which is that item's full text, and opening it clears the item (ADR 0001). Task #5, 2026-11-09.
- **Task detail, research (R3, keys changed 2026-11-11):** a task with research gets a Research section (report, rounds with their briefs, findings, sources; a queued round shows as `queued (2nd in line)`). `j`/`k` scroll line by line again; `Tab`/`Shift-Tab` jump between the research rows (wrapping); `Enter` reads the selected row in the reading column (citation markers `[3]`, `[F3]`, `[S2]` coloured), `Esc` back to the detail. `e` on a selected research row opens that file in `$EDITOR` (the core's editor hand-off); with no row selected `e` is the notes action; in the reading view `e` edits the open file. `:research` lists the tasks that have research.
- **Research commands (2026-11-11):** `:round <task> <brief>` requests a round; while another round is open it is queued (its `brief.md` is written at once, the Activity feed says "round queued (2nd in line)") and opens, in request order, when the open one closes (`research_write_report` or `:round close`), when the coordinator is told "Round N for #T is now open; send its subagents." `:round drop <task> [n]` drops a queued round (the latest one by default). `:research kind <decision|question>` sets what the focused or selected task is for (a decision is held to the decision template); the coordinator can also set it with `research_start_round`'s `kind`. `dd` on a task with an open or queued round asks "Task #T has an open research round. Close it and archive? y/n": `y` closes the round (findings kept, noted in Activity), drops the task's queued rounds, archives, and the next queued round opens.
- **Unfiled findings (2026-11-11):** a coordinator subagent that used `WebFetch` or `WebSearch` while no round was open is stored with no task and raises a Needs-you item "Unfiled finding: '<label>' (N sources)". `y` or `Enter` opens a picker over the tasks and moves the finding and its source files to that task's research folder as a quick finding; `d` deletes it and its files.
- **Task tree** (now the efforts tree; task #69 removed the side column's tree): `Enter` on an agent opens its conversation; `Enter` on a task opens a task detail view (title, P-level, bucket, notes, decisions, linked PR, agents; mock the notes and a couple of decision entries). `o` expand or collapse, `a` add task, `e` edit title, `s` cycle status, `b` cycle bucket, `p` cycle P-level, `J`/`K` reorder within `Now`, `dd` archive.

**Chat input (Insert mode):** plain multiline input that wraps at word boundaries (only a word longer than the line is broken; task #4, 2026-11-09). `Enter` sends. `Shift-Enter` (where the terminal reports it) and `Alt-Enter` insert a newline. `Ctrl-k` leaves the bar for the conversation above, keeping the draft and its cursor; `Ctrl-j` or `i` comes back; `PageUp`/`PageDown` scroll the conversation while typing (ADR 0010). **Completion:** `/` at the start of the bar lists the session's slash commands and skills with their descriptions; `@` lists paths (a plain `@foo` fuzzy-matches the session's files that git does not ignore; `@~/`, `@/`, `@./`, `@../` browse one directory at a time, dotfiles once a dot is typed). `Up`/`Down` or `Ctrl-p`/`Ctrl-n` move, `Tab` accepts, `Enter` accepts unless the row is already typed (then it sends), `Esc` closes the popup. The text goes to Claude Code as typed; it reads `/name` and `@path` itself (docs/spikes/slash-and-at.md). `:skills` (or `:commands`) opens the same list in the picker, with each description in the preview. `Ctrl-w` deletes a word, `Ctrl-u` the line. No vim editing inside the input. `Ctrl-V` asks the core to read the system clipboard (`wl-paste`, else `xclip`; the UI itself runs no process and writes no file, task #13): an image (PNG, JPEG, GIF or WebP, up to 5 MB, at most 10 per message) is attached and shown as a chip such as `[image 1 · 412 KB]` above the input, and the sent message shows the same chips; otherwise the clipboard's text is pasted at the cursor. `Backspace` on an empty input removes the last chip. Chat bars only (task #1, 2026-11-09).

**Interrupt** is a Normal-mode action (`<leader>sx`), because `Esc` belongs to mode switching.

A which-key popup (press Space, wait, see the bindings) is planned for later. Build it only if it falls out naturally.

## Milestones for this session (adjust order if you see a better one)

1. Workspace skeleton, event loop, mode state machine, status bar.
2. Fixed layout (conversation on the left, inbox over tree on the right) and focus movement.
3. Task tree buffer on mock data, with expand/collapse, glyphs, branch lines and live updates from `MockCore`.
4. Inbox buffer, with inline approval keys and the item detail.
5. Conversation buffer, with Insert mode sending to the mock and a streamed mock reply.
6. Command mode, the session switcher and the picker.
7. Board (since replaced by the efforts tree, ADR 0032 §3) and focus mode (the worktree view was dropped, ADR 0032 §2).
8. Quick capture, the Unsorted / Now / Next / Later tree grouping, the permission-mode switch and badge, and context fill in the status bar and tree.

Apply the readability rules from the start (milestone 5 onward), not as a final pass.

**Out of scope:** real Claude Code, SQLite, MCP, settings files, splits, Visual mode, TOML keymaps.

## Testing

- Unit tests for the mode state machine and keymap resolution.
- Rendering snapshot tests with ratatui's `TestBackend` (`insta` is fine).
- Run `cargo clippy` and `cargo test` before telling me a milestone is done.

## Reference

- The full design (decisions, architecture, spike results) is in the Dovetail design doc: https://claude.ai/artifact/Lbsz6jYHREqaPmdWpstK8N
- The implementation plan for this session: https://claude.ai/artifact/WYWjqZJsuADXjYPMepwoho
- The project README is in the Dovetail project as `claude/README.md`.
