# What the user still wanted

Collected on 2026-12-25 from the user's own messages since 2026-11-06, Dovetail's task list and the plans, and checked against the code. A reminder, not a plan: nothing here is approved by being listed. Take a line out when it is built or dropped.

## Asked for, not built, and in no current plan

| Wish | When | Where it stands |
|---|---|---|
| **Proper logging, and a place to see usage** | 25 Dec | Approved and being built: [logging and usage](logging-and-usage.md) |
| **A queue of builds, as efforts**: each effort names the areas it needs. An area the next build also needs stays on; any other writes its notes and closes, to free its slot | 25 Dec | Being designed with the user. Belongs to the [area system](../adr/0038-areas.md) and gives efforts their job |
| **A planning view**: features and planned builds in one place | 11 Nov | Never designed. Close to "keep track of goals in progress", said about efforts on 25 Dec |
| **GitHub issues and pull requests** in a view | 11 Nov | The user archived the task on 21 Nov |
| **Colours in code blocks** (syntax highlighting) | Chosen 27 Nov | Not built. The TUI gets fixes only now, so it belongs in the GUI |
| **An audit of the tests** | 2 Dec | Counted (1,263 then, 1,504 now), never audited. On 25 Dec the user said that 1,000 was already a lot |
| **The coordinator can message Gemini workers** | 21 Nov | Dovetail's task #53. Today only Claude workers can receive messages |
| **No model where none is needed** ("`:project add` should not need to use the model"; 27 Dec: "actions that don't need intelligence don't have to go through the AI") | 26 Dec | `:project add` is done. Found and not built: saying at start that Claude Code is not logged in, choosing the account of a project added from the greeter, adding a second repo from inside the app, editing or removing an effort's criteria, a settings screen |
| **Regions that collapse, like btop** | 11 Nov | Parked by the user the same day |

Planned for v1.1 and never built: **search** through old chats, notes and decisions.

## For the GUI's build plan to remember

All but the terminal and the phone are in [the plan](gui-first-version.md).

- The mouse works everywhere, as well as the keys (17 Nov: "first class citizen"; 25 Dec: the vim keys stay).
- It shows that something is running without looking busy (11 Nov).
- Model, effort and permission mode are visible and can be switched in one place (17 Nov).
- A terminal inside the window, if it is missed (25 Dec).
- A usage page, from the same data as `dovetail usage` ([plan](logging-and-usage.md)).
- Use from a phone: left open in [ADR 0039](../adr/0039-gui-main-client.md).

## Already on its way

| What | Waits for |
|---|---|
| Dovetail's own skills | Nothing: the [plan](dovetail-skills.md) is approved and being built |
| What to drop | The user's answer on the [feature audit](../research/feature-audit.md), with counts from the work machine |
| The new GUI | The user's go on [the plan for the first version](gui-first-version.md) |
| Areas, one plan and one go | The backend rework ([ADR 0038](../adr/0038-areas.md)) |

## Parked

**A pipeline the user can edit**, for small, medium and large work ([draft](pipeline.md)): parked on 2026-12-30 until the GUI's first version is built.

Windows, Gemini on the Mac, effort tags in the chat (task #72, likely replaced by areas), and the [five GUI ideas](gui-ideas-parked.md).
