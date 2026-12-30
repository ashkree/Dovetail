# Building areas

**Status: waits for the user's go. Nothing here is built.** Written 2026-12-30, after the user asked: "I want this feature built already". What areas are and why: [ADR 0038](../adr/0038-areas.md) and [the grill record](area-system.md). This page says how they get built, and does not reopen what those settle.

**Goal:** the coordinator gives each job to an area that already knows that part of the program, and the user follows it in the window.

## Keywords

| Word | Meaning |
|---|---|
| Area | A stored record: a name, the paths it looks after, a page of notes, a colour. Its chat can be replaced |
| Job | One task given to one area, with a brief |
| Code copy | A git worktree that belongs to the project. An area borrows it for a job |
| Build | An effort with an approved plan |
| Helper | A worker with no area, for a small fix. This is what a slice becomes |

## Done when

1. An area gets a second job, days later and after a restart, and starts it with its notes.
2. With one code copy, two areas take turns, and an area that waits for an answer does not hold up the other. No work is lost.
3. The user gives one go on a plan, and hears again only for the reasons in ADR 0038 point 5.
4. The window shows the areas that have something to do, "2 more, off", and each area's work, chat, changes and notes.
5. Everything Dovetail runs stays under one memory limit (Linux).

## Steps

Each step lands by itself and leaves Dovetail working. Slices keep running until step 5.

| Step | What works after it | Where |
|---|---|---|
| **1. Areas and their jobs** | The coordinator makes areas and gives them jobs. An area switches on, works in a borrowed copy, writes its notes and switches off | Core |
| **2. Areas in the window** | The sidebar's lines, an area's page with its notes, a colour that stays | Screens, a little Core |
| **3. One go, and the queue** | A plan with Go on the page. Approved builds wait in an order the user can change | Core, Screens |
| **4. Limits** | One memory limit for everything, and heavy checks one at a time | Core |
| **5. Slices go** | Helpers replace slices, effort leads are removed, prompts and docs match | All |

Step 1 comes first because everything else shows or steers what it stores. After step 2 the user can try areas on real work.

## Step 1: areas and their jobs

**Storage.** One migration, `state/0028_areas.sql` (the number is taken when it lands):

- `areas`: `id`, `name` (unique among open ones), `paths` (JSON, each with its repo), `notes`, `colour` (0 to 5), `agent_id`, `created_ms`, `last_on_ms`, `closed_ms`.
- `jobs`: `id`, `area_id`, `task_id`, `repo_id`, `brief`, `model`, `effort`, `state` (`queued`, `running`, `waiting`, `done`, `dropped`), `branch`, `copy`, `summary`, times.
- Both need rules in `storage/merge.rs`: a project merge refuses tables it does not know. If a merge leaves more than six areas, they all stay, and no new one can be made until some are closed.

**API.** `dovetail-api/src/agents/area/`, laid out like the other features: `Area`, `AreaId`, `Job`, `JobState`, `AreaCommand`, `AreaEvent`, and `Snapshot::areas`. `AgentKind::Area` is the area's session.

**Tools for the coordinator**, in a new suite `areas`:

| Tool | What it does |
|---|---|
| `areas_list` | Every area, on or off, with its paths, notes and last job |
| `areas_create` | Name, paths, first notes. The seventh is refused, with the list |
| `areas_update` | Name, paths, notes |
| `areas_close` | Closes one. With `into`, its paths and notes go to another area: a merge |
| `areas_start_job` | Area, task, brief, repo, model and effort. Queued when no place or copy is free |

**One tool for the area:** `coordination_finish_job`, with a summary, where the work landed, and the new notes. Notes are required and limited to one page (6,000 characters), so a job cannot end without them.

**A job, from start to end** (`dovetail-core/src/agents/area.rs`):

1. It waits for a place (`max_areas_on`) and a copy.
2. The copy is prepared, on a blocking task: a new branch `dovetail/<area>-<job>` from the up-to-date default branch, links, the recipe's setup.
3. The session starts in the copy. It resumes the area's chat, or starts fresh with the notes and the paths. The first message is the brief.
4. The area works, lands with its landing skill, and calls `coordination_finish_job`.
5. The core checks that the copy is clean and its commits are saved, stores the notes, stops the session and frees the copy.
6. The coordinator reviews. A fix is a new job for the same area, which still has its chat.

**Code copies** (`dovetail-core/src/code/copies.rs`, on top of `worktree.rs`):

- They are `<repo>/.worktrees/copy-1` and `copy-2`, and stay between jobs with their build output. `code_copies` limits how many are in use at once in a project; a project with several repos has its own folders in each.
- **A waiting area gives its copy back only when another job needs it.** The area is told to commit to its branch first. Nothing is taken from a copy with uncommitted work, and Dovetail never commits for it.
- When the answer comes, the job waits for a copy and goes on with its branch.
- In a folder without git, one area writes at a time.

**A fresh chat, only between jobs**, when the last one was over 50% full, or the area was off for more than 7 days, or the saved chat is gone. Both numbers are constants, to be tuned in use.

**What exists and is reused:** `worktree::create` before launch (the way `agy` slices start today), `carry::carry_session` (Claude Code resumes a chat only from its own folder, and an area may get another copy next time), the slice queue's restart handling, `coordination_report`.

**After a crash or restart**, a running job is shown as stopped, with its branch and copy kept, and goes on at the next message, as slices do.

## Step 2: areas in the window

- `view/side.rs`: areas with something to do get a line each; the rest are "2 more, off", which opens the full list. Helpers follow.
- `view/worker.rs` becomes the page of an area too: work, chat, changes, and **notes**, which the user can read and edit.
- `tone()` takes the area's stored colour instead of counting workers.
- `Act` gets: open an area, edit its notes, stop its job, close it. All direct, none through the AI.
- **The TUI** lists areas where it lists slices, with nothing new to press.

## Step 3: one go, and the queue

- **A build is an effort**, with new columns: `plan` (one page), `stage` (`planning`, `waits_for_go`, `queued`, `building`, `finished`) and `position`. Its jobs are the jobs of its tasks.
- `efforts_propose_plan` puts the plan on the page with **Go** and "Change something". Go is a direct action.
- `areas_start_job` is refused while the task's build has no go. A task in no build is a small fix and goes to a helper or an area without one.
- When a build finishes, the core tells the coordinator which one is next. An area the next build needs stays on.
- `J` and `K` change the order. An urgent fix goes next and never cuts into a job.
- `plan-with-me` and `review-before-done` are rewritten for areas, jobs and the one go. A fresh reviewer still checks before anything is called done.

This takes the place of [`queue.md`](queue.md), which is kept by hand today.

## Step 4: limits

New settings in `config.toml`, with the values from [checks and limits](../research/checks-and-limits.md):

| Setting | 32 GB | 16 GB |
|---|---|---|
| `max_builds` | 2 | 1 |
| `max_areas_on` | 3 | 2 |
| `code_copies` | 2 | 1 |
| `[memory] total_gb` | 20 | 9 |
| `[memory] heavy_gb` | 12 | 8 |

- **Without a setting**, the column is chosen by the machine's memory: under 24 GB gets the smaller one. Steps 1 to 3 already use the first three.
- **The memory limit** is one systemd slice around every session (`--slice=` in `SystemdScope`).
- **Heavy checks:** the recipe lists them, `[checks] heavy = ["npm run typecheck"]`. An area runs them as `dovetail heavy -- <command>`, which waits for its turn on the machine. This rests on the prompt: a heavy check run without it is still held by the memory limit.
- **On a Mac** there is no shared memory limit; the limit per session stays. Heavy checks take turns there too.

## Step 5: slices go

- A helper is a job without an area: a fresh session, a borrowed copy, no notes. `project_start_slice` and `project_archive_slice` go, and so does `max_slices`.
- Effort leads go, with their role prompt and the TUI's `:effort chat` (ADR 0038).
- Slices that still run at the update finish as they are, in their own worktrees. No new ones start.
- `config/roles/area.md` replaces `slice.md`; `coordinator.md`, `scripts/bootstrap.sh`, `GLOSSARY.md`, `AGENTS.md`, `docs/architecture.md` and ADR 0038's status follow.
- Dovetail's own areas start from the pages in [`docs/areas/`](../areas/): Core, Platform, Screens.

## Taken as recommended

The go on this plan also approves these, unless the user says otherwise:

| Open until now | Taken |
|---|---|
| How much runs at once | The table in step 4 |
| Which checks an area runs | Light ones whenever it likes, the full type check once per job. All tests once before landing, by the pull request where there is one |
| A build that waits for the user | It keeps its place. Others use only what is free |
| Efforts (left open in ADR 0038) | They stay, as builds |
| The TUI | Shows areas in its worker list and gets nothing else |
| Order | Before the GUI's step 5, and before the parked [pipeline](pipeline.md), which would build on this |

## What is tested

- Two areas never hold the same copy, also after a crash.
- A copy with uncommitted or unsaved work is never handed on.
- A job goes on with its branch in a different copy, and the chat resumes there.
- Notes survive a restart and a fresh chat, and a job cannot end without them.
- The seventh area is refused; a merge keeps both areas' notes.
- No job of a build starts without its go.
- An existing `state.db` with running slices opens after each migration.

All with the fake driver. One check with real Claude Code sessions on a scratch repo needs the user's yes, because it costs money.

## Risks

- **An older `dovetail` cannot open the data after step 1.** Copy `~/.local/share/dovetail` before installing. Installing needs the user's yes.
- **Reused copies carry leftovers.** Ignored files from one job stay for the next. That is the point for build output, and a trap for generated files.
- **Resuming in another folder** is used for moved repos today, not between every job. It is the first thing step 1 tries, as a small spike.
- **Two places change the window.** The coordinator on the home computer leads the GUI and also works on `main`. Steps 2 and 3 touch the same files, so only one of the two works on the window at a time.
- **Areas may not pay off.** The evidence is one day and two areas. The usage record counts second jobs per area and fresh starts; if second jobs stay rare, ADR 0038 was wrong.
- **The 16 GB numbers are a guess** until the work computer's checks are measured.
