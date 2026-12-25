# Feature audit: what Dovetail has, what gets used, and what the workflow needs

**Status:** written 2026-12-25 for the user to decide on. Nothing is removed by this document. It covers features, Dovetail's own tools for agents (MCP) and skills. An MCP and skill audit was asked about; none existed in this repo or on this machine.

**In one line:** the parts the user works through every day (chat, workers, tasks) are solid, several side features were never used, and the steps the user cares most about (plan, go, areas, notes) do not exist yet.

## Keywords

| Word | Meaning |
|---|---|
| Area | A long-lived worker that looks after one part of a program ([ADR 0038](../adr/0038-areas.md)). Not built yet. |
| Slice | Today's worker: one job, then archived. Areas replace it. |
| Tool (MCP) | Something an agent can call in Dovetail, such as "create a task". |
| Skill | A written procedure an agent follows, such as `grilling`. |

## Where the numbers come from

Dovetail's saved data on the home machine, all projects together: 19 days in use from 2026-11-06 to 2026-12-22, 446 messages from the user, 104 slices. Repeat it with `python3 scripts/usage-counts.py`, which prints numbers only.

**What they cannot show:**
- **The work machine.** The user works in Dovetail there every day, and none of that is counted. A zero below means "not on the home machine".
- **Opening a screen.** Reading mode, the activity feed, search, folds, focus mode and the usage menu leave no record. They are marked "not recorded", which is not the same as unused.
- Code sizes are lines in the feature's own files, tests in those files included.

## The workflow against what exists

| Step | What helps today | Gap |
|---|---|---|
| 1. Open Dovetail and say what you want | Home and its greeter | New, 3 messages so far |
| 2. Grill | Plain chat and the `grilling` skill | Small |
| 3. One-page plan, one go | Nothing. Tasks are created one by one | **Missing** |
| 4. Areas do the jobs | Slices, each starting cold | **Missing** |
| 5. Only what needs you reaches you | The inbox | **Drowned in noise**, see below |
| 6. A fresh reviewer checks | The `code-review` skill, when someone starts it | Not tied to "done" |
| 7. Areas keep what they learned | A decision log per task | **Missing**: nothing collects it into notes |
| 8. Come back later | Handoff and fresh start | Works for the coordinator only |

## Findings

**1. The inbox mostly says "a turn ended".** 545 of 635 items (86%) were that, and 418 of those came from the coordinator, the chat the user is usually looking at. 316 were dismissed, 91 closed with their slice, and the other 138 have no recorded answer. Only 90 were something else: 72 permission requests, 17 errors and 1 proposal.

**2. Permission requests are nearly always a yes.** 68 of 72 were allowed, 2 denied, 2 cut off by a restart. Some asked whether an agent may use Dovetail's own status tool.

**3. The user does talk to workers directly.** 118 of 446 messages (26%) went to a slice. An area's chat must stay one step away, not hidden.

**4. The coordinator runs the task list.** It made 101 of 124 tasks. "Depends on" was never used, and no task has a pull request number.

**5. Efforts did not catch on.** 111 of 124 tasks are in "Unsorted". One effort got a checklist: 6 points, all claimed as done by an agent, none approved by the user. No effort lead was ever started.

**6. Some features have no use at all here.** No side chat, tangent, reading-mode Ask session, canvas block or page variant is in the saved data.

**7. Previews were withdrawn but are still in the code.** [ADR 0030](../adr/0030-tui-main-client.md) point 9 dropped previews and variants on 2026-11-18. The code is still there, and every coordinator and slice still gets the tool.

## Features, one by one

"Change" means keep the purpose and rebuild it for areas in the new backend and GUI.

| Feature | Use on this machine | Lines | Step | Recommendation |
|---|---|---|---|---|
| Chat with the coordinator | 325 messages | | 1–8 | **Keep** |
| Chat with a worker | 118 messages | | 4 | **Keep**, as an area's chat |
| Slices and code copies | 104 slices | 3,316 | 4 | **Change** to areas (ADR 0038) |
| Memory caps | not counted | 1,289 | 4 | **Keep** |
| Gemini as a worker (`agy`) | 60 of 104 slices | 1,707 | 4 | **Keep**; not on the Mac yet |
| Tasks | 124 | | 3, 4 | **Change**: they become the plan's jobs, kept by the coordinator |
| Decision log | 84, all by agents | | 7 | **Change**: feeds each area's notes |
| Inbox | 635 items | 615 | 5 | **Change**: only what needs the user |
| Permission requests | 72 | | 5 | **Change**: Dovetail's own tools never ask |
| Handoff and fresh start | used, not counted | 2,101 | 8 | **Change**: the same idea for areas |
| Home and greeter | 3 messages | 1,617 | 1 | **Keep**: new, and asked for |
| Images in chat | 21 messages | 366 | 2 | **Keep** |
| Self-upgrade | used, not counted | 1,486 | | **Keep** |
| Usage limits | not recorded | 1,530 | | **Keep**, small |
| Finder, search, vim keys, copy code | not recorded | | all | **Keep**: the user asked for these |
| Efforts and their checklist | 2 real efforts | 3,042 | 3, 6 | **Change**: only a goal and its checklist |
| Research with sources | 4 reports, 13 findings | 5,792 | 2 | **Change**: one report with its sources, without rounds to open and close |
| Reading mode | not recorded | 2,825 with Ask | 2 | **Change**: the GUI is readable by itself, so one reading view |
| MCP servers and shared skills | no servers set up, 1 skill | 1,527 | | **Change**: a settings page |
| Moving, merging, renaming projects | not recorded | 4,542 | | **Keep in the command line**, no screen |
| Activity feed, message timeline | not recorded | | 4 | **Drop as screens**: an area's chat shows it |
| `!` shell commands in chat | 6 | 464 | | **Decide with work numbers**; a terminal may replace it |
| Take-over (native Claude Code) | not recorded | 959 | | **Decide with work numbers** |
| Agents' own to-do lists | not recorded | 668 | 4 | **Decide with work numbers** |
| Side chats | 0 | 379 | | **Drop**: ask in Home instead |
| Tangents | 0 | 1,304 | | **Drop**: ask in Home instead |
| Ask inside reading mode | 0 | in reading mode | | **Drop**: ask the coordinator |
| Effort leads | 0 | 250 | | **Drop**: ADR 0038 replaces them |
| Canvas | 0 blocks, 6 cards | 1,799 | | **Drop**; the living map stays a parked idea |
| Page previews and variants | 0 | 774 | | **Drop**: already decided in ADR 0030 |

Side chats, tangents, effort leads, canvas and previews are about 4,500 lines together.

## Tools for agents (MCP)

37 tools, 1,340 calls found.

- **Ten tools make 97% of the calls:** report status (580 alone), create, list, read, change and archive tasks, start and archive a slice, report back, and log a decision.
- **Thirteen were not called once** in this data: all five canvas tools, declaring page variants, asking the user (agents ask in the chat instead), proposing a task done, removing a criterion, proposing to close an effort, summarising or creating a project from Home, and proposing a settings change.
- **About a third of the coordinator's tool list is dead weight.** It gets 41 entries, about 28,500 characters. Of those, 11 are old names kept "for one release" in November, 5 are canvas and 1 is page variants: 9,000 characters.

**Recommendation:**
1. Remove the old names, canvas tools and the variants tool.
2. Set aside the larger toolset of [ADR 0029](../adr/0029-tool-groups-and-grants.md), which was planned in November and never built. It adds canvas, map and proposal tools; the use points the other way.
3. Design the area tools as part of the backend rework, starting from the ten in use. They need a plan with its go, an area's notes, and "this needs the user".

## Skills

**In Dovetail:** one, `dovetail-mcp-skills`, a guide to its own MCP and skill settings. It is given to every session, though it matters only when those settings change. **Recommendation:** give it to Home only.

**The user's own (11), in Claude Code's saved chats for this repo:**

| Skill | Started | Workflow step |
|---|---|---|
| `domain-modeling` | 20 | 2, writing decisions down |
| `code-review` | 18 | 6, the fresh reviewer |
| `pr` | 14 | 6 |
| `grilling` | 11 | 2 |
| `research` | 4 | 2 |
| `writing-for-agents` | 4 | |
| `retro` | 3 | 8 |
| `grill-with-docs` | 2 | 2, `grilling` plus documents |
| `tdd` | 1 | 4 |
| `diagnosing-bugs`, `handoff` | 0 | 4, 8 |

These counts are low: Claude Code deletes old chats, and chats run by Gemini are not in them.

**Recommendation:** leave the user's skills alone. They already cover grilling, research and review. What is missing is Dovetail starting the review itself before it calls work done. `handoff` does the job of Dovetail's own `:handoff`.

## Next

1. Run `python3 scripts/usage-counts.py` on the work machine and compare. Any "Drop" that is used there changes to "Change".
2. The user decides on the Drop list.
3. Dropping happens in the backend rework, so the terminal version keeps working as it is. Page previews can go earlier, since that was decided in November.
