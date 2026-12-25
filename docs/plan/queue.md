# Build queue

The user designs the next build while the current one runs. Until Dovetail does this itself, the coordinator keeps this list by hand and updates it when a build changes state.

| State | Effort | Areas | Where it stands |
|---|---|---|---|
| **Building** | [Dovetail's own skills](dovetail-skills.md), step 3 | Core | Three working skills for the coordinator, one at a time |
| **To try** | [Logging and usage](logging-and-usage.md) | Core | Built. Needs a few days of use on an updated Dovetail, then `dovetail usage` |
| **To try** | [Mac version](mac-trial.md) | Platform, Core | Built. Needs the user's half hour on a Mac |
| **To try** | [Dovetail's own skills](dovetail-skills.md), steps 1 and 2 | Core | Built. Needs a real pull request, and Home changing a setting |

Not in the queue, because there is no approved plan yet: the GUI ([design round 2](gui-design-round-2.md) is open; it also waits for the Mac trial, the [Drop list](../research/feature-audit.md) and a check on a real screen), and the area system with the backend rework. Other ideas are in [open wishes](open-wishes.md).

## Rules

Agreed with the user on 2026-12-25; the reasons are in [the area system](area-system.md).

- **An effort is one build**: its goal, its approved plan and the areas it needs. It joins the queue when the user approves the plan.
- **Order** is the order of approval. The user can change it. An urgent fix goes next, but never cuts a job in half.
- **When an area finishes its work in a build**, it stays on if the next build needs it. If not, it writes its notes and closes, which frees its slot.
- **Notes** are in [`docs/areas/`](../areas/), one page per area, rewritten after each job.
- **A small fix** is done by a small helper session, without an effort.

Still open: how many efforts and areas may run at once, which checks an area runs, and what happens to a build that waits for the user.
