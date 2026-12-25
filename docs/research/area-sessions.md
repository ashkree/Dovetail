# Area sessions: what the evidence says

Researched 2026-12-25 for a design session. Nothing here is decided.

The workflow: the user settles a design with one coordinator, then each part of the codebase gets a session that keeps its context, and later tasks return to the area that knows the ground.

Strength labels: **measured**, **builder** (reported by the people who make the product), **opinion**.

## 1. The answer

Build around areas, but make the area a **durable record** (a name, the paths it looks after, short notes) and treat its session as replaceable. The benefit is real: follow-up jobs sent to a warm area landed in under a minute. Live context alone will not hold it. One of the two areas compacted 59 minutes into its first brief, and a very long raw history made strong models worse in the closest study.

Keep boundaries soft. Two thirds of this repo's past tasks touched both the front end and the back end, so a rule that an area may only edit its own files would block normal work.

The coordinator's most valuable job was catching work that fell between areas. Protect that job before adding anything else.

An area replaces the slice as the standing worker. Efforts stay, as goals that cut across areas. The effort lead has no recorded use and can be parked.

The evidence for areas here is **one day, two areas, one project**. Try the smallest version on the next piece of work before building more.

## 2. How the user works today

### The area run on 2026-12-25

Steps, in order: explain the workflow, recover an old plan, grill, commit the plan, start two areas with written briefs, design something else while they work, review.

| | Coordinator | Core area | Platform area |
|---|---|---|---|
| Time observed | about 2 h, still open | 66 min | 55 min |
| Jobs | n/a | 4-step brief + 1 later | 4-step brief + 3 later |
| Automatic compactions | 2 | 1 | 0 |
| Largest context | 367K tokens | 361K | 281K |
| Messages typed by the user | 14 | 0 | 0 |

- **Reuse paid off.** Platform's three later jobs landed about 34, 26 and 52 seconds after the request. In two of them its first action was already the edit.
- **Starting an area is expensive.** Each held about 80K tokens before reading any code and 184–195K by its first commit. A restart pays much of that again.
- **Compaction did no visible harm.** Core reread a few files, carried on and found a real bug. That is one case.
- **Reports:** 15 from areas to the coordinator, about 5 of them only to say the area was waiting. Areas also messaged each other 7 times.

By hand, the coordinator wrote the file boundaries into each brief, ordered a dependency (Core idled about 14 minutes for it), retold each report in plain words, and did the final review. It also assigned a failing test that **both areas had reported around and neither owned**.

File overlap was small: three shared files, all manifests or a dependency table. One rebase conflict, in the Cargo manifests, was fixed by the area itself in under 20 seconds.

The user had to explain the workflow from scratch and could not tell where an older plan was stored.

### Before that

Dovetail's own database (6 November to 11 December) holds 64 slices on 50 tasks.

- **No slice ever received a second task.** 57 of 64 got exactly one prompt.
- 8 tasks needed several slices, 22 in all, each starting cold.
- 76 of 83 tasks sat in the catch-all "Unsorted" effort. No effort lead was ever recorded.

### Would areas fit this code?

Of 63 past tasks with tagged commits, 42 (67%) touched both front and back. By single commits the overlap is 28%. Shared plumbing and restructuring inflate the task figure.

## 3. Area versus what Dovetail has

"Area" is not a term in the glossary, the ADRs or the role prompts.

| Concept | Today | With areas |
|---|---|---|
| Coordinator | Built. One per project (`docs/design-v2.md:53`) | **Kept**, above the areas |
| Slice | Built. One piece of work, one repo, one worktree (`GLOSSARY.md:79`); archived to free its place (`config/roles/coordinator.md:8`); one task per agent in code (`crates/dovetail-api/src/agents/agent/mod.rs:64`); closing removes the worktree (`crates/dovetail-core/src/agents/slice.rs:648`) | **Replaced** as the standing worker |
| Task | Built. Belongs to an effort (`docs/design-v2.md:51`) | **Contained**: also names its area |
| Effort | Built, barely used. A goal with criteria (`GLOSSARY.md:37`) | **Beside**: one goal can need several areas |
| Effort lead | Built, opt-in (`docs/adr/0035-effort-chats-and-tui.md:24`); one active per effort (`crates/dovetail-core/src/agents/effort_lead.rs:26`) | **Competes** as a second middle layer. Park it |
| Handoff, "where was I" card | Handoff acts on the coordinator only (`docs/plan/handoff-and-fresh.md:10`); fresh starts for slices were deferred (`docs/adr/0012-end-of-day-handoff-in-v1.md:18`) | **Missing** for areas: this is the main gap |
| Decision log | Built, kept per task (`GLOSSARY.md:141`) | **Beside**: an area reads the entries that touch it |
| Tool groups | Decided in ADR 0029; new names not yet in code (`crates/dovetail-tools/src/catalog.rs:261`) | **Unaffected** |
| Code landscape | Planned only: which files each task touches and where they overlap (`docs/design-v2.md:166`) | **Useful later** for spotting clashes |

The tension is lifetime. A slice ends with its task and an effort ends with its goal. An area ends only when that part of the code does. The current cap of three running slices (`crates/dovetail-core/src/settings/config.rs:191`) counts sessions, so standing areas would fill it permanently.

## 4. Outside evidence

### Long-lived sessions

- **Closest study.** Up to 40 issues from one repository were solved in a single session. Opus 4.6 and GPT-5.4 stayed within a point of their fresh-start scores while inspecting 24–32% fewer files. DeepSeek v4 Pro got worse. Repeat runs became less consistent, and unchecked assumptions carried into later tasks. Keeping up to 900K tokens of raw history cost the two strong models 7 and 4 points. ([No Reset](https://arxiv.org/abs/2611.41417), **measured**, preprint.) Each task began from a set commit, so it does not test an area working beside others who change the code.
- **Longer input is less reliable** across 18 models from 2025. ([Chroma](https://www.trychroma.com/research/context-rot), **measured**.)
- **Resets depend on the model.** Anthropic needed them for Sonnet 4.5 and dropped them with Opus 4.5. ([Harness design](https://www.anthropic.com/engineering/harness-design-long-running-apps), **builder**.)
- **Compaction** runs by default at about 367K tokens on current 1M models. ([Model configuration](https://code.claude.com/docs/en/model-config), **builder**.) File contents are dropped and root instructions reload. ([Context window](https://code.claude.com/docs/en/context-window), **builder**.)
- **Cost.** The prompt cache lasts one hour for a main session on a subscription, and five minutes for subagents and teammates. After that a message reprocesses the whole history. ([Prompt caching](https://code.claude.com/docs/en/prompt-caching), **builder**.)

### Notes instead of live context

- One developer ran 283 sessions on a 108,000-line project with 19 domain specialists, each started per task from written knowledge. Outdated notes were the main failure. ([Codified Context](https://arxiv.org/html/2602.20478v1), **builder**, no control group.)
- Repository context files generally did not raise success and added over 20% cost. Overviews did not help; unusual local practices were worth writing down. ([Evaluating AGENTS.md](https://arxiv.org/abs/2602.11988), **measured**.)

### Splitting work

- Two agents building features that may conflict succeeded about 30% less often than one agent doing both. ([CooperBench](https://arxiv.org/abs/2601.13295), **measured**.)
- Over 180 set-ups, every multi-agent variant was 39–70% worse on a step-by-step planning task, and the best was 81% better on a divisible one. ([Google Research](https://research.google/blog/towards-a-science-of-scaling-agent-systems-when-and-why-agent-systems-work/), **measured**, not coding.)
- Cognition keeps writing in one thread and gets value from a reviewer with clean context. Its child agents did not report findings that mattered to siblings unless told to. ([Cognition](https://cognition.com/blog/multi-agents-working), **builder**.)
- Cursor removed a central integrator because it became a bottleneck, and uses planners that own a narrow part. ([Self-driving codebases](https://cursor.com/blog/self-driving-codebases), **builder**.)

### Code ownership in human teams

- Parts with a clear main owner had fewer failures in [Windows Vista and 7](https://www.microsoft.com/en-us/research/publication/dont-touch-my-code-examining-the-effects-of-ownership-on-software-quality/), and [four more Microsoft products](https://www.microsoft.com/en-us/research/publication/code-ownership-and-software-quality-a-replication-study/) agreed. In open source the link was weak and [module size mattered more](https://se.labri.fr/a/EASE14-foucault/). (**Measured**, correlation only.)
- GitHub's [CODEOWNERS](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners) asks the owner to review; it does not stop others editing. (**Builder**.)
- Conway's law has [mixed support](https://dash.harvard.edu/bitstream/1/33785675/1/colfer,baldwin_mirroring-hypothesis.pdf), and nothing found tests it on agents.

What transfers is accountability and review; skill built over years does not (**opinion**).

### What other tools treat as the unit

| Tool | Unit | Persistence |
|---|---|---|
| [Claude Projects](https://code.claude.com/docs/en/claude-projects.md) (beta, mainly cloud) | Piece of work | One coordinator chat; follow-ups may go "to a thread already working in that area"; shared project memory |
| [Claude Code agent teams](https://code.claude.com/docs/en/agent-teams) | Teammate in one lead's session | Ends with the lead |
| [Claude Code subagents](https://code.claude.com/docs/en/sub-agents) | Role | Optional memory folder |
| [Claude desktop app](https://code.claude.com/docs/en/desktop) | Session, optional worktree | Until archived |
| [OpenAI's Codex guide](https://cdn.openai.com/pdf/8a9f00cf-d379-4e20-b06f-dd7ba5196a11/OAI_WhitePaper_Codex-maxxing26.pdf) | Workstream | Pinned thread, with notes kept outside it for review |
| [Conductor](https://www.conductor.build/docs/guides/git-worktrees/run-claude-code-with-git-worktrees) | Branch and worktree | Per task |
| [Devin Bots](https://docs.devin.ai/work-with-devin/bots.md) | Outcome or area to own | One chat plus memory; each job runs in a new child session |
| [Gas Town](https://github.com/steveyegge/gastown/blob/main/docs/glossary.md) | Named worker | Identity lasts; sessions are refreshed by handoff |

No tool checked makes an area with paths and notes a stored object. The closest (Projects, Devin Bots, Gas Town, the Codex guide) all keep something lasting outside the session. Projects already covers the coordinator-and-threads shape, so the area record is where Dovetail would differ.

## 5. Failure modes and what prevents them

| Failure | Seen here? | Prevention |
|---|---|---|
| Work falls between areas | Yes, a failing test | Anything without an owner goes to the coordinator |
| Compaction in the middle of a job | Yes, no visible loss | Save notes when landing; start fresh between jobs |
| Area trusts code that others changed | Not seen | On wake, list commits to its paths since it last worked |
| Old assumption reused | Not seen; measured elsewhere | Clean-context review; recheck facts in the notes |
| Two areas build half a feature each | Not seen; measured elsewhere | One lead area per task; agree the interface first |
| Clash on shared files | Once, trivial | Small landings, rebase often |
| One area waits for another | Yes, 14 minutes | Order dependencies in the plan |
| Reports without news | Yes, about a third | Report only landed, blocked or question |
| Coordinator fills up | Yes, 2 compactions in 2 h | Short reports; detail stays in the area |
| Notes grow or go stale | Not seen; reported elsewhere | Size limit; rewrite, never append |
| Idle areas hold memory | Yes, about 240 MB each | Stop when idle, resume on the next job |

## 6. Open design decisions

Each depends only on those before it.

**1. What is an area?**
Options: (a) a long-lived session; (b) a stored record whose session can be replaced.
Evidence: warm context was fast, but it compacted within an hour. The closest products use (b).
**Recommend (b).**

**2. Who draws the areas, and how many?**
Options: (a) detected from the code; (b) proposed by the coordinator and agreed in the grill; (c) set by the user in a form.
Evidence: (b) is what happened. Agent teams' docs suggest 3–5 workers (**builder**); each area costs about 240 MB and a large context.
**Recommend (b)**, two to four areas, with no automatic creation.

**3. What does owning code mean?**
Options: (a) only the area may edit its paths; (b) it is the default worker and is told of outside changes; (c) a label only.
Evidence: 67% of tasks cross front and back; CODEOWNERS works like (b).
**Recommend (b).**

**4. Who does a task that crosses areas?**
Options: (a) split it by area; (b) one lead area does all of it; (c) lead by default, split only when both halves are large.
Evidence: CooperBench favours one worker. Today's split worked because the plan fixed the boundary first.
**Recommend (c)**, with the interface written in the plan before any split.

**5. What happens to slices, efforts and effort leads?**
Options: (a) add areas on top; (b) areas replace slices, tasks name an area, efforts stay as goals, effort leads are parked; (c) areas replace efforts too.
Evidence: no slice had a second task, no effort lead was recorded, and efforts are little used but answer a different question.
**Recommend (b).** Ask the user whether efforts earn their place at all. This changes locked decisions, so it needs an ADR.

**6. Where does an area work?**
Options: (a) one standing worktree; (b) a new worktree per task.
Evidence: both areas used (a), with one trivial conflict. (b) isolates unfinished work but loses build output.
**Recommend (a)**, one writer at a time, always landing before the next task.

**7. What does an area write down?**
Options: (a) nothing; (b) a full guide to its code; (c) a short page: paths, what is in progress, traps, decisions that bind it.
Evidence: overviews do not help and stale notes hurt.
**Recommend (c)**, rewritten at each landing and readable by the user.

**8. When does an area's session start fresh?**
Options: (a) never, let it compact; (b) every task; (c) between tasks, once it is too full or has been idle too long.
Evidence: (b) throws away the quick follow-ups and rereads over 100K tokens. (a) can compact mid-job. The study supports long sessions but not unlimited raw history.
**Recommend (c).** Start with a limit near 300K tokens. That number is a judgement to tune: below about 200K, an area would restart after its first job.

**9. What happens to an idle area?**
Options: (a) keep the process; (b) stop it and resume on the next job; (c) stop it and start fresh from notes.
Evidence: memory is tight on a 16 GB machine. After an hour the cache is gone, and Projects' docs then advise a new thread for new work.
**Recommend (b) within the hour, (c) after it.**

**10. Who checks the work and catches gaps?**
Options: (a) the area checks itself; (b) the coordinator reviews everything; (c) a clean-context reviewer checks, and the coordinator owns whatever no area owns.
Evidence: Cognition's review result; today's orphaned test; Cursor's bottleneck.
**Recommend (c).** Let areas message each other directly, with the messages visible.

**11. What does the user see?**
Options: (a) every session's chat; (b) the coordinator's chat plus one line per area: current job, what it waits for, last landing; (c) the chat only.
Evidence: the user typed nothing into either area, and a third of reports carried no news.
**Recommend (b)**, with an area's chat one step away.

### What the evidence does not call for

File locks, automatic area detection, a manager per area, generated code guides, or a live map. None fixes a failure seen here.

### A cheap test first

Run the next piece of work with areas and hand-written notes. Count second and third tasks per area, fresh starts, orphaned work and times the user had to step in. If areas rarely get a second task, the idea does not earn its own object.

## 7. Not verified

- Whether areas stay useful over days or weeks. None here has worked for much over an hour, though both could still get more jobs.
- Whether area sessions beat fresh ones on quality in this repo. There was no comparison run.
- How well agents cope when others change code they have already read. No direct study was found.
- The database is one machine's copy and stops on 11 December.
- The front/back figure comes from matching file paths and task tags in commit messages.
- Landing times and reports without news were judged from transcripts by one reader.
- Only abstracts were read for CooperBench, the AGENTS.md study and the Microsoft ownership papers, and only search summaries for the open-source ownership and Conway's law papers.
- Product pages describe intent. None of these tools was tried.
