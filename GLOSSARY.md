# Dovetail

A keyboard-first app for running many Claude Code agents across a project's lines of work. Terms marked **(v2)** are new in `docs/design-v2.md`; **(changed in v2)** means the v1 meaning no longer holds; **(v1 TUI)** means the term lives only in the frozen terminal UI.

## Language

### Projects

**Home** (v2):
The first screen outside a project: a dovetail joint over the recent projects and a few one-key actions; picking a project opens it. It can be opened from anywhere.
_Avoid_: dashboard, launcher, greeter, splash, project switcher

**Project** (changed in v2, ADR 0031):
A named workspace holding one optional working directory, any number of exclusive git repos (including none), and one account.
_Avoid_: workspace (for the thing itself), repo, folder

**Working directory** (v2, ADR 0031):
A project's optional local folder on disk where its coordinator runs and human-readable outputs (`.dovetail/`) live; when unset, Dovetail uses its internal folder for the project.
_Avoid_: project folder, company folder, repo root, home dir

**Repo** (v2, ADR 0031):
A git repository attached exclusively to one project.
_Avoid_: project, checkout, codebase

**Moved repo** (v2, ADR 0033):
A registered repo found at a new path on disk, recognised by its shared history while its old path no longer holds it; Dovetail re-points it and keeps its project.
_Avoid_: relocated project, new project, clone (a second copy, which is never a moved repo)

**Merge** (v2, ADR 0033):
Folding one project's whole history into another, which is the base and keeps its numbers; the merged-in project then no longer exists.
_Avoid_: absorb, combine, import

**Account** (v2, was Profile):
The Claude Code account a project's sessions run under, one per project.
_Avoid_: profile, login, identity

**Effort** (v2):
One line of work in a project, with a kind (feature, fix, cleanup, research or experiment), a defining question or goal, and acceptance criteria. Every task belongs to one.
_Avoid_: epic, initiative, stream, thread

**Acceptance criterion** (v2):
A condition an effort must meet; it is ticked only after an agent claims it with evidence and the user approves. An effort never closes without the user's review.
_Avoid_: requirement, goal (the effort's defining aim), definition of done

**"Where was I" card** (v2):
An effort's summary of what it is, what was last done, what waits on the user and the next step, shown first when the user returns to the effort.
_Avoid_: status, summary, handoff (which is the whole set of cards a fresh coordinator gets)

**Effort proposal** (v2):
A card the coordinator posts in the chat, in a fixed template, suggesting a new effort or new criteria for one. The user answers in the chat with yes, no or edits; edits produce a revised proposal, and only a yes creates anything.
_Avoid_: draft effort, effort request

**Efforts tree** (v1 TUI, ADR 0032 §3):
The full-width view in the main region (`<leader>e`, `:efforts`) listing the project's efforts, each with its tasks and their agents; it replaced the kanban board.
_Avoid_: board, kanban, effort list

**Running effort** (v2):
An effort that counts against the machine's soft limit on parallel lines of work; the count shows and never blocks.
_Avoid_: active effort, open effort

### Agents

**Coordinator** (changed in v2, ADR 0031):
The one session per project the user works with directly, running in the project's working directory (or Dovetail's internal folder when unset) with every repo attached, and never stopped.
_Avoid_: lead, main agent, orchestrator

**Project chat** (v2):
The coordinator's single conversation for a whole project, where every message carries an effort tag.
_Avoid_: effort chat, thread (a filtered view of one effort's messages), coordinator chat (accepted as a synonym)

**Effort tag** (v2):
The effort a chat message belongs to: the focused effort for the user's messages, the task's effort for a worker's reports.
_Avoid_: label, channel, topic

**Effort lead** (ADR 0035; gone since helpers, ADR 0038):
A second coordinator for one effort. Old usage records still name it.
_Avoid_: using it for anything that exists

**Slice** (until helpers):
A worker from before areas and helpers: a session with one piece of work in one repo and a worktree of its own. Those open at the update finish their work; no new ones start.
_Avoid_: using it for an area or a helper

**Area** (ADR 0038):
A lasting part of the project with one worker: its paths, its colour and one page of notes. It is off unless it has a job. At most six per project.
_Avoid_: slice, module, worker (in code)

**Helper** (ADR 0038):
A worker for one small job without an area: a fresh session in a borrowed code copy, with no notes, gone when the job is over. It is named by a number ("Helper 1").
_Avoid_: slice, subagent, temporary area

**Worker**:
Whoever does a job: an area or a helper. Also an old slice.
_Avoid_: agent (every session and subagent is one)

**Notes** (of an area):
The one page an area rewrites at the end of each job, and starts the next one with. The user can read and change it.
_Avoid_: memory, handoff

**Job** (ADR 0040):
One piece of work an area or a helper does on one task, from its brief to its landing. A worker has one at a time; how many run in a project follows the limits in `config.toml`, and the others wait.
_Avoid_: slice

**Build** (ADR 0040):
One piece of planned work of an effort, from its plan to the user's "good". Its work is done in jobs; the stage called build is a step of a job. A **large** build has several jobs, and is reviewed once more as a whole. An effort has one build at a time.
_Avoid_: feature, epic, compile (as a name for it)

**Go**:
The user's yes to a build's plan. No job of the build starts before it, and only the user gives it.
_Avoid_: approval (that is for tools), OK

**To try**:
Where a finished build waits for the user: before it lands where work lands by a pull request or stays on its branch, after it landed where work goes to the default branch. "Good" ends the wait, "Change this" gives the area that worked last one more job.
_Avoid_: testing, acceptance, QA

**Build queue**:
The builds with a go of which nothing has begun, in the order of their go or as the user moved them. Dovetail starts them by itself.
_Avoid_: slice queue (slices waiting for a free place)

**The build's own branch**:
Where the jobs of a large build land when the user tries it before it lands, `dovetail/build-<id>-<name>`. The whole lands from there once the user says "good".

**Pipeline** (ADR 0040):
The sizes work can have and the stages of each, in `pipeline.toml` for every project and `projects/<id>.pipeline.toml` for one. Only the user changes it; an agent proposes. An edit applies to new work.

**Size** (of a job or a build):
What decides its stages, by name: small (one job, no plan), medium (one job), large (several jobs, and only those), or one of the user's own for work of one job.

**Stage** (ADR 0040):
A step of a job: build, review, land, or one of the user's own, done by the area ("worker") or a fresh reviewer. Its session ends it with `coordination_finish_stage`; Dovetail decides what comes next. Work keeps the stages it was given.
_Avoid_: phase, step

**Reviewer** (ADR 0040):
A fresh session that checks a job's work in the same code copy, and cannot change files. New for every review.
_Avoid_: checker, review slice

**Idea** (ADR 0040):
Something the user thinks through in a chat of its own, which sees the project's notes and not its code. It is open until the user closes it, also after it was sent.
_Avoid_: draft, proposal, side chat

**Idea page**:
The one page an idea's chat writes, `.dovetail/ideas/<name>.md`, with each point marked decided, suggested or unknown. The coordinator reads it once the user has sent it.
_Avoid_: plan (that is the coordinator's), spec

**Product page**:
`.dovetail/product.md`, one page on what the product does, without code. The coordinator keeps it, for chats that do not see the code.
_Avoid_: README, docs

**Code copy**:
A worktree that belongs to the repo rather than to a session, `<repo>/.worktrees/copy-1`, `copy-2` and so on. It stays between jobs with its build output; each job works in one on a new branch. An area that waits for an answer gives its copy to another job that needs one.
_Avoid_: pool, slot

**Side chat**:
A session the user opens for a question or some research: it cannot change files and runs only read-only commands, works in the main checkout, with no worktree or task, and shows in the side panel (ADR 0011; side panel decided 2026-11-11).
_Avoid_: scratch session, helper

**Side panel**:
The pane in the side column, below the overview, that shows side chats and tangents (later also the grilling helper) beside the coordinator's conversation; `<leader>?` toggles it.
_Avoid_: drawer, sidebar

**Ask**:
Reading mode's read-only session about one research task's report, in its research folder and apart from the coordinator: it answers from the report and the files it cites, citing them as `[F n]` and `[S n]`, and shows only in the Ask column (ADR 0018). One per research task; a new report closes it.
_Avoid_: ask subagent, report chat, side chat (which is project-scoped and opened by hand)

**Subagent**:
An agent a session spawns, at Claude's choice, for quick self-contained work. It shares its parent's worktree unless Claude isolates it. Subagent work with no task shows as **untracked** under its effort (v2).
_Avoid_: agent (which also covers sessions), worker

**Foreground subagent**:
A subagent that shares its parent's to-do list and can have to-do items.
_Avoid_: blocking subagent, inline subagent

**Background subagent**:
A subagent that cannot have to-do items and appears as one node with its description, progress, summary and cost.
_Avoid_: background task

**Driver**:
The headless CLI backend that runs a session behind `SessionDriver`, either Claude Code (`claude`, stream-json) or agy (`agy`, ACP JSON-RPC). Each coordinator or worker runs on one driver at a time.
_Avoid_: backend, provider, runner

**Driver switch**:
Moving the coordinator from one driver to another through the `:fresh` flow, seeded with a handoff (or Dovetail's facts and the old transcript path when the outgoing session cannot answer) or as a clean start. Only the coordinator switches driver; a helper stays on the driver it started with, and areas run on Claude Code.
_Avoid_: live migration, hot swap

**Quota group**:
A provider-reported bucket of models that share rate-limit windows (such as Claude Code's 5-hour and weekly limits, or an agy model group shown in `:usage`).
_Avoid_: tier, pool, rate-limit bucket

### Work

**Task** (changed in v2):
A piece of the user's own work in one effort, with or without agents attached. Dovetail sets its status: To do, In progress when an agent starts on it, Review when the agent finishes or opens a PR, Done when the user approves the merge. Its to-do items never decide it. A task that serves no acceptance criterion is flagged.
_Avoid_: subtask, ticket, to-do

**Unsorted** (v2):
The effort every project starts with, holding the tasks nobody has put in an effort yet. It cannot be renamed or closed.
_Avoid_: inbox, backlog, default effort

**Reasoning effort**:
How hard a session's model thinks, from low to max; a setting of the session, unrelated to efforts.
_Avoid_: effort

**Related task**:
A task linked to another both ways, with no effect on either one's order or status. Quick capture relates the new task to the task in focus unless told not to.
_Avoid_: subtask, child task, linked task

**Follow-up**:
A task raised because of another, which it names as the task it follows up.
_Avoid_: subtask, related task

**Decision**:
An entry in a task's decision log: what was decided, optionally why, and the alternatives that lost. Entries are never edited; a later one supersedes an earlier one.
_Avoid_: note, ADR (the repo's own decision records)

**To-do item**:
An entry on Claude's native list, shown under the session or foreground subagent that created it. Claude's tools call these tasks (`TaskCreate`, `TaskUpdate`), but they are never Dovetail tasks.
_Avoid_: task, subtask, checklist item

**`task_*` event**:
A stream event reporting on a subagent run, such as `task_started` or `task_notification`. It describes neither a task nor a to-do item.
_Avoid_: task, task update

**P-level**:
How important a task is, from P0 to P3.
_Avoid_: priority, severity

**Journal** (retired, ADR 0032):
v1's daily end-of-day markdown record (ADR 0012); retired in favour of internal ephemeral handoffs and per-effort "where was I" cards.
_Avoid_: log, diary, daily notes

**Handoff** (changed in v2, ADR 0032):
Ephemeral context passed to a fresh coordinator on context fill, manual `:handoff` or driver switch — internal to Dovetail, and transitioning to every effort's "where was I" card.
_Avoid_: summary, briefing, journal

### Conversation

**Prompt**:
What the user sends an agent, starting a turn of its conversation.
_Avoid_: message, input

**Message**:
Text one agent sends another through Claude Code's native messaging. Messages appear in Activity and carry no authority.
_Avoid_: prompt, chat

### Attention

**Needs you**:
The inbox tier holding everything waiting on the user, including each agent's latest finished turn. A task shows as needs you while one of its agents has an item here.
_Avoid_: alerts, notifications

**Overview**:
The side column's list of what needs the user, what runs, what waits for a slot and which efforts are idle, in four sections: Needs you, Running now, Queued, Idle (task #69). The full board is the efforts tree.
_Avoid_: sidebar, dashboard

**Activity**:
The inbox tier holding what asks nothing of the user, such as PR pushes, CI status and messages between agents. It is a separate feed.
_Avoid_: inbox item, log, notifications

**Inbox item**:
An entry in Needs you, of one of four kinds: permission request, question, finished turn or error.
_Avoid_: alert, notification

**Round of questions**:
Questions an agent asks together with one `core_ask_user` call, each usually with **options**: answers to pick from, the recommended one first. A question stays open while the user talks about it.
_Avoid_: round alone (that is a research fan-out), form, poll

**Permission request**:
An inbox item asking the user to allow or deny a tool use.
_Avoid_: approval (the answer, not the request), prompt

**Question**:
An inbox item from an agent's `inbox_ask` call. It never blocks the agent: `inbox_ask` returns at once, and the answer arrives later as a message (ADR 0007). A message in the chat leaves it open. The asking agent may withdraw it, and the coordinator may dismiss it with a reason (ADR 0029).
_Avoid_: blocker, prompt

**Proposal**:
An inbox item where the coordinator suggests a research idea or decision for the user to accept or decline. Nothing is written until the user accepts it.
_Avoid_: approval (the user's answer), suggestion, request

**Finished turn**:
An inbox item showing a preview of the last message from an agent whose turn ended. An agent has at most one, and the newest replaces the last. It does not mean the agent or its task is done.
_Avoid_: completed, done, result

**Error**:
An inbox item reporting a driver error, a crash or a memory kill.
_Avoid_: crash, failure

### Research

**Round**:
One fan-out of research subagents on a research task, with the user's criteria kept as its `brief.md`. A task has many rounds across days (ADR 0015).
_Avoid_: run, iteration, session

**Finding** (changed in v2):
A result of research. In v1, one research subagent's full raw report, saved automatically and never fed back into the coordinator's context; in v2 findings appear only as finding cards. How the two map is open.
_Avoid_: result, output, summary

**Source**:
A page or file an agent actually fetched or read, known from its tool calls rather than from links in its prose, with a cached copy of what the tool returned.
_Avoid_: link, reference, citation (the marker, not the thing)

**Report**:
The coordinator's curated synthesis for one research task, `report.md`, rewritten each round and citing findings and sources by id.
_Avoid_: summary, write-up

**Tangent**:
A question that does not belong to the current project, answered in Tangents, a built-in research-only project that is always there, with sources, and kept there until the user attaches it to a task, or triages it (the morning's "new tangents" item, or `:tangents`): files it into a project, starts a task from it or drops it (ADR 0017).
_Avoid_: side chat (which is project-scoped), aside

**Tool group**:
The workspace object a Dovetail MCP tool acts on, written as the start of its name: `inbox_ask`, `efforts_get`, `areas_start_job`. A group only names; each tool is granted to roles one by one (ADR 0029).
_Avoid_: suite (ADR 0016's grant unit, retired), toolset, namespace

**Altitude**:
Whether research is macro (business, economics, direction) or micro (implementation). It decides where the research lives; size decides how it runs.
_Avoid_: scope, level, depth

**Reading view** (v2):
The main-view display for a long report, kept because findings are cards but reports are prose.
_Avoid_: reading mode (the v1 TUI preset), reader

**Reading mode** (v1 TUI):
The second layout preset, `<leader>r`: the library on the left, the reading column in the middle, Ask on the right, in place of Layout B, which comes back as it was (ADR 0018).
_Avoid_: reader view, focus mode (which only hides the side column)

**Library**:
Reading mode's left column: projects, the open project's research tasks with their report, rounds, findings and sources, the decision log and the repo's docs.
_Avoid_: tree (the task tree), shelf (the map shelf)

**Research-only project** (changed in v2):
In v2, a project with no repos; whether the separate project kind stays is open. In v1, a project of the research kind: it exists for macro research and has no repo, no worktrees and no slices; its sessions run in Dovetail's own folder for it (ADR 0015).
_Avoid_: notes project, non-code project

**Companion** (superseded):
A GUI window the user could open beside the terminal UI, which never held the only way to do something (ADR 0019). Superseded by ADR 0030: the TUI is the main client, and long reading and canvases go to a page the core serves.
_Avoid_: GUI, viewer, canvas window, desktop app

### Canvas

**Canvas** (v2):
An effort's board: one per effort, from the start, holding its blocks and their cards (ADR 0027).
_Avoid_: board (the v1 kanban view, removed by ADR 0032), whiteboard, map

**Block** (v2):
A framed region on a canvas with a layout (question tree, options compare, free area) and a title. Agents and the user add blocks; Dovetail places them in empty space (ADR 0027).
_Avoid_: framework (the old name of a layout), frame, group

**Card** (v2, ADR 0032):
One item on a canvas, in a block, of a fixed kind: finding, source, idea, decision or question. Agents add and link cards; Dovetail places them and nothing already placed moves.
_Avoid_: node, note, sticky

**Incoming strip** (v2):
The edge of a canvas where cards an agent put in no block wait until the user places them.
_Avoid_: inbox (the attention list), queue

### Maps (dropped, ADR 0032)

Built-in visual maps (`dovetail-maps`, `maps_draw`, map shelf, structure and swimlane maps) are dropped in favour of external diagramming tools such as Excalidraw MCP.

### Build

**Heavy check**:
A check that needs much memory or time, listed in the recipe (`[checks] heavy`). Workers run it as `dovetail heavy -- <command>`: one at a time on the machine, under its own memory limit.
_Avoid_: slow test, build

**Landing skill**:
The skill that says how a project's finished work lands: `land-on-main` or `open-pull-request`. Without one, the work stays on its job's branch.
_Avoid_: merge strategy, landing mode, delivery

**Worktree recipe**:
A project's instructions for preparing a new worktree: files to symlink in, plus an optional setup command.
_Avoid_: setup script, template, worktree config

**Profile** (replaced in v2 by Account):
v1's name for a named Claude Code account kept in its own config folder, picked per project in its worktree recipe.

**Self-hosting point**:
The earliest milestone after which the rest of Dovetail's build runs inside Dovetail.
_Avoid_: bootstrap, dogfooding

**Upgrade**:
Replacing the installed Dovetail with a newer build by restarting it at a quiet moment; the sessions resume (ADR 0014).
_Avoid_: update, hot reload, live edit
