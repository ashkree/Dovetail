# Areas and the pipeline, in one build

**Status: all six milestones are built (the user: "Start milestone 1", which also took the choices under [Taken as recommended](#taken-as-recommended), then "Start milestone 2", then "go with ml 3", then "Start milestone 4", then "Go for it", then "Start milestone 6").** Written 2026-12-30. The user: "I want this feature built already" (areas), then "i just recalled the pipeline work. Lets go back to that might as well bring it on in one go".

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

## Milestones

The user, 2026-12-30: "I want it to be somewhat usable after each milestone so core features first then everything around it". So each milestone goes through the core and the window, ends with something the user does for real, and is a place to stop. Slices keep working until the last one.

| Milestone | What the user can do after it | Still as today |
|---|---|---|
| **1. An area does a job** | Ask for something in the chat. An area builds it, a fresh reviewer checks it, it lands, and the window shows it happening. The next job finds the area's notes | The plan and the go are in the chat. One job at a time |
| **2. Your go and your good** | Press Go on a plan. Find finished work under "To try", open it with one press, say "good" or "change this" | One job at a time |
| **3. Several at once** | Run large builds with several areas, and approve the next build while one runs | The stages are fixed |
| **4. Make it yours** | Change the sizes and stages in a file, for all projects or one | Ideas are worked out in an ordinary chat |
| **5. Ideas** | Think in a chat that does not see the code, and send the page to the coordinator | Slices still exist |
| **6. Tidy up** | Nothing new to learn: helpers replace slices, and heavy checks take turns | |

- **Milestones 1 and 2 are the core**: the whole path of a medium build, from asking to "good". 3 makes it wide, 4 and 5 make it the user's own, 6 removes what it replaced.
- **A milestone is done** when `scripts/check.sh` passes, a fresh reviewer has checked it against this page, and the user has used it on real work. The next one starts after that, and may change because of it.

## Milestone 1: an area does a job

**In it:** areas with notes, one shared code copy, the stages build, review and land, and the area in the window.

**Not in it:** Go on the page, "To try", several jobs at once. Work with no open choices is small (build, land); everything else goes through review. The coordinator still agrees plans in the chat with `plan-with-me`.

**Settled while building:** an area's or reviewer's session cannot be taken over in a native terminal, since Dovetail starts and ends it as the job goes on. An area with an open job takes no other area's notes. A job whose branch name is taken gets the next free one.

**First, ADR 0040** records the pipeline. It changes ADR 0024 (status follows the stage), ADR 0038 (review before landing, a chat per build in place of point 9, efforts as builds, the queue) and Decision 8c (a stage's prompt is added to the role's). The go on this plan approves it.

**Storage.** One migration, `state/0028_areas.sql` (the number is taken when it lands):

- `areas`: `id`, `name` (unique among open ones), `paths` (JSON, each with its repo), `notes`, `colour` (0 to 5), `created_ms`, `last_on_ms`, `closed_ms`.
- `jobs`: `id`, `area_id`, `task_id`, `repo_id`, `brief`, `model`, `effort`, `state` (`queued`, `running`, `waiting`, `done`, `dropped`), `stages` (the list it started with), `stage`, `branch`, `base`, `pending` (what the next session still has to be told), `summary`, times.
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
| `areas_start_job` | Area, task, brief, size, repo, model and effort. Queued while another job runs |
| `areas_decide_job` | Answers a job that stopped: go on with a message, or give it up |

**One tool for the area and the reviewer:** `coordination_finish_stage`, with `pass`, `back` or `blocked`, a line of why, and the page the stage leaves. Only the session doing the stage may call it. An area ends its last stage with its new notes, which are required and limited to one page (6,000 characters).

**A job, from start to end** (`dovetail-core/src/agents/area/`):

1. It waits for the code copy.
2. The copy is prepared, on a blocking task: a new branch `dovetail/<area>-<job>` from the up-to-date default branch, links, the recipe's setup.
3. The session starts in the copy, with the area's notes and paths. The first message is the brief.
4. The area builds, commits to its branch and finishes the stage.
5. The core switches the area off and starts the reviewer in the same copy, with the plan and the commits, not the area's opinion of them. On `back`, the area goes on in its own chat with the findings.
6. The area lands the work with its landing skill and writes its notes.
7. The core checks that the copy is clean and its commits are saved, stores the notes, stops the session, frees the copy and tells the coordinator.

**The code copy** (`dovetail-core/src/code/copies.rs`, on top of `worktree.rs`) is `<repo>/.worktrees/copy-1`, one per repo, and stays between jobs with its build output. Nothing is taken from a copy with uncommitted work, and Dovetail never commits for an area. A job that waits for the user keeps the copy; milestone 3 changes that. In a folder without git, one area writes at a time.

**An area's chat lasts for one build.** Later jobs and fixes in the same build go on in it; the next build starts a fresh one with the area's notes. So notes are what an area is made of, and the chat only saves rereading within a build. Until milestone 2 brings builds, that means one job and its fixes. If a chat is too full for another job, the area starts fresh between jobs, never during one.

**Stage prompts are files from the start**, in `~/.config/dovetail/stages/`: `build.md`, `review.md`, `land.md`. `land.md` uses the landing skill the recipe picks. The user can edit them. `scripts/bootstrap.sh` installs them without overwriting edits.

**In the window:**

- `view/side.rs`: an area with something to do gets a line with its job and stage; the rest are "2 more, off", which opens the full list.
- `view/worker.rs` becomes the page of an area too: work, chat, changes, and notes, which the user can read and edit.
- `tone()` takes the area's stored colour instead of counting workers.
- `Act` gets: open an area, edit its notes, stop its job, close it. All direct, none through the AI.
- **The TUI** lists areas where it lists slices, with nothing new to press.

**Memory:** a running area counts as one of `max_slices`, so nothing more runs at once than today.

**After a crash or restart**, a running job is shown as stopped, with its branch and copy kept, and goes on at the next message, as slices do.

**Reused:** `worktree::create` before launch (the way `agy` slices start today), the slice queue's restart handling, `coordination_report`.

**Dovetail's own areas** start from the pages in [`docs/areas/`](../areas/): Core, Platform, Screens.

## Milestone 2: your go and your good

**A build is an effort**, with new columns: `size`, `plan` (one page), `stages`, `stage` and `position`. Its jobs are the jobs of its tasks.

**The go:**

- `efforts_propose_plan` puts the plan on the page with **Go** and "Change something". Go is a direct action.
- `areas_start_job` is refused while the task's build has no go. A task in no build is small.
- The coordinator names the size in one line, and the user can change it. Work that grows stops, says why, and moves up a size.
- `plan-with-me` becomes the stage prompt `shape.md`.

**To try:**

- A finished build goes to "To try", before or after landing as [the project lands its work](#how-they-fit). Its line in the sidebar says what to open, what to look for, and "not installed yet" where that is so.
- **"Good"** finishes the build and its tasks. **"Change this"** starts one job with the user's words, in the area that did the work, and the build comes back here after its review.
- **"Try it"** runs the recipe's `try` command (`try = "..."`, also per repo) in the code copy, with `{worktree}` and the recipe's `[env]` as setup commands have today. It is next to `preview`, which serves a web page. If the copy is in use, it says which job it waits for.
- For Dovetail, `scripts/dev.sh` already runs the TUI on scratch data. The window needs the same.
- At `to_try_limit` (5), new medium and large builds wait, with "start anyway". Small work goes through.
- A merged pull request means landed. "Good" means done, or, where try comes first, that the build may land.

**Settled while building:**

- A build is a row of its own (`builds`), not columns of its effort, so an effort can have one build after the other. `position` and a list of stages wait for milestones 3 and 4; until then a build has one job at a time and keeps only whether it is tried first.
- `shape.md` stands at the end of the coordinator's role prompt, because the coordinator plans in its own chat.
- The go tells the coordinator, who starts the job without a second yes.
- The limit is a word of caution on the plan's page, and its button then says "Start anyway". The core refuses nothing because of it.
- "Good" on work that waits to be merged means "it is merged", for pull requests Dovetail cannot see.
- The effort closes with its build when it has no open task and every criterion is met.
- Work that stays on its branch, because the project names no landing skill, is tried first too. "Good" on it then ends the build where it is.
- What a job that was given up committed never lands: the next job goes on from the work the user tried, on a branch of its own if need be, and the old branch stays.
- An effort does not close, and its task is not finished or moved by hand, while its build has work in it. Archiving the task gives the build up. A build with a go and no work in it ends when the user finishes the task, or is planned again.
- Only the coordinator proposes plans.

## Milestone 3: several at once

**First, a spike**: does a chat resume in another folder every time (`carry::carry_session`)? Only here can an area move to another copy in the middle of a build. Moved repos use it today, not every job. The part with real sessions needs the user's yes, because it costs a little.

**Large builds:** several jobs, in one or more areas. Jobs that wait for each other follow the tasks' order. When the last one has landed, the core starts a reviewer for the whole build. Where try comes before landing, the jobs land on the build's own branch, and the build lands as one pull request.

**The queue:**

- When a build finishes, the core tells the coordinator which one is next. An area the next build needs stays on.
- `J` and `K` change the order. An urgent fix goes next and never cuts into a job. This takes the place of [`queue.md`](queue.md), kept by hand today.

**More than one code copy:** `copy-1` and `copy-2`. `code_copies` limits how many are in use at once in a project; a project with several repos has its own folders in each.

- **A waiting area gives its copy back only when another job needs it.** The area is told to commit to its branch first.
- When the answer comes, the job waits for a copy, maybe another one, and goes on with its branch and its chat.

**Limits come here, because this is when a PC can fill up.** New settings in `config.toml`, with the values from [checks and limits](../research/checks-and-limits.md):

| Setting | 32 GB | 16 GB |
|---|---|---|
| `max_builds` | 2 | 1 |
| `max_areas_on` | 3 | 2 |
| `code_copies` | 2 | 1 |
| `[memory] total_gb` | 20 | 9 |

- **Without a setting**, the column is chosen by the machine's memory: under 24 GB gets the smaller one.
- **The memory limit** is one systemd slice around every session (`--slice=` in `SystemdScope`). On a Mac there is none; the limit per session stays.

**Settled while building:**

- The spike passed: a chat resumes in another copy every time ([result](../spikes/claude-copy-resume.md)).
- A plan has at most 12 jobs, one for each task, all in one repo. Work in two repos is two builds.
- A large build cannot be made small.
- The branch is `dovetail/build-<id>-<name>`. A job lands there by a rebase and a push inside the repo, and Dovetail checks that its commits are there before the stage ends.
- What the review of the whole finds is one job, in the area that worked last. That review can be continued but not given up; archiving the tasks gives the build up.
- Archiving one task of a large build takes its job out; the rest goes on.
- "An area the next build needs stays on" needed nothing: a new build starts a fresh chat anyway, so an area that is on has nothing to keep.
- "An urgent fix" is small work without a plan. It starts as soon as there is room, before any build.
- A build counts for `max_builds` while a job of it is under way. A job that waits for an answer counts too, and so does its area.
- An area that cannot save its work keeps its copy, and the coordinator is told.
- A copy that holds left-over work of a job that was given up is passed by while another may be used.
- When the job that fixes what the review of the whole found is given up, "To try" says what is not fixed.
- "To try" lists what every job of a large build says to try, the newest first.
- Areas still take places from `max_slices`, until slices go in milestone 6.

## Milestone 4: make it yours

**The file** is `~/.config/dovetail/pipeline.toml`, with `projects/<id>.pipeline.toml` for one project, read by `settings/pipeline.rs`. Its form is in [the draft](pipeline.md#the-file), and what stays out of it: no conditions, branches or loops.

- It holds the sizes and their stages, and stages of the user's own, each with a prompt file. Until now these lists are fixed in the code, so this milestone only has to read them from a file.
- An edit applies to new work. A mistake is shown with its line, and the last good version stays in use. An agent can only propose a change.

**Settled while building:**

- The keys are the sizes under `[pipeline]`, and `who` and `prompt` under `[stage.<name>]`. `sees` and `needs` from the draft are left out: no prompt has failed at that yet. The go stays with `shape`, and `to_try_limit` in `config.toml`.
- A stage of the user's own is done by `worker` (the area, in its chat) or `reviewer` (a fresh session). Who does Dovetail's own stages is fixed; their prompt can be another file.
- Every size has `build`, and its last job stage is `land`, because an area writes its notes there. `review`, `shape` and `try` can be dropped. `try` needs `shape`, since only planned work is listed to try. `large` needs both: its jobs are planned and tried together.
- `try` in the file for every project follows the landing method. Only a project's own file places it by hand.
- Several jobs are always `large`; sizes of the user's own are for one job. The whole is reviewed when `large` has `review`.
- A build keeps the stages it was planned with, from the moment the plan is shown. Prompts are read when a stage starts, so an edited prompt reaches work under way.
- Work that a review sends back goes to `build`, and then through every stage after it again.
- A missing prompt file is a mistake in the file. One that is deleted later stops the job at that stage; it is not passed by.
- The last good text of each file is kept in the data folder, so the stages hold over a restart too. A mistake in one of the two files does not stop an edit of the other.
- `try` after `land` where a pull request lands the work: it comes to try once merged. `large` cannot have it there, because its jobs need each other's work; the plan is refused with that reason.
- An agent proposes with `config_propose`, which can bring the prompt file along. How a stage ends is added by Dovetail, so a prompt need not say it.

## Milestone 5: ideas

- A new kind of session, `AgentKind::Ideate`: it sees the project's notes and not its repos, and writes only in `.dovetail/ideas/`.
- **It starts in Dovetail's data folder**, with the notes opened by permission rules and the code denied. It has no shell and no subagents ([spike](../spikes/ideate-folder.md)).
- Its notes are the project folder without its repos. When the project folder is a repo, they are its `.dovetail/`.
- "Send to coordinator" is a direct action. No other agent reads an idea page before that.
- The page marks each point decided, suggested or unknown ([the draft](pipeline.md#the-idea-page)).

**How it is built:**

| Part | Where |
|---|---|
| The kind, and an idea with its name, page and whether it was sent | `AgentKind::Ideate` and `idea.rs` in `dovetail-api`; a migration for the ideas |
| Start, send, close | `agents/ideas/` in the core, with its rules for the notes and the code in `rules.rs` |
| The launch rules above, `Role::Ideate`, only the tool to ask the user | `sessions/launch/`, `dovetail-tools` |
| What it is told | `config/stages/ideate.md`, which the user can edit like the other stages |
| What the coordinator does with a page | `config/stages/shape.md`: decided stays, suggested may change, unknown is looked up or asked |
| Read pages only once sent | The coordinator's prompt and message. Its session can open any file of the project, so this rests on the prompt |
| The window | A list of ideas, the chat, the page beside it, "Send to coordinator" |

**The user's answers (2026-12-31):**

- **The window:** a list called Ideas in the sidebar. Opening one puts its chat in the middle, where the coordinator's chat is, and its page on the right. An idea is started from the finder, by typing what it is about.
- **After sending** an idea stays, marked as sent. The user can go on and send the changed page again. They close it themselves, and the page file is always kept.
- **What the product does** is one page without code, `.dovetail/product.md`. The coordinator writes it when the first idea starts, and updates it when work lands.

**Settled while building:**

- The page's file is named after the first words of the idea. A name is never used twice, so a new idea cannot write over an old page.
- Dovetail compares the page with what was sent, so "Changed since you sent it" is a fact and not a guess.
- A project without a folder of its own keeps its ideas and the product page in Dovetail's folder for the project.
- An idea's chat never moves to a terminal and has no other permission mode: a yes there would open the code to it. Its model can be changed.
- What is in the project's folder outside its repos counts as notes, and is open to read.
- The lock on the code is a set of permission rules, made anew at each start of the chat. A file that is added to the top of a repo afterwards is closed by `dontAsk` alone until then.
- `ideate` in the pipeline file takes another `prompt`, and is refused in a size: any size can start from an idea.
- Merging two projects closes the ideas of the one that goes. Pages in a folder that goes with it are copied to the other project's notes first, over nothing.
- When the project's folder or repos change, an idea's session ends after its turn, and starts again with new rules.
- Its chat can ask the user and say what it is doing, and nothing else: it cannot log a decision.
- The coordinator is reminded of the product page only once there is one, and is asked for it at the first idea.

## Milestone 6: tidy up

- A helper is a small job without an area: a fresh session, a borrowed copy, no notes. `project_start_slice` and `project_archive_slice` go, and so does `max_slices`.
- Effort leads go, with their role prompt and the TUI's `:effort chat` (ADR 0038).
- Slices that still run at the update finish as they are, in their own worktrees. No new ones start.
- **Heavy checks take turns:** the recipe lists them, `[checks] heavy = ["npm run typecheck"]`. An area runs them as `dovetail heavy -- <command>`, which waits for its turn on the machine and may use `[memory] heavy_gb` (12, or 8 on 16 GB). This rests on the prompt: a heavy check run without it is still held by the memory limit.
- The role prompts, `GLOSSARY.md`, `AGENTS.md` and `docs/architecture.md` are kept in step in every milestone. Here `slice.md` goes, and ADR 0038 becomes built.

**Settled while building:**

- A helper is an `areas` row with `helper = 1` that lasts for one job. It is called "Helper 1", the lowest number that is free, counts toward `max_areas_on` and not toward the six areas, and closes once its job is over and its copy is handed back.
- It starts with `areas_start_job` without `area`, with "Start a worker" in the window, and with `:spawn` or `<leader>sn` in the TUI. Work without a task gets one. What the user starts is small: built and landed, not reviewed. It runs on `default_model` from `config.toml`, otherwise `sonnet`. A task that has an open job gets no second one this way.
- A helper may run on `agy`, if a model is named. An area cannot, and a helper's reviewer is always on Claude Code.
- `slice.md` became `helper.md`. An installed `slice.md` stays for the slices that still run.
- Slices that waited in the queue at the update become helpers when the project opens, and the coordinator is told. An old slice at work takes one of the `max_areas_on` places; an idle one does not. `tasks_archive` or the user closes it.
- Effort leads that were open are closed by migration 0033, with what they still asked. The kind stays for old usage records.
- `max_slices` in a `config.toml` is named once as doing nothing. "Workers at once" in the window's settings is `max_areas_on`.
- There is one turn for heavy checks on the machine, across projects. The command keeps it when `dovetail heavy` itself is killed. When a session ends, Dovetail ends its heavy checks too, also one that waits, so none goes on in a copy that is another's by then. On a Mac they run to their end. `heavy_gb` holds for the check, apart from its session's limit; on a Mac there is no limit. A change of it reaches new sessions only.
- An area or a helper can show a web preview, as slices could, until its copy is handed back.
- A helper also works in a project folder without git: in the folder itself, one at a time.

## Taken as recommended

The go on this plan also approves these, unless the user says otherwise:

| Open until now | Taken |
|---|---|
| How much runs at once | The table in milestone 3 |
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

- **An older `dovetail` cannot open the data after milestone 1,** and again after 2. Copy `~/.local/share/dovetail` before installing. Installing needs the user's yes.
- **Reused copies carry leftovers.** Ignored files from one job stay for the next. That is the point for build output, and a trap for generated files.
- **Resuming in another folder** is used for moved repos today, not between every job. It is the first thing milestone 3 tries, as a small spike.
- **Two places change the window.** The coordinator on the home computer leads the GUI and also works on `main`. Every milestone but the last touches the same files, so only one of the two works on the window at a time.
- **Areas may not pay off.** The evidence is one day and two areas. The usage record counts second jobs per area and fresh starts; if second jobs stay rare, ADR 0038 was wrong.
- **Landing early cannot be prevented**, because an area has a shell. Dovetail notices a push before the review and reports it.
- **The pipeline tool could become the project.** A new key in the file needs a prompt that has already failed to do the same on real work.
- **It is a big build.** It can stop after any milestone and still be useful.
- **The 16 GB numbers are a guess** until the work computer's checks are measured.
