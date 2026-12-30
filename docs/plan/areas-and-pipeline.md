# Areas and the pipeline, in one build

**Status: the concept is settled with the user (2026-12-30). Nothing is built: the steps and the choices under [Taken as recommended](#taken-as-recommended) still need their go.** Written 2026-12-30. The user: "I want this feature built already" (areas), then "i just recalled the pipeline work. Lets go back to that might as well bring it on in one go".

- **Areas**, what and why: [ADR 0038](../adr/0038-areas.md) and [the grill record](area-system.md).
- **The pipeline**, its stages, the idea page and the file: [the pipeline draft](pipeline.md).
- **This page** says how they fit together and get built. Where it differs from the draft, this page wins.
- **Changed 2026-12-30**, after [a comparison with other workflows](#compared-with-other-workflows): the user took all three changes.

**Goal:** work moves from idea to "I use it" through stages the user can edit, and each job goes to an area that already knows that part of the program.

## How they fit

**The pipeline says what happens next. Areas say who does it.**

```
 once per build            for each job, by its area           once per build
 ideate -> shape -> GO ->  build -> review -> land         ->  try -> "good"
                             ^        |
                             +--------+  sent back
```

| Size | What it is | Stages |
|---|---|---|
| **Small** | One job, no plan: the request is the go | build, land |
| **Medium** | A build with one job | shape, build, review, land, try |
| **Large** | A build with several jobs, often in several areas | ideate, shape, build, review, land, a review of the whole, try |

- **One job unless both halves are really big.** One area does the whole feature, also when it touches another area's paths. A job is split only when each half is large and the plan says how they connect (ADR 0038 point 3).
- **The plan shows its weight before the go**, in one line: "3 jobs in 2 areas, 4 reviews". Work sent back or found by a review can add to it.
- **Build, review and land run for each job.** The other stages run once per build.
- **Review comes before landing.** The area keeps its copy and its chat until the work has landed, so it fixes findings itself. The reviewer is a fresh session that Dovetail starts, in the area's copy, unable to change files. The area's session is off meanwhile, so a review needs no extra place.
- **A build with several jobs is reviewed once more as a whole**, by a fresh reviewer with the plan and all its commits: do the pieces fit, and is anything missing? What it finds becomes a job. This is the same `review` stage, run again by Dovetail, so the file needs no extra stage.
- **"Try" follows how the project lands its work** (the user, 2026-12-30): after landing with `land-on-main`, before it with `open-pull-request`. A project that has not chosen how work lands tries it first, on its branch. The user can still place it by hand in the project's own pipeline file:

| | Try after landing | Try before landing |
|---|---|---|
| Fits | Your own projects, landing on `main` | Work with pull requests |
| Each job lands | On the default branch | On the build's own branch |
| Then | Review of the whole, try, "good" | Review of the whole, try, "good", and the build lands as one pull request |
| "Change this" | A new job on what has landed | A new job on the build's branch, before anyone else sees it |

- **Trying is one press, without installing.** A project's recipe names a `try` command. "Try it" runs it in a borrowed code copy, on scratch data, and gives the copy back when it is closed. Without a command, the line only says what to open.
- **A build waiting to be tried holds no code copy.** Its work is on `main` or on its branch.
- **"Change this" is one job in the same build**: build, review, land, and back to "To try". No new plan, and no second review of the whole. If the change is really new work, the coordinator says so and plans it as a build of its own.
- **Sent back twice**, the job stops and the coordinator decides.
- **The pipeline draft's step 4, "warm workers", is areas**, whole and not shrunk.

## An example

Filtering chats by tag, in Dovetail itself, which lands on `main`. One area can hold it all, so it is **medium**:

| Stage | What happens | What the user does |
|---|---|---|
| Shape | The coordinator reads the code and asks what is open: one tag or several, which key | Answers |
| Go | A one-page plan: "1 job in Screens, 1 review" | Reads it, presses Go |
| Build, review, land | Screens builds it, saving the tags in the core too. A fresh reviewer finds that old messages have no tags. Screens fixes that in the same chat and lands. Core is told what changed | Nothing |
| Try | One line: "Filter chats by tag: press the key, pick a tag" | Presses "Try it", then "Good" or "Change this" |

As three jobs in two areas, the same feature took at least five reviews and four landings when it was walked through with the user on 2026-12-30. Large is for work like the GUI's first version.

## Keywords

| Word | Meaning |
|---|---|
| Area | A stored record: a name, the paths it looks after, a page of notes, a colour. Its chat can be replaced |
| Job | One task given to one area, with a brief |
| Code copy | A git worktree that belongs to the project. An area borrows it for a job |
| Build | An effort with its own plan |
| Stage | One step of the work, such as "review", with one worker, a prompt and a result |
| Go | The user's yes. Some stages cannot end without it |
| Helper | A worker with no area, for a small fix. This is what a slice becomes |

## Done when

1. An area gets a job in a new build, days later and after a restart, and starts it with its notes. A second job in the same build goes on in the same chat.
2. With one code copy, two areas take turns, and an area that waits for an answer does not hold up the other. No work is lost.
3. The user gives one go on a plan, and hears again only for the reasons in ADR 0038 point 5, or when there is something to try.
4. The window shows the areas that have something to do, "2 more, off", and each area's work, chat, changes and notes.
5. The user changes a stage's prompt, or drops a stage, in a file, and the next work follows it. Dovetail never skips a stage that is there.
6. Finished builds wait under "To try" until the user says "good". In a project that uses pull requests, they land only after that.
7. A build with several jobs is reviewed as a whole before the user is asked to try it.
8. An idea can be worked out in a chat that does not see the code, and sent to the coordinator.
9. Everything Dovetail runs stays under one memory limit (Linux).

## Steps

Each step lands by itself and leaves Dovetail working. Slices keep running until step 7.

| Step | What works after it | Where |
|---|---|---|
| **1. Areas and their jobs** | The coordinator gives jobs to areas. Each job goes through build, review and land in a borrowed copy; then the area writes its notes and switches off | Core |
| **2. Areas in the window** | The sidebar's lines with each job's stage, an area's page with its notes, a colour that stays | Screens, a little Core |
| **3. The file, the go, the queue** | The three sizes in a file the user can edit. A plan with Go on the page. Approved builds wait in an order. A build with several jobs is reviewed as a whole | Core, Screens |
| **4. To try** | Finished builds with "try it", "good" and "change this", before or after landing | Core, Screens |
| **5. Ideate** | The ideas chat, with "send to coordinator" | Core, Screens |
| **6. Limits** | One memory limit for everything, and heavy checks one at a time | Core |
| **7. Slices go** | Helpers replace slices, effort leads are removed, prompts and docs match | All |

The stages are in the code from step 1, with a fixed list, so step 3 only has to read them from a file. After step 2 the user can try it on real work.

## Step 1: areas and their jobs

**First, ADR 0040** records the pipeline. It changes ADR 0024 (status follows the stage), ADR 0038 (review before landing, a chat per build in place of point 9, efforts as builds, the queue) and Decision 8c (a stage's prompt is added to the role's). The go on this plan approves it.

**Storage.** One migration, `state/0028_areas.sql` (the number is taken when it lands):

- `areas`: `id`, `name` (unique among open ones), `paths` (JSON, each with its repo), `notes`, `colour` (0 to 5), `agent_id`, `created_ms`, `last_on_ms`, `closed_ms`.
- `jobs`: `id`, `area_id`, `task_id`, `repo_id`, `brief`, `model`, `effort`, `state` (`queued`, `running`, `waiting`, `done`, `dropped`), `stages` (the list it started with), `stage`, `branch`, `copy`, `summary`, times.
- `passed_stages`: job or build, stage, who, result, page, commit, when.
- All need rules in `storage/merge.rs`: a project merge refuses tables it does not know. If a merge leaves more than six areas, they all stay, and no new one can be made until some are closed.

**API.** `dovetail-api/src/agents/area/`, laid out like the other features: `Area`, `AreaId`, `Job`, `JobState`, `AreaCommand`, `AreaEvent`, and `Snapshot::areas`. `AgentKind::Area` is the area's session and `AgentKind::Reviewer` the reviewer's, each with its own `Role`.

**Tools for the coordinator**, in a new suite `areas`:

| Tool | What it does |
|---|---|
| `areas_list` | Every area, on or off, with its paths, notes and last job |
| `areas_create` | Name, paths, first notes. The seventh is refused, with the list |
| `areas_update` | Name, paths, notes |
| `areas_close` | Closes one. With `into`, its paths and notes go to another area: a merge |
| `areas_start_job` | Area, task, brief, repo, model and effort. Queued when no place or copy is free |

**One tool for the area and the reviewer:** `coordination_finish_stage`, with `pass`, `back` or `blocked`, a line of why, and the page the stage leaves. Only the session doing the stage may call it. An area ends its last stage with its new notes, which are required and limited to one page (6,000 characters).

**A job, from start to end** (`dovetail-core/src/agents/area.rs`):

1. It waits for a place (`max_areas_on`) and a copy.
2. The copy is prepared, on a blocking task: a new branch `dovetail/<area>-<job>` from the up-to-date default branch, links, the recipe's setup.
3. The session starts in the copy. It goes on in the area's chat from this build, or starts fresh with the notes and the paths. The first message is the brief.
4. The area builds, commits to its branch and finishes the stage.
5. The core switches the area off and starts the reviewer in the same copy, with the plan and the commits, not the area's opinion of them. On `back`, the area goes on in its own chat with the findings.
6. The area lands the work with its landing skill and writes its notes.
7. The core checks that the copy is clean and its commits are saved, stores the notes, stops the session, frees the copy and tells the coordinator.

**Code copies** (`dovetail-core/src/code/copies.rs`, on top of `worktree.rs`):

- They are `<repo>/.worktrees/copy-1` and `copy-2`, and stay between jobs with their build output. `code_copies` limits how many are in use at once in a project; a project with several repos has its own folders in each.
- **A waiting area gives its copy back only when another job needs it.** The area is told to commit to its branch first. Nothing is taken from a copy with uncommitted work, and Dovetail never commits for it.
- When the answer comes, the job waits for a copy and goes on with its branch.
- In a folder without git, one area writes at a time.

**An area's chat lasts for one build.** Later jobs and fixes in the same build go on in it; the next build starts a fresh one with the area's notes. So notes are what an area is made of, and the chat only saves rereading within a build. A small job outside a build gets a fresh chat. If a chat is too full for another job, the area starts fresh between jobs, never during one.

**What exists and is reused:** `worktree::create` before launch (the way `agy` slices start today), `carry::carry_session` (Claude Code resumes a chat only from its own folder, and an area may get another copy next time), the slice queue's restart handling, `coordination_report`.

**After a crash or restart**, a running job is shown as stopped, with its branch and copy kept, and goes on at the next message, as slices do.

## Step 2: areas in the window

- `view/side.rs`: areas with something to do get a line each, with the stage of the job; the rest are "2 more, off", which opens the full list. Helpers follow.
- `view/worker.rs` becomes the page of an area too: work, chat, changes, and **notes**, which the user can read and edit.
- `tone()` takes the area's stored colour instead of counting workers.
- `Act` gets: open an area, edit its notes, stop its job, close it. All direct, none through the AI.
- **The TUI** lists areas where it lists slices, with nothing new to press.

## Step 3: the file, the go, the queue

**The file** is `~/.config/dovetail/pipeline.toml`, with `projects/<id>.pipeline.toml` for one project, read by `settings/pipeline.rs`. Its form is in [the draft](pipeline.md#the-file), and what stays out of it: no conditions, branches or loops.

- An edit applies to new work. A mistake is shown with its line, and the last good version stays in use. An agent can only propose a change.
- Prompts are in `~/.config/dovetail/stages/`, installed by `scripts/bootstrap.sh` without overwriting the user's edits. `plan-with-me` becomes `shape.md`, `review-before-done` becomes `review.md`, and the landing skills become `land-on-main.md` and `open-pull-request.md`. The project's recipe still picks which.

**A build is an effort**, with new columns: `size`, `plan` (one page), `stages`, `stage` and `position`. Its jobs are the jobs of its tasks.

- `efforts_propose_plan` puts the plan on the page with **Go** and "Change something". Go is a direct action.
- `areas_start_job` is refused while the task's build has no go. A task in no build is small.
- The coordinator names the size in one line, and the user can change it. Work that grows stops, says why, and moves up a size.
- When the last of several jobs has landed, the core starts a reviewer for the whole build.
- When a build finishes, the core tells the coordinator which one is next. An area the next build needs stays on.
- `J` and `K` change the order. An urgent fix goes next and never cuts into a job. This takes the place of [`queue.md`](queue.md), kept by hand today.

## Step 4: to try

- A build goes to "To try" after the review of the whole, before or after landing as [the project lands its work](#how-they-fit). Its line in the sidebar says what to open, what to look for, and "not installed yet" where that is so.
- **"Good"** finishes the build and its tasks. **"Change this"** starts one job with the user's words, in the area that did the work, and the build comes back here after its review.
- **"Try it"** runs the recipe's `try` command (`try = "..."`, also per repo) in a borrowed copy, with `{worktree}` and the recipe's `[env]` as setup commands have today. It is next to `preview`, which serves a web page. If no copy is free, it says which job it waits for.
- For Dovetail, `scripts/dev.sh` already runs the TUI on scratch data. The window needs the same.
- At `to_try_limit` (5), new medium and large builds wait, with "start anyway". Small work goes through.
- A merged pull request means landed. "Good" means done, or, where try comes first, that the build may land.

## Step 5: ideate

- A new kind of session, `AgentKind::Ideate`: it sees the project's notes and not its repos, and writes only in `.dovetail/ideas/`.
- **A spike comes first:** where it can start without Claude Code reading the repo's `CLAUDE.md` files from the folders above it.
- "Send to coordinator" is a direct action. No other agent reads an idea page before that.
- The page marks each point decided, suggested or unknown ([the draft](pipeline.md#the-idea-page)).

## Step 6: limits

New settings in `config.toml`, with the values from [checks and limits](../research/checks-and-limits.md):

| Setting | 32 GB | 16 GB |
|---|---|---|
| `max_builds` | 2 | 1 |
| `max_areas_on` | 3 | 2 |
| `code_copies` | 2 | 1 |
| `[memory] total_gb` | 20 | 9 |
| `[memory] heavy_gb` | 12 | 8 |

- **Without a setting**, the column is chosen by the machine's memory: under 24 GB gets the smaller one. Steps 1 to 5 already use the first three.
- **The memory limit** is one systemd slice around every session (`--slice=` in `SystemdScope`).
- **Heavy checks:** the recipe lists them, `[checks] heavy = ["npm run typecheck"]`. An area runs them as `dovetail heavy -- <command>`, which waits for its turn on the machine. This rests on the prompt: a heavy check run without it is still held by the memory limit.
- **On a Mac** there is no shared memory limit; the limit per session stays. Heavy checks take turns there too.

## Step 7: slices go

- A helper is a small job without an area: a fresh session, a borrowed copy, no notes. `project_start_slice` and `project_archive_slice` go, and so does `max_slices`.
- Effort leads go, with their role prompt and the TUI's `:effort chat` (ADR 0038).
- Slices that still run at the update finish as they are, in their own worktrees. No new ones start.
- `config/roles/area.md` replaces `slice.md`; `coordinator.md`, `scripts/bootstrap.sh`, `GLOSSARY.md`, `AGENTS.md`, `docs/architecture.md` and ADR 0038's status follow.
- Dovetail's own areas start from the pages in [`docs/areas/`](../areas/): Core, Platform, Screens.

## Taken as recommended

The go on this plan also approves these, unless the user says otherwise:

| Open until now | Taken |
|---|---|
| How much runs at once | The table in step 6 |
| Which checks an area runs | Light ones whenever it likes, the full type check once per job. All tests once before landing, by the pull request where there is one |
| A build that waits for the user | It keeps its place. Others use only what is free |
| Efforts (left open in ADR 0038) | They stay, as builds |
| The size when the coordinator is unsure | Medium |
| Small work and "good" | It finishes by itself once landed, and stays listed under Finished |
| Too much to try | New builds wait, with "start anyway" |
| Idea pages not sent on | No agent reads them |
| Where "try" comes | Settled: it follows the project's landing method |
| Names of the stages | ideate, shape, build, review, land, try |
| The TUI | Shows areas in its worker list and gets nothing else. The go, "To try" and ideate are in the window only |
| Order | Before the GUI's step 5 |

## Compared with other workflows

Looked at on 2026-12-30. **Read** means the project's own repo or docs; **summary** means search results only, because the site could not be opened.

| Workflow | Same | Different | Seen |
|---|---|---|---|
| [Claude Projects](https://code.claude.com/docs/en/claude-projects) | One coordinator, workers, shared memory | No enforced stages, no go, no "to try". Mostly in the cloud. Suggests a fresh thread for new work | Read, in part |
| [Symphony](https://github.com/openai/symphony) | States and prompt in a file the user owns | A person approves before landing. Rejected work starts over on a fresh branch | Read |
| [Superpowers](https://github.com/obra/superpowers) | Questions, an approved plan, a fresh reviewer, the same worker fixes | A fresh worker per task, and a review of the whole branch at the end | Read |
| [Compound Engineering](https://github.com/EveryInc/compound-engineering-plugin) | Ideate, plan, build, review, write down what was learned | Ideation reads the repo first | Read |
| [OpenSpec](https://github.com/Fission-AI/OpenSpec) | Light, with a plan reviewed before code | No coordinator. Exploring starts from the code | Read |
| [Cognition](https://cognition.com/blog/multi-agents-working) | A reviewer that shares no context with the builder | One writer at a time | Summary |

- **What it changed:** a chat per build, the review of the whole, and where "try" stands.
- **Where Dovetail stands alone:** ideas away from the code, and areas as stored records. The first is how the user already works. The second has the least evidence.
- No study was found that tests a whole workflow like this one.

## What is tested

- Two areas never hold the same copy, also after a crash.
- A copy with uncommitted or unsaved work is never handed on.
- A job goes on with its branch in a different copy, and the chat resumes there.
- A new build starts an area's chat fresh; a second job in the same build does not.
- "Try" takes its place from the landing method, and a place set by hand wins.
- With "try" before landing, nothing reaches the default branch without "good".
- "Change this" adds one job and one review, and never a second review of the whole.
- A "try" command never touches the user's real data in Dovetail's own recipe, and its copy comes back when it ends or crashes.
- Notes survive a restart and a fresh chat, and a job cannot end without them.
- The seventh area is refused; a merge keeps both areas' notes.
- No job of a build starts without its go, no stage is skipped, and work under way keeps the stages it started with.
- A reviewer cannot change files. Work sent back twice stops.
- A pipeline file with a mistake leaves the last good one in use.
- An existing `state.db` with running slices opens after each migration.

All with the fake driver. One check with real Claude Code sessions on a scratch repo needs the user's yes, because it costs money.

## Risks

- **An older `dovetail` cannot open the data after step 1.** Copy `~/.local/share/dovetail` before installing. Installing needs the user's yes.
- **Reused copies carry leftovers.** Ignored files from one job stay for the next. That is the point for build output, and a trap for generated files.
- **Resuming in another folder** is used for moved repos today, not between every job. It is the first thing step 1 tries, as a small spike.
- **Two places change the window.** The coordinator on the home computer leads the GUI and also works on `main`. Steps 2 to 5 touch the same files, so only one of the two works on the window at a time.
- **Areas may not pay off.** The evidence is one day and two areas. The usage record counts second jobs per area and fresh starts; if second jobs stay rare, ADR 0038 was wrong.
- **Landing early cannot be prevented**, because an area has a shell. Dovetail notices a push before the review and reports it.
- **The pipeline tool could become the project.** A new key in the file needs a prompt that has already failed to do the same on real work.
- **It is a big build.** It can stop after step 2, 4 or 6 and still be useful.
- **The 16 GB numbers are a guess** until the work computer's checks are measured.
