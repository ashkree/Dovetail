# The area system (draft, being grilled)

Dovetail was built around pieces of work: one worker, one job, then archived. The user works in **areas**: one coordinator, and long-lived sessions that each look after a part of the program and get every later job in it. This file records what is agreed as the grill goes on. Evidence: [`docs/research/area-sessions.md`](../research/area-sessions.md).

Nothing here is built. When the grill is done it becomes an ADR for the user to approve, because it changes locked decisions (slices, effort leads, possibly efforts).

## Settled

| # | Decision | Agreed |
|---|---|---|
| 1 | The coordinator chooses the areas, to fit the type of work. Backend work might get API, core logic and database; there is no fixed list. | 2026-12-25 |
| 2 | A job that touches two areas is done by one of them, which tells the other what changed. Big jobs are split only after the plan says how the halves connect. | 2026-12-25 |
| 3 | The coordinator mediates between areas, following the plan, and raises with the user only what needs the user's decision. | 2026-12-25 |
| 4 | The user talks to the coordinator. Each area shows as one line (its job, what it waits for, what it last finished), and its chat is one step away. | 2026-12-25 |

## Leaning, not confirmed

- An area is a name plus a short page of notes, and its chat can be replaced when it fills up. Recommended in round 1; the user answered about who chooses areas, not about this.

## Open

- **Efforts.** The user thinks they might be good for tracking goals in progress, but is not sure yet. Keep the goal and its checklist in the design; decide about the rest after trying it.
