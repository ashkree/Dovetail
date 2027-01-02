# Effort chats (effort leads) and the Efforts TUI

**Status: Accepted. Point 3 (effort leads) is replaced by [ADR 0038](0038-areas.md), and effort leads are gone.** Grilled with the user and approved in the session of 2026-12-02 (D53).

Refines:
- **`docs/design-v2.md` §3–§4**, specifically §4's "One coordinator chat per project, not one per effort";
- **ADR 0030 §3** (v2 views in the TUI) and **ADR 0032 §3** (full-screen efforts tree), settling how the sidebar tree, `<leader>e`, effort details, and opt-in effort chats fit together.

Why: Daily work in Dovetail spans both quick, cross-cutting tasks and deep, multi-slice efforts. Keeping every conversation in one project coordinator chat works well for triage, general research, and cross-effort oversight, but deep efforts quickly fill the coordinator's context window and interleave unrelated threads. Conversely, replacing the project coordinator with per-effort chats adds friction to quick questions and loses cross-effort awareness. On the TUI side, `SideBottom` still groups tasks by v1's `Now`/`Next`/`Later` buckets even though `docs/design-v2.md` and ADR 0030 retired buckets in favour of `Effort → Tasks → Agents`, and effort goals, acceptance criteria, and "Where was I" cards have no dedicated detail screen or compact switch-in strip yet.

## Decision

**1. Sidebar (`SideBottom`) and `<leader>e` share one `Effort → Tasks → Agents` tree.**
- Replace v1's `Now`/`Next`/`Later` buckets in the sidebar (`SideBottom`, `TreeBuffer`) with the `Effort → Tasks → Agents` hierarchy.
- Inactive efforts are folded by default; the focused effort is expanded so its tasks and agents stay immediately reachable without crowding the sidebar.
- `<leader>e` (`EffortsTreeBuffer`) zooms the same hierarchy to full width in the main region, showing goals, acceptance criteria counts, task status words, drift flags, and wide agent rows.

**2. Effort details and "Where was I" live in `<leader>e`, an effort detail view, and a compact strip.**
- Pressing `Enter` on an effort row (in `SideBottom` or `<leader>e`) opens an **Effort detail** buffer (`BufferKind::EffortDetail`, matching `TaskDetailBuffer`), showing the effort's goal, acceptance criteria (with approve and send-back actions), "Where was I" card, tasks, and active effort lead (if any).
- Switching the focused effort shows a compact 1–2 line summary strip (goal + "Where was I" next step / waits-on-you), toggleable so it never permanently steals vertical space.

**3. Hybrid chat model: always-on project coordinator + opt-in effort leads.**
- The **project coordinator** remains always-on (one per project, never auto-stopped) for general research, quick tasks, triage, and cross-effort coordination.
- Any open effort (other than `Unsorted`) may opt into a dedicated **effort lead** session. It is created only when the user asks for it, never auto-spawned for every effort.
- An effort lead runs in the project's working directory (or internal folder when unset) with every repo attached (`--add-dir`), just like the project coordinator.
- It is primed at launch with that effort's goal, acceptance criteria, tasks, and decision log, and receives the same coordination tools as the project coordinator (`tasks_*`, `project_start_slice`, `project_archive_slice`, `research_*`, `core_log_decision`, `coordination_claim_criterion`, `canvas_*`), plus `coordination_report` so it can report progress or completion back to the project coordinator.
- In both `SideBottom` and `<leader>e`, an effort with an active effort lead shows it directly under the effort row with the same status glyph, spinner, model, and context-fill indicators as any other session, leaving zero ambiguity about which session is running where.

**4. Effort tags stay in the project coordinator chat.**
- Messages and reports in the project coordinator chat keep `[effort]` tags (using `ConversationEntry::effort`, already stored in `state.db`), so slice reports, effort-lead reports, and user turns remain identifiable at a glance.
- An optional per-effort filter in the project coordinator chat lets the user narrow the conversation to one effort's thread and clear the filter back to all entries.

## Alternatives rejected

- **Single project chat only (pure `docs/design-v2.md` §4).** Visual filtering hides unrelated lines, but all efforts still share one context window. Long-running multi-slice efforts trigger frequent handoffs and blur focus.
- **Lazy per-effort chats only, removing the always-on project coordinator.** Forces the user to create or select an effort before asking a quick question or doing cross-effort planning, and leaves no single session that sees across efforts.
- **Read-only effort side chats (reusing ADR 0011 `SideChat`).** A read-only session cannot create tasks, start slices, run research rounds, or claim criteria, forcing the user to relay decisions back to the project coordinator by hand.
- **Auto-spawning an effort lead for every effort.** Small fixes, cleanup efforts, and dormant efforts do not need their own Claude Code process; spawning one by default would waste memory (against the 16 GB / lean-process constraint) and token cost.

## Consequences

- **API and storage (`dovetail-api`, `dovetail-core`):**
  - `AgentKind::EffortLead` joins `AgentKind`, and `Agent` gains `effort_id: Option<EffortId>` (distinct from `Agent::effort: Option<ReasoningEffort>`).
  - State migration `0024_agent_effort.sql` adds `effort_id INTEGER REFERENCES efforts(id)` to `agents` (additive only; existing rows stay `NULL`).
  - `AgentCommand` gains commands to start and close/archive an effort lead, and `coordination_report` routes slice reports to the effort lead when one is active (with a summary/tag still visible to the project coordinator — exact routing detail settled in the plan's open questions).
- **Tools and launch (`dovetail-tools`, `dovetail-core`):**
  - `Role::EffortLead` gets coordination suites plus `coordination_report`, and reads a concise role prompt `config/roles/effort-lead.md` (under ~20 lines, Decision 8c), installed by `scripts/bootstrap.sh`.
- **TUI (`dovetail-tui`):**
  - `TreeBuffer` (`SideBottom`) drops v1 `Group::{Now, Next, Later, Done}` grouping and shares effort-grouping logic with `EffortsTreeBuffer`.
  - New `EffortDetailBuffer` (`BufferKind::EffortDetail`) and compact effort-switch strip.
  - `ConversationBuffer` / `render::transcript` renders `[effort]` badges and supports a toggleable effort filter on the project coordinator chat.
- **Glossary:** Once the user confirms the canonical term (**Effort lead** vs **Effort chat**) during review of `docs/plan/efforts-tui.md`, `GLOSSARY.md` will add the term and update **Project chat** accordingly.
- **Implementation plan:** Staged in `docs/plan/efforts-tui.md`; no code changes until the user approves the plan and its open questions.
