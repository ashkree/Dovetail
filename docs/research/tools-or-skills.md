# Tools or skills: what each part of Dovetail's toolset should be

**Status:** written 2026-12-25 for the user to decide on. Nothing is changed by this document. It goes with the [feature audit](feature-audit.md).

**In one line:** of the 37 tools, 17 stay, 13 merge into 4, 2 become skills and 5 go. The role prompts also hold procedures that should be skills.

## The rule

> **A tool does one thing to Dovetail. A skill says when and how to do a piece of work.**

| Make it a **tool** (MCP) when | Make it a **skill** when |
|---|---|
| It changes saved data, starts or stops something, or asks the user | It is a procedure, a template or a judgement |
| Dovetail must check it or refuse it | The agent can do it with the tools it has |
| The screen has to show it at once | It matters only in some jobs or some projects |

**Example: finishing a job.**

```
 skill "review before done"             tool "report"
 how to check the work:                 saves "done" with the commit,
 a fresh reviewer, against the plan ──► tells the coordinator,
 fix what it finds                      updates the area's line on screen
```

**What each costs an agent.** In Claude Code, only the names of tools are loaded at the start, and the rest of a tool when it is needed ([tool search](https://code.claude.com/docs/en/agent-sdk/tool-search)). A skill puts its name and description in every request, and its text once it is used ([skills](https://code.claude.com/docs/en/skills)). A role prompt is in the context the whole time. So text moved from a role prompt into a skill is what saves the most. (Counted later, for the [plan](../plan/dovetail-skills.md): about 1,200 of the coordinator prompt's 5,091 characters. So the reason to do it is better working habits, not memory.) Whether Gemini also loads tools on demand is not known.

## What this build already does

| | Always on | Per project, and per repo |
|---|---|---|
| **MCP servers** | Dovetail's own, always. Others with `default_mcps` | `mcps`, `disable_mcps` |
| **Skills** | `default_skills` | `skills`, `disable_skills` |

Servers are defined once in `config.toml`, skills once in `~/.config/dovetail/skills/`, and both Claude and Gemini sessions get them. Today only one skill is switched on, and no server is defined.

**Four gaps:**
1. **No choice by role.** A skill meant for the coordinator also goes to every worker.
2. **Home gets neither.** It is meant to change Dovetail's settings, but does not get the skill that explains them.
3. **Gemini never sees them.** Dovetail hands it links, which it ignores ([tested 2026-12-25](../spikes/mcp-skills.md)). Copies work, and step 1 of the [plan](../plan/dovetail-skills.md) makes them.
4. **Changes need a fresh session.**

## Each tool

**Stay as tools (17).** They act on saved data, on another session or on the user:
- Status line, report to the coordinator, log a decision.
- Tasks: create, list, read, change, archive. They become the plan's jobs.
- Start and archive a worker. They become switching an area on and off.
- Research: store the report (Dovetail refuses a citation that does not exist) and read one back.
- Home: list, summarise, open and create projects.
- Propose a settings change.

**Merge (13 into 4):**

| Today | Becomes |
|---|---|
| Ask the user, propose a task done, propose closing an effort, propose a research idea, claim a checklist point | One: **this needs the user**. It feeds the one "needs you" list |
| Six tools for efforts and their checklist | Two: **read the plan** and **write the plan** (goal, areas, jobs, checklist). Writing one is what brings up Go |
| "Where was I" card | One: **save an area's notes** |
| Add this folder as a project | Part of creating a project |

**Become skills (2):**

| Tool | Why |
|---|---|
| Declare page variants | The page does all the work. The loop is a procedure: show variants, let the user mix, keep one combination, delete the rest |
| Start a research round | It mostly explains how to run research. Dovetail can file the findings without being told a round is open |

**Go (5):** the canvas tools. The 11 old tool names go too.

That is 21 tools, 4 of them only for Home. Switch areas, plan and notes are included.

**Keep the few busiest ones loaded** (status, report, needs the user), so an agent does not have to search for them first. Claude Code has a setting for this ([MCP](https://code.claude.com/docs/en/mcp)).

**Why not replace tools with commands an agent types?** It is the leanest option on paper. But Dovetail's tools know which session is calling, work in read-only chats, and are allowed without asking. A typed command has none of that.

## Skills Dovetail should have

| Skill | Replaces | For | Loaded |
|---|---|---|---|
| **Plan with me**: grill, then a one-page plan with areas and jobs | Prompt lines on splitting work and choosing models, and most of the "start a worker" text | Coordinator | Always |
| **Review before done**: a fresh reviewer against the plan | The prompt's review line | Coordinator | Always |
| **Research report**: findings, sources, recommendation | Two long prompt lines and the round tool | Coordinator | Always |
| **Area notes**: what goes on the one page | "Where was I" | Areas | Always |
| **Dovetail settings** | Exists as `dovetail-mcp-skills` | Coordinator and Home | Always |
| **Show variants** | The variants tool | Areas that build screens | Per project |
| **Land on main** or **Open a pull request** | The worker prompt's "no PRs" line | Areas | Per project, one of the two |

What stays in the role prompts: who the agent is, what it may not touch, who approves, and how to write for the user.

**The user's own skills** (`grilling`, `code-review`, `research` and others) stay where they are. Claude sessions already have them, and copies in Dovetail would show up twice. Several were written by other people, so their text should not go into this public repo. Gemini sessions do not get them, which is why "Plan with me" carries its own short grill.

## Other MCP servers

Outside services stay MCP servers: they need a login or live data, which a skill cannot give. The rule for them: **define once in Dovetail, switch on per project, none always on.** A server for one project's logs has no place in the others.

On this machine, one is set up in Claude Code for a single project and two are in Gemini's own settings. None is in Dovetail, so Claude and Gemini see different ones.

## Two problems found on the way

**1. Every project's workers are told to push straight to `main`.** `config/roles/slice.md` says "Build phase, no PRs" and `git push origin HEAD:main`, and the coordinator's prompt matches it. Those lines were written for this repo, but role prompts apply to every project. A project that works with pull requests gets the wrong instruction. The two landing skills fix it. Until then, edit those lines in `~/.config/dovetail/roles/` on a machine where it matters.

**2. This machine runs old prompts.** Three installed role prompts are older versions without personal edits. The coordinator's is from 2026-11-22: it tells agents to draw with `maps_draw`, which is gone, and does not mention proposing a task done or a settings change. That is probably why those two tools were never called.

## Order

1. Landing skills, because of problem 1.
2. Skills by role, and skills for Home.
3. The other skills, moving text out of the prompts as each one lands.
4. Merged tools, with the backend rework, since plans, areas and notes do not exist before it.

Steps 1 to 3 do not need the backend rework or the GUI. The plan is in [dovetail-skills.md](../plan/dovetail-skills.md).
