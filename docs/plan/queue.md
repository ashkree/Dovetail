# Build queue

The user designs the next build while the current one runs. Until Dovetail does this itself, the coordinator keeps this list by hand and updates it when a build changes state.

| State | Effort | Areas | Where it stands |
|---|---|---|---|
| **Building** | [The GUI's first version](gui-first-version.md) | Core, Platform, Screens | Steps 1 to 4 of 5 are built. The user has tried step 1. Step 5, daily use, is next. Led by Dovetail's coordinator since 2026-12-28 |
| **To try** | [Logging and usage](logging-and-usage.md) | Core | Built. Needs a few days of use on an updated Dovetail, then `dovetail usage` |
| **To try** | [Dovetail's own skills](dovetail-skills.md) | Core | Built. Needs a real pull request, Home changing a setting, and real work for the plan, review and research skills |

Not in the queue, because there is no approved plan yet: the area system with the backend rework. Other ideas are in [open wishes](open-wishes.md).

## Rules

Agreed with the user on 2026-12-25; the reasons are in [the area system](area-system.md).

- **An effort is one build**: its goal, its approved plan and the areas it needs. It joins the queue when the user approves the plan.
- **Order** is the order of approval. The user can change it. An urgent fix goes next, but never cuts a job in half.
- **When an area finishes its work in a build**, it stays on if the next build needs it. If not, it writes its notes and closes, which frees its slot.
- **Notes** are in [`docs/areas/`](../areas/), one page per area, rewritten after each job.
- **A small fix** is done by a small helper session, without an effort.

Still open: how many efforts and areas may run at once, which checks an area runs, and what happens to a build that waits for the user.
