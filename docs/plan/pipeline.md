# A pipeline you can edit

**Status: taken up again on 2026-12-30, together with areas, in [one plan](areas-and-pipeline.md), which waits for the user's go.** That plan has the milestones and the answers to the questions below, and wins where the two differ. This page keeps the reasons, the idea page and the form of the file. It was parked earlier the same day.

**Goal:** the way work moves from idea to "I use it" is a short file the user owns. It fits small, medium and large work, and Dovetail makes sure no step is skipped.

## Keywords

| Word | Meaning |
|---|---|
| Stage | One step of the work, such as "review". It has one worker, a prompt and a result |
| Pipeline | A list of stages, in order. There is one for each size of work |
| Go | The user's yes. Some stages cannot end without it |
| Handoff | The page one stage leaves for the next |
| Worker | The session that writes the code ("slice" in the code today) |

## In short

- **Three sizes:** small, medium and large, each with its own list of stages.
- **Two new stages:** *ideate* at the front, away from the code, and *try* at the end, so finished work that waits for the user is visible.
- **Review moves before landing.**
- **The user edits the shape and the prompts.** Dovetail enforces the order and the gos.
- **It stays a plain list.** Anything clever goes in a prompt.

## Why

From the user, 2026-12-30:

- The present flow is "perfect for long stages of work", but medium and small work need something too.
- "Ideation seems to work better when it's done outside of the repo." They already keep a separate session for it while the builders work, and end it with a design spec or a handoff.
- The main reason for Dovetail is "a custom pipeline tailored to my workflow", one they "can edit freely".

From the repo:

| Seen | Where |
|---|---|
| Nothing tracks finished work that the user has not tried. Several finished pieces wait for that, and the installed build is behind `main` | [GUI plan](gui-first-version.md), [queue](queue.md) |
| Review happens after landing. On 2026-12-30, two of the five commits on `main` fixed review findings in work that was already there | `83c8a3e`, `3971f15` |
| The core knows neither the user's go on a plan nor whether a reviewer looked. A worker's own `done` report can move its task to "review" | `agents/report.rs`, [ADR 0024](../adr/0024-automatic-task-status.md) |
| Prompts can be edited, but roles, stages and which role gets a shipped skill are fixed in code. Role prompts are shared by all projects | `Role` in `dovetail-tools`, `settings/builtin_skills.rs` |
| Structure that asks for upkeep goes unused: 76 of 83 tasks stayed in "Unsorted" | [area sessions](../research/area-sessions.md) |

## The three sizes

| | Small | Medium | Large |
|---|---|---|---|
| **Example** | A wrong label, a small bug | One feature, a bug with an unclear cause | The GUI's first version |
| **Stages** | build, land, try | shape, build, review, land, try | ideate, shape, build, review, land, try |
| **Before building** | Nothing: the request is the go | A plan of a few lines, then the go | An idea page, questions, a one-page plan, then the go |
| **Who builds** | One worker | One worker | Several workers, led by the coordinator |
| **Checks** | Those for what changed | All, then a fresh reviewer | The same for each piece |

- **Uncertainty decides the size, not lines of code.** Nothing to decide: small. One worker can hold it all: medium. Several workers, or several rounds of decisions: large.
- **Start with the smallest that fits.** The coordinator names the size in one line, and the user can change it.
- **Work that grows moves up.** The worker stops and says why. The work then goes to the first stage of the larger size that it has not been through.
- **Any size can start from an idea page.**

## The stages

| Stage | Who | Sees | Leaves behind | Ends when |
|---|---|---|---|---|
| **Ideate** | The user and one chat | The project's notes, not its repos | An idea page | The user sends it on |
| **Shape** | The coordinator | The idea page, notes, repos | A plan: size, pieces, what "done" means | The user gives their go |
| **Build** | A worker | The plan, its own worktree | Commits on its branch | The worker says it is ready |
| **Review** | A fresh reviewer | The plan and the commits, not the worker's opinion of them | Findings | It passes, or goes back to build |
| **Land** | The same worker | Its branch | The work on the default branch, or a pull request | It has landed |
| **Try** | The user | One line: what to open and what to look for | "Good", or what to change | The user says "good" |

The user works at both ends and the agents work in the middle. While builders run, the user can ideate, and try finished work in one sitting.

### Ideate

- **Away from the code on purpose.** This repo tells every agent that decisions are locked and that speculative features are out. That is right for a builder and wrong for ideas. Existing code also pulls ideas towards small changes to it.
- **It knows the product, not the code**, from a page in the notes on what the product does today.
- **It never starts work.** It only writes idea pages, so exploring is free.

### The idea page

Written away from the code, a spec mixes what the user wants with guesses about how to build it. So each point is marked:

| Mark | Meaning | What *shape* does with it |
|---|---|---|
| **Decided** | The user said so | Keeps it. If the code makes it hard, asks |
| **Suggested** | The chat's idea | May change it, and says so |
| **Unknown** | Nobody has settled it | Looks it up, or asks if only the user can answer |

It also says why the user wants it, gives one example of using it, and lists what was ruled out and what is out of scope. It names no files and designs no code.

### Try

- Each finished piece is one line in a "To try" list: what to open, and what to look for. "Not installed yet" is said there too.
- "Good" finishes the task. "Change this" sends it back to build with the user's words.
- **When too much waits, new work waits as well.** Past a limit, Dovetail holds new medium and large builds, and says so. Small work and fixes still go through.

## The file

`~/.config/dovetail/pipeline.toml` is the default for every project. `~/.config/dovetail/projects/<id>.pipeline.toml` replaces any part of it, by name, for one project. The keys below are a proposal.

```toml
to_try_limit = 5

[pipeline]
small  = ["build", "land", "try"]
medium = ["shape", "build", "review", "land", "try"]
large  = ["ideate", "shape", "build", "review", "land", "try"]

[stage.ideate]
who    = "chat"
prompt = "ideate.md"
sees   = ["notes"]
needs  = "my go"

[stage.shape]
who    = "coordinator"
prompt = "shape.md"
sees   = ["notes", "repos"]
needs  = "my go"

[stage.build]
who    = "worker"
prompt = "build.md"

[stage.review]
who    = "reviewer"
prompt = "review.md"

[stage.land]
who    = "worker"
prompt = "land-on-main.md"

[stage.try]
who    = "me"
```

Prompts are in `~/.config/dovetail/stages/`.

| The user can change | Dovetail always does |
|---|---|
| The stages, their names and their order | Runs them in order and never skips one |
| Each prompt, and what a stage sees | Holds a stage with `needs = "my go"` until the user answers |
| Who does a stage, from the five in `who` | Sessions, worktrees, memory limits and the queue |
| Their own sizes, such as `docs = ["build", "land"]` | Records who passed each stage, when, and at which commit |

- **An edit applies to new work.** Work under way keeps the pipeline it started with.
- **A mistake in the file** is shown with its line, and the last good version stays in use.
- **Only the user changes it.** An agent can propose a change, which the user approves as they do for `config.toml` today.

### What stays out of the file

No conditions, branches, loops or counters. The only way back is "send it back", to the stage that built it.

The risk is that the pipeline tool becomes the project. "Skip the review if only docs changed" sounds small, but it is the first line of a programming language that the user would then have to debug. A sentence in `review.md` does the same job: "If only docs changed, just check the wording."

**The test for adding a key: a prompt has already failed to do this on real work.**

## Where the pages go

In the project's folder, which already exists ([ADR 0031](../adr/0031-project-working-directory.md)):

```
<project folder>/
├── your notes
├── repos (optional, here or elsewhere)
└── .dovetail/
    ├── research/            today
    ├── ideas/<name>.md      idea pages
    └── work/<task>/         plan.md, review.md
```

They are plain files, so the user can read and edit them between stages. A project without a folder of its own uses Dovetail's internal one, as research does today.

## How it could be built

- **`settings/pipeline.rs`** in `dovetail-core` reads and checks the file, like `recipe.rs`.
- **Storage:** a migration gives a task its size, its copy of the pipeline and its current stage, and adds a table of passed stages.
- **One new tool, `pipeline_finish_stage`**, with the result (`pass` or `back`), a line of why, and the page. Only the agent doing the stage may call it.
- **A go** is an item in Needs you, like `tasks_propose_done` today. `project_start_slice` is refused while the task's go is missing.
- **The reviewer** becomes a session that Dovetail starts, no longer a subagent of the coordinator. That is how Dovetail knows that it ran.
- **Ideate** is a new kind of session, close to a side chat. It gets no repos and may write only in `.dovetail/ideas/`.
- **The existing skills become stage prompts**: `plan-with-me` is shape, `review-before-done` is review, and the two landing skills are land.
- **Task status** follows from the stage: every stage up to land is "in progress", and try is "review".

## Steps

Each step is useful alone, so it can stop after any of them.

| Step | What the user gets | Size |
|---|---|---|
| **0. Prompts only** | The three sizes, the marked idea page, and review before landing, written into today's prompts and skills. Nothing enforces them | Small |
| **1. To try** | The list, with "good" and "change this". Today's flow stays as it is | Medium |
| **2. The file** | Stages, sizes and gos, enforced | Large |
| **3. Ideate** | The ideas chat, with "send to coordinator" | Medium |
| **4. Warm workers** | The build stage may reuse a worker that knows the code. This is what is left of [areas](../adr/0038-areas.md) | Decide after step 2 |

Step 0 shows whether the sizes are right before any code depends on them.

## What this changes

| Decision | Today | Would become |
|---|---|---|
| [ADR 0024](../adr/0024-automatic-task-status.md) | Status follows reports and pull requests, and a merged pull request means done | Status follows the stage. Merged means landed, and "good" means done |
| [ADR 0038](../adr/0038-areas.md) | Areas come next, with the backend rework | The pipeline comes first. Areas shrink to step 4 or are dropped |
| [ADR 0011](../adr/0011-side-chats.md) | Side chats cannot write | Unchanged. Ideate is a kind of its own |
| Decision 8c, role prompts | One prompt per role, for all projects | The role prompt stays short, and the stage's prompt is added to it |
| [Dovetail's own skills](dovetail-skills.md) | Working steps are skills | They become stage prompts |
| [GUI plan](gui-first-version.md) | "Finished" lists finished tasks | It also needs a place for "To try" and for the stage of each piece |

Efforts are not touched. A large piece of work may turn out to be what an effort was meant to be, and that can be decided later.

## Risks

- **Ideate may see the code anyway.** When the project's folder contains the repo, or is the repo, a session started there can read it, and Claude Code loads the `CLAUDE.md` files from the folders above it. Ideate then needs another starting folder with only the notes opened to it. This needs a spike first.
- **Landing cannot be fully locked.** A worker with a shell can push early. Dovetail can tell it to wait, notice an early push and report it, but not prevent every one.
- **Small work could still feel heavy**, because it still needs a worktree and a worker. If it does, the answer is a worker that stays open for small fixes (step 4), not fewer checks elsewhere.
- **Another layer beside efforts, tasks and research.** If step 2 replaces nothing, it adds upkeep like the parts that went unused.
- **It competes with the GUI** for the same time.

## Questions for the user

| # | Question | Recommended |
|---|---|---|
| 1 | When does this get built: before, during or after the rest of the GUI's first version? | Step 0 now, the rest after GUI step 3 |
| 2 | Is medium the default when the coordinator is unsure? | Yes |
| 3 | Does the limit on "To try" hold new work, or only warn? | Hold it, with a way to start anyway |
| 4 | Does small work need "good" from you, or does it finish by itself once landed? | It finishes by itself, and stays listed for a while |
| 5 | May agents read idea pages that you have not sent on? | No, so half-formed ideas do not turn into work |
| 6 | Are the names right: ideate, shape, build, review, land, try? | Yours to choose |

If question 4 is answered as recommended, `small` loses its `try` stage in the file above.
