# Work belongs to areas, and an area outlives its jobs

**Status: Accepted and built, with the pipeline ([ADR 0040](0040-pipeline.md), which changes parts of it).** Grilled with the user and approved by them on 2026-12-25. Grill record: `docs/plan/area-system.md`. Evidence: `docs/research/area-sessions.md`.

Replaces:
- the **slice** as the standing worker (`docs/design-v2.md`, ADR 0004): one worker, one job, then archived;
- **effort leads** (ADR 0035 §3);
- **one worktree per worker** (Decision 12, ADR 0034). The place, `<repo>/.worktrees/`, stays.

Why: a slice takes what it learned with it when its job ends. In Dovetail's own records, 64 slices never got a second job, and 8 tasks needed 22 slices that each started cold. The user works the other way round: one coordinator, and a session per part of the program that gets every later job there.

## Example

The user wants to filter chats by tag. After the grill the coordinator writes a plan with two areas:

| # | Area | Job |
|---|---|---|
| 1 | Core (used before, has notes) | Save the tag of each message |
| 2 | Screens (new) | Build the filter and its shortcut |
| 3 | Core again | Make search find tags |

The user says go. Core switches on, does job 1, writes its notes and switches off. Screens does job 2 and stops for one question: which key? Core does job 3 in the meantime. A fresh reviewer checks the work against the plan, and the coordinator says it is done.

## Decision

1. **An area is a stored record**: a name, the paths it looks after, and one short page of notes. Its chat can be replaced. The same area comes back for later work.
2. **The coordinator chooses the areas** to fit the work. It reuses one that fits before it makes a new one, starts with few and large ones, and merges or splits them when there is a reason. It tells the user; it does not ask. A project has at most six areas, counting those that are off (added with the user, 2026-12-28); before a seventh, the coordinator merges two or closes one. How many are on at once is a separate limit, set per machine.
3. **Looking after code is not a lock.** An area is the default worker for its paths. A job that touches two areas is done by one of them, and the other is told what changed. A job is split only when both halves are large and the plan says how they connect.
4. **One go.** Grill, then a one-page plan (goal, areas, jobs in order, what will need the user), then the user's go. The coordinator runs it to the end.
5. **What reaches the user:** anything they would see, press or read; a change to the plan or work outside it; anything hard to undo, costly or risky. The coordinator settles the rest and lists what it settled when the work is done. A problem that no area owns is the coordinator's.
6. **Off unless it has a job.** An area that is off is its notes and its saved chat: a few megabytes and no memory.
7. **Shared code copies.** Working copies belong to the project, not to an area. There are one or two, set per machine. An area borrows one for a job and hands it back with the work landed, or saved on its branch if it has to wait. With one copy, areas that write code take turns.
8. **Notes are kept by Dovetail and rewritten after each job**: what the area looks after, what is unfinished, traps, and decisions that bind it. One page, readable by the user. Claude Code deletes saved chats after 30 days by default, so the chat is never the only memory.
9. **A chat starts fresh between jobs, never during one**, when it is too full or has been off too long. The exact limits are tuned in use.
10. **A fresh reviewer checks the work against the plan** before the coordinator calls it done.
11. **What the user sees:** the coordinator's chat, and one line for each area that has something to do: its job, or what it waits for. Areas that are off are one line together ("2 more, off") that opens the full list. An area's chat is one step away. The plan opens in the coordinator's chat, with Go right there.

## Left open

- **Efforts.** The user is not sure they earn their place: 76 of 83 tasks sat in "Unsorted". The goal and its checklist stay in the design. The rest is decided after using areas.

## Consequences

- This belongs to the backend rework. The TUI starts helpers where it started slices.
- The cap on running slices becomes a cap on code copies and on areas that are on at the same time.
- A small job outside every area goes to a **helper**: a worker for that one job, without notes, named by a number. It does not count toward the six areas. Slices open when helpers came finish as they are.
- The evidence for areas is one day and two areas. The first real use should count second jobs per area, fresh starts, work that fell between areas, and times the user had to step in. If areas rarely get a second job, this decision was wrong.

## Alternatives rejected

- **A session that never ends, as the area.** One of the two trial areas filled its chat in 59 minutes, and saved chats expire.
- **One code copy per area.** The two trial areas used 12 GB and 3.5 GB for build output.
- **Only the area may edit its paths.** About two thirds of past tasks touched both the front and the back.
- **A fixed or detected list of areas.** The user wants them to follow the work.
