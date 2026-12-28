# The area system (grill record)

Dovetail was built around pieces of work: one worker, one job, then archived. The user works in **areas**: one coordinator, and long-lived sessions that each look after a part of the program and get every later job in it. This file records what is agreed as the grill goes on. Evidence: [`docs/research/area-sessions.md`](../research/area-sessions.md).

Nothing here is built. The user approved the write-up, [ADR 0038](../adr/0038-areas.md), on 2026-12-25; it changes locked decisions (slices, effort leads, one worktree per worker).

## Settled

| # | Decision | Agreed |
|---|---|---|
| 1 | The coordinator chooses the areas, to fit the type of work. Backend work might get API, core logic and database; there is no fixed list. | 2026-12-25 |
| 2 | A job that touches two areas is done by one of them, which tells the other what changed. Big jobs are split only after the plan says how the halves connect. | 2026-12-25 |
| 3 | The coordinator mediates between areas, following the plan, and raises with the user only what needs the user's decision. | 2026-12-25 |
| 4 | The user talks to the coordinator. Each area shows as one line (its job, what it waits for, what it last finished; since the mock, only areas with something to do get their own line), and its chat is one step away. | 2026-12-25 |
| 5 | Areas are **off unless they have a job**. The work machine has limited storage, so an area that is off may keep only its notes and its saved chat. | 2026-12-25 |
| 6 | Start with fewer, larger areas and specialise when there is a reason. The coordinator merges or splits areas and tells the user. | 2026-12-25 |
| 7 | The coordinator raises only: anything the user would see, press or read; a change to the agreed plan or work outside it; anything hard to undo, costly or risky. It settles the rest and says what it settled in a short note. | 2026-12-25 |
| 8 | One go is enough: grill, a one-page plan with the areas and their jobs, the user says go, and the coordinator runs it to the end. | 2026-12-25 |
| 9 | A fresh reviewer that did not write the work checks it against the plan before the coordinator calls it done. | 2026-12-25 |
| 10 | **An effort is one build in a queue.** It holds the goal, the approved plan and the areas it needs. When a build ends, an area that the next build needs stays on; any other writes its notes and closes, to free its slot. | 2026-12-25 |
| 11 | A build joins the queue only when the user has approved its plan. The user and the coordinator design the next one while the current one runs. | 2026-12-25 |
| 12 | Builds run in the order they were approved, and the user can change it. An urgent fix goes next, never in the middle of a job. | 2026-12-25 |
| 13 | A small fix is done by a small helper session, not as an effort. | 2026-12-25 |
| 14 | The queue is run by hand first, in [`queue.md`](queue.md), before it is built. | 2026-12-25 |
| 15 | A project has **at most six areas**, counting those that are off. Before a seventh, the coordinator merges two or closes one, which frees its colour. How many are on at once is a separate limit, still open below. | 2026-12-28 |

## Confirmed with the write-up

- An area carries over to later work: a name plus a short page of notes, with a chat that can be replaced when it fills up or is gone. The user's answer was that areas must not always be on, which this makes possible.

## What an area costs

Measured on the development machine on 2026-12-25, with the two areas of the Mac build.

| | Core | Platform |
|---|---|---|
| Saved chat | 4.2 MB | 2.9 MB |
| Build output in its own working copy | 12 GB | 3.5 GB |

A running Claude Code session used about 190 to 290 MB of memory. A stopped one uses none.

- **Chats are saved to disk as they happen** and can be resumed after the process has stopped ([sessions](https://code.claude.com/docs/en/sessions)).
- **Saved chats are deleted after 30 days by default** ([data usage](https://code.claude.com/docs/en/data-usage)); the desktop app keeps its own for longer. Notes must therefore live in Dovetail, not only in the chat.
- **So the working copy is what must not be one per area.** Decided: a small shared set, one or two per project and set per machine, handed to whichever area is on and reused, so build output does not multiply. With one, areas that write code take turns.

## Open

- How many efforts and areas may run at once, and which checks an area runs itself. Measured, with a recommendation for the user to accept or change: [checks and limits](../research/checks-and-limits.md).
- Whether the queue moves on while a build waits for the user.

When these are settled, ADR 0038 gets the queue: it refines point 6 (an area may stay on for the next build) and answers its open point on efforts.
