# Plan: Efforts TUI and opt-in effort leads

Implements **ADR 0035** (`docs/adr/0035-effort-chats-and-tui.md`, D53, 2026-12-02), refining `docs/design-v2.md` §3–§4, ADR 0030 §3, and ADR 0032 §3.

**Status: Draft — waiting for user review and OK before any code changes.**

## Context & what already exists

Much of the v2 data model is already in place:
- **API (`dovetail-api`):** `Effort`, `EffortId`, `EffortKind`, `EffortStatus`, `WhereWasI`, `Criterion`, `CriterionId`, `CriterionState`, `EffortCommand`, `EffortEvent`, `UNSORTED_EFFORT` (`crates/dovetail-api/src/tracking/effort/`). `ConversationEntry::effort: Option<EffortId>` and `ConversationCommand::Prompt { effort, .. }` (`crates/dovetail-api/src/agents/conversation/`).
- **Storage & core (`dovetail-core`):** `0017_efforts.sql` (`efforts`, `criteria`, `tasks.effort_id`, `tasks.criterion_id`, `conversation_entries.effort_id`). `Core` already handles `EffortCommand` (`crates/dovetail-core/src/tracking/efforts.rs`), tracks per-agent effort tags (`self.tracking.effort_tags`), and tags slice reports in `Core::slice_report` (`crates/dovetail-core/src/agents/report.rs`). Latest state migration is `0023_agent_driver.sql`.
- **TUI (`dovetail-tui`):** Full-width `EffortsTreeBuffer` (`<leader>e`, `crates/dovetail-tui/src/buffers/tasks/efforts_tree.rs`) already exists and shares `TreeView` with `TreeBuffer` (`SideBottom`, `crates/dovetail-tui/src/buffers/tasks/tree.rs`).

What is missing:
1. `SideBottom` (`TreeBuffer`) still groups tasks by v1 buckets (`Now` / `Next` / `Later` / `Done`).
2. There is no effort detail view (`Enter` on an effort) and no compact effort-switch summary strip.
3. There is no opt-in effort lead session (`AgentKind::EffortLead`, `Role::EffortLead`, `agents.effort_id`, role prompt, tree placement).
4. `ConversationBuffer` / `render::transcript` do not yet render `[effort]` tags, send the focused effort on `ConversationCommand::Prompt` (currently `effort: None` in `crates/dovetail-tui/src/app/mod.rs`), or filter by effort.

No new external dependencies are needed for any stage.

---

## Stage 1: Sidebar `Effort → Tasks → Agents` tree & in-TUI effort management

**Goal:** Replace v1 `Now`/`Next`/`Later` buckets in `SideBottom` with the `Effort → Tasks → Agents` tree, share grouping logic with `<leader>e`, track the focused effort, and support creating/editing/closing efforts from the TUI.

### Changes

- **`crates/dovetail-tui/src/buffers/tasks/efforts_tree.rs` & `tree.rs`:**
  - Extract `EffortGroup`, `effort_groups(snap: &Snapshot)`, `status_rank()`, `running_slices()`, and `kind_word()` from `efforts_tree.rs` into a shared submodule `crates/dovetail-tui/src/buffers/tasks/efforts.rs` (or `pub(super)` helpers in `efforts_tree.rs`) so `TreeBuffer` and `EffortsTreeBuffer` use one grouping and ordering implementation.
  - Retire `Group::{Unsorted, Now, Next, Later, Done}`, `RowKey::Group`, `tasks_in()`, and `mismatch()` from `tree.rs` (and remove `Action::TaskCycleBucket` / `TreeMoveUp` / `TreeMoveDown` bucket-only bindings if unused, keeping `Task::bucket` untouched in `dovetail-api` for storage compatibility).
  - Update `TreeBuffer::rows()` (`SideBottom`) to render:
    1. Project-level agents pinned at top (coordinator, active side chats — `a.task.is_none() && a.effort_id.is_none() && a.parent.is_none() && a.kind != AgentKind::Tangent`).
    2. Efforts from `effort_groups(snap)` using `RowKey::Effort(group.id)`:
       - Compact effort row (`Detail::Compact`): effort name, short criteria count (`2/4`) or task count for `unsorted`, running slice indicator when `> 0`, accent marker when focused.
       - Default fold state: **expanded only for the focused effort** (or the first open effort when none is focused yet); all other efforts **folded by default**. Manual fold overrides in `TreeView::folds` still win.
       - Tasks under an expanded effort use `Detail::Compact` (depth 1) and their agents at depth 2.
  - Keep `<leader>e` (`EffortsTreeBuffer`) zoomed full-width with goals, status words, drift flags (`⚑ no criterion`), research counts, and `Detail::Wide` agent rows.
- **`crates/dovetail-tui/src/app/mod.rs` & `focus.rs`:**
  - Add `focused_effort: Option<EffortId>` to `App`, initialised on snapshot load to the first open non-`Unsorted` effort (if any).
  - Selecting or opening an effort (or a task belonging to an effort) updates `focused_effort`.
  - Add helper `selected_effort(&self)` on `TreeBuffer`, `EffortsTreeBuffer`, and `App`.
- **In-TUI effort commands (`crates/dovetail-tui/src/keymap/{action.rs, command.rs, table.rs}` & `app/overlay.rs`):**
  - `:effort new <name> [--kind <kind>] [goal]` → `Command::Effort(EffortCommand::Create(..))`
  - `:effort rename <name>` → `EffortCommand::Rename` on selected/focused effort
  - `:effort goal <text>` → `EffortCommand::Update { patch: [EffortChange::QuestionOrGoal(..)] }`
  - `:effort close` / `:effort reopen` → `EffortCommand::Update { patch: [EffortChange::Status(..)] }`
  - `:effort move` (or `m` on a task in `Tree`/`Efforts`) → picker over open efforts → `Command::Task(TaskCommand::MoveToEffort { .. })` (already supported by `Core::move_task`).

### Verification
- `MockCore` integration tests in `crates/dovetail-tui/tests/`: sidebar shows efforts (focused expanded, others folded), no `Now`/`Next`/`Later` headers, `:effort new` / `:effort close` / task move emit expected `EffortCommand` / `TaskCommand`.
- Update affected `insta` snapshots for the sidebar tree and `:keys`.
- `scripts/check.sh` green.

---

## Stage 2: Effort detail buffer & compact effort-switch strip

**Goal:** Give every effort a dedicated detail screen opened on `Enter` (goal, acceptance criteria with approve/send-back, "Where was I" card, tasks), plus a compact 1–2 line summary strip on effort switch.

### Changes

- **`crates/dovetail-tui/src/layout/region.rs`:**
  - Add `BufferKind::EffortDetail`.
- **`crates/dovetail-tui/src/buffers/tasks/effort_detail.rs` (new, exported from `buffers/tasks/mod.rs`):**
  - `EffortDetailBuffer` modeled on `TaskDetailBuffer` (`task_detail.rs`):
    - Holds `effort: Option<EffortId>`, scroll offset, selected interactive row (criterion or task).
    - Sections rendered in the centred reading column (`render::reading_column`):
      1. **Header:** effort name, kind, status (`open` / `closed`), running slice count.
      2. **Goal:** `effort.question_or_goal` (wrapped; `e` to edit via prompt → `EffortCommand::Update`).
      3. **"Where was I" card:** compact bordered or ruled block showing `last_done`, `waits_on_you`, and `next_step` (dim placeholder when empty).
      4. **Acceptance criteria:** each `Criterion` with state glyph (`○` open, `⚠` claimed + evidence in amber, `✓` met in green). Selecting a criterion supports:
         - Approve (`y` / `Enter` on claimed/open) → `EffortCommand::ApproveCriterion { id }`.
         - Send back (`r`) → prompt for optional reason → `EffortCommand::ReturnCriterion { id, reason }`.
         - Add criterion (`c`) → prompt for text → `EffortCommand::AddCriterion { effort, text }`.
      5. **Effort lead** (placeholder slot populated in Stage 3 when an effort lead is active).
      6. **Tasks:** tasks belonging to this effort with status, P-level, drift flag, and agents; `Enter` opens `TaskDetailBuffer` (with `Esc` returning to `EffortDetailBuffer`).
- **`crates/dovetail-tui/src/app/{mod.rs, focus.rs, draw.rs}` & `keymap/`:**
  - `Action::TreeOpen` (`Enter`) on `RowKey::Effort(id)` in both `TreeBuffer` and `EffortsTreeBuffer` opens `EffortDetailBuffer` in `RegionId::Main` (recording whether opened from `Efforts` so `Esc` returns there or back to `Conversation`, mirroring `detail_from_efforts`).
  - Add `Scope::Buffer(BufferKind::EffortDetail)` bindings in `keymap/table.rs` and new actions (`EffortApproveCriterion`, `EffortReturnCriterion`, `EffortAddCriterion`, `EffortEditGoal`, `ToggleEffortStrip`) in `keymap/action.rs`.
- **Compact effort-switch strip (`crates/dovetail-tui/src/buffers/chat/conversation.rs` or `app/draw.rs`):**
  - When `focused_effort` is set to a non-`Unsorted` effort and the strip is enabled (`show_effort_strip: bool` in `App`, auto-shown briefly or toggled on effort switch), draw a 1–2 line header strip at the top of `RegionId::Main` above the conversation:
    - Line 1: `<effort-name> (<kind>) · <goal>   [criteria m/n]`
    - Line 2 (only when `where_was_i` has content): `waits on you: …` (highlighted) or `next: …` (dim).
  - Toggleable with `Action::ToggleEffortStrip` (e.g. `<leader>ew` or `:effort strip`) so the user can hide or pin it at will.

### Verification
- `MockCore` tests: `Enter` on effort row opens `EffortDetailBuffer`; approving and returning a criterion emit `EffortCommand::ApproveCriterion` / `ReturnCriterion`; `Esc` returns to `Efforts` or `Conversation`; effort-switch strip renders goal + `where_was_i` and toggles cleanly.
- `insta` snapshot of `EffortDetailBuffer` (with open, claimed, and met criteria + `WhereWasI`) and conversation with strip.
- `scripts/check.sh` green.

---

## Stage 3: Opt-in effort lead sessions

**Goal:** Allow any open non-`Unsorted` effort to opt into a dedicated **effort lead** session with full coordination tools, primed with that effort's context, and shown directly under its effort row in `SideBottom` and `<leader>e`.

### Changes

- **`crates/dovetail-api/src/agents/agent/`:**
  - Add `AgentKind::EffortLead` in `mod.rs` (`is_session()` already returns `true` for all non-`Subagent` variants).
  - Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub effort_id: Option<EffortId>` on `Agent` (`mod.rs`). *(Named `effort_id` because `Agent::effort` is already `Option<ReasoningEffort>`.)*
  - Add `AgentCommand::StartEffortLead { effort: EffortId, brief: Option<String> }` in `command.rs`. Closing an effort lead reuses `AgentCommand::CloseSlice { agent }` (which already closes slices, side chats, asks, and tangents).
- **`crates/dovetail-tools/src/`:**
  - `catalog.rs`: add `Role::EffortLead` (`as_str() => "effort-lead"`, `from_env_value("effort-lead") => Role::EffortLead`). Default suites: `[Core, Tasks, Project, Coordination, Research, Canvas]` (same coordination tools as `Role::Coordinator`, excluding `Design`).
  - `tracking/coordination.rs`: allow `Role::EffortLead` on both `coordination_report` (to report back to the project coordinator) and `coordination_claim_criterion`.
  - `agents/report.rs`: handle `Role::EffortLead` in `core_log_decision` validation (same as `Role::Coordinator`: requires `task`).
- **`crates/dovetail-core/src/storage/`:**
  - New additive migration `crates/dovetail-core/src/storage/migrations/state/0024_agent_effort.sql`:
    ```sql
    ALTER TABLE agents ADD COLUMN effort_id INTEGER REFERENCES efforts(id);
    CREATE INDEX agents_by_effort ON agents(effort_id);
    ```
  - Register `0024_agent_effort.sql` in `STATE_MIGRATIONS` (`crates/dovetail-core/src/storage/mod.rs`).
  - `storage/sessions.rs`: add `effort_id` to `save_agent` / `load_agents` (populated directly into `Agent::effort_id`) and map `"effort_lead"` ↔ `AgentKind::EffortLead` in `kind_to_text` / `kind_from_text`.
- **`crates/dovetail-core/src/settings/config.rs` & `sessions/`:**
  - `SuitesConfig`: add `effort_lead` field (defaulting to `Role::EffortLead.default_suites()`) and handle `Role::EffortLead` in `for_role()`.
  - `sessions/mod.rs`: `Core::role_of` maps `AgentKind::EffortLead => Role::EffortLead`.
  - `sessions/launch/mod.rs`: `EffortLead` launches in `project.coordinator_folder(&self.paths)` with `add_dirs` = all project repos (`--add-dir`), `CliMode::Auto`, and role prompt `effort-lead`.
- **`crates/dovetail-core/src/agents/effort_lead.rs` (new, wired in `agents/mod.rs` and `engine/mod.rs`):**
  - `Core::start_effort_lead(effort: EffortId, brief: Option<String>)`:
    - Refuses `UNSORTED_EFFORT`, closed efforts, or an effort that already has a live `EffortLead`.
    - Agent id: `effort-<name>` (unique per open effort); session name: `<project>.effort-<name>`.
    - Sets `agent.effort_id = Some(effort)` and seeds `self.tracking.effort_tags.insert(id, effort)`.
    - Launches session and sends a concise priming prompt containing: effort name, kind, goal, acceptance criteria (id, state, text, evidence), `WhereWasI` card, open tasks (id, status, title), recent task decisions, the project coordinator's session name (`<project>.coordinator`), and the optional user `brief`.
  - Extend `Core::close_slice` (`agents/slice.rs`) to accept `AgentKind::EffortLead`: stops the session and marks it `Done` without affecting the effort's slices or tasks.
  - Extend `Core::slice_report` (`agents/report.rs`) to also handle `coordination_report` from an `EffortLead` (reporting to the project coordinator, tagged with `Some(effort_id)`), and route slice reports for an effort with an active effort lead per Open Question 3 below.
  - Scope MCP defaults for an `EffortLead`: `tasks_create` defaults `effort` to `row.agent.effort_id`; `canvas_*` defaults `effort` to `row.agent.effort_id`.
  - `:handoff` / `:fresh` (`agents/journal/mod.rs`): when invoked while focused on an `EffortLead`, hand off that effort lead using the effort's `WhereWasI` card + open tasks rather than the project coordinator.
- **Role prompt & bootstrap:**
  - New `config/roles/effort-lead.md` (under ~20 lines per Decision 8c), installed by `scripts/bootstrap.sh` without overwriting user edits.
- **`crates/dovetail-tui/src/buffers/tasks/{tree.rs, efforts_tree.rs, effort_detail.rs}`:**
  - In both `TreeBuffer` and `EffortsTreeBuffer`, when an effort is expanded and has an active `AgentKind::EffortLead` (`a.effort_id == Some(group.id) && a.status != AgentStatus::Done`), render it as the **first child row directly under `RowKey::Effort(group.id)`** using `TreeView::agent_rows` (status glyph, spinner, model, context fill, to-dos, subagents).
  - In `TreeBuffer`, show a small indicator on a folded effort row when its effort lead is `Working` or `NeedsYou`.
  - In `EffortDetailBuffer`, show the active effort lead (with `Enter` to open its conversation) or a hint to start one.
  - Keymap: `Action::StartEffortLead` (`:effort chat` + buffer-local key) and `dd` on the effort lead row to close it.

### Verification
- `dovetail-core` unit tests: migration `0024_agent_effort.sql` applies cleanly and preserves existing rows; `Role::EffortLead` tool allow-list and validation; `start_effort_lead` refuses `Unsorted` and duplicates; priming prompt contains goal/criteria/tasks; `tasks_create` defaults to `effort_id`; `close_slice` closes effort lead cleanly.
- `dovetail-tui` `MockCore` tests: effort lead renders right under its effort row in both `SideBottom` and `<leader>e`; `Enter` opens its conversation; `StartEffortLead` command emitted from effort row.
- `scripts/check.sh` green.

---

## Stage 4: Effort-tagged messages & reports in the project coordinator chat

**Goal:** Surface `[effort]` tags on messages and reports in the project coordinator's conversation and add a toggleable per-effort filter so cross-effort threads stay readable at a glance.

### Changes

- **`crates/dovetail-tui/src/app/mod.rs`:**
  - When submitting a prompt in `ConversationBuffer` to the project coordinator (`COORDINATOR`), pass `effort: self.outgoing_effort_tag()` (defaults to `self.focused_effort`, excluding `UNSORTED_EFFORT` unless explicitly chosen) in `ConversationCommand::Prompt` instead of `effort: None`.
  - Add a quick action (`Action::CycleEffortTag`) to change or clear the outgoing effort tag before sending, shown as a compact `[effort-name]` chip in the chat bar prompt line.
- **`crates/dovetail-tui/src/render/transcript.rs` & `buffers/chat/conversation.rs`:**
  - Extend `transcript::Params` with `efforts: &'a [(EffortId, &'a str)]` (or lookup map) and `show_effort_tags: bool` (true for the project coordinator; false for single-effort leads and slices where the effort is implicit).
  - On `EntryKind::User`, `EntryKind::Assistant`, and `EntryKind::AgentMessage` headers, when `show_effort_tags` is true and `entry.effort` resolves to an effort name, prefix the speaker header with a muted/accent `[effort-name]` badge.
  - Add `effort_filter: Option<EffortId>` on `ConversationBuffer`:
    - When `Some(id)` (on the project coordinator), pass only entries with `entry.effort == Some(id)` to `transcript::build`.
    - Show `· filter: <effort-name>` in the conversation pane title and a footer hint to clear.
    - Add `Action::FilterByEffort` (toggle filter to `focused_effort`, or clear when already filtered; `:filter [effort|all]`).
- **`crates/dovetail-core/src/tracking/efforts.rs` & `agents/report.rs`:**
  - Tag `approve_criterion` / `return_criterion` notices to the coordinator with `EntryTag::Effort(Some(effort.id))` (currently untagged via `tell_coordinator`).
  - Confirm slice reports and effort-lead reports both set `EntryTag::Effort(Some(effort_id))` on the coordinator's `AgentMessage` entry.

### Verification
- `dovetail-tui` unit tests on `transcript::build`: `[effort-name]` badge renders on tagged coordinator entries and is omitted on untagged entries and non-coordinator sessions.
- `MockCore` tests: sending a prompt to coordinator attaches `focused_effort`; `FilterByEffort` filters visible entries and updates pane title; clearing restores all entries.
- `insta` snapshot of tagged project coordinator conversation (unfiltered and filtered).
- `scripts/check.sh` green.

---

## Risks and open questions

Please confirm these choices before Stage 1 code starts:

1. **Canonical term for `GLOSSARY.md`:** Should the opt-in per-effort session be called **Effort lead** (recommended — distinguishes the agent/role from the conversation, and avoids colliding with `GLOSSARY.md`'s existing "Project chat: _Avoid_: effort chat") or **Effort chat**? `GLOSSARY.md` is untouched until you pick.
2. **Keybindings (user-facing):** Proposed defaults — adjust any you dislike:
   - Start effort lead on selected/focused effort: `L` in `Tree` / `Efforts` / `EffortDetail`, plus `:effort chat`.
   - Close effort lead: `dd` on the effort lead row (matching side chats/slices).
   - Create new effort: `A` in `Tree` / `Efforts` (next to `a` for new task), plus `:effort new`.
   - Toggle effort-switch strip: `<leader>ew` (`:effort strip`).
   - Toggle project-chat effort filter: `<leader>ef` (`:filter [effort|all]`).
   - Change outgoing effort tag in project coordinator chat: `Ctrl-e` in chat bar (cycles open efforts + untagged).
3. **Slice report routing when an effort has an active effort lead:** When a slice on effort X calls `coordination_report` and effort X has an active effort lead, should Dovetail:
   - *(Recommended)* Wake **only the effort lead** with the report, and mirror a collapsed `[effort]` `AgentMessage` line into the project coordinator's conversation *without* waking the project coordinator (avoids duplicate reviews and extra token spend); or
   - Wake **both** the effort lead and the project coordinator?
4. **When an effort lead reports back to the project coordinator:** Recommended rule for `config/roles/effort-lead.md` (kept under ~20 lines, Decision 8c): call `coordination_report` only on milestone completion, blockers that need cross-effort help, or when closing out the effort — not on every slice turn. Confirm this matches your expectation.
5. **`Unsorted` effort behaviour:** Confirm that `Unsorted`:
   - Cannot have an effort lead (refused in core);
   - Is hidden in `SideBottom` when it has no open tasks (matching `EffortsTreeBuffer` today);
   - Stays folded by default unless focused.
6. **Bucket removal scope:** Stage 1 removes v1 bucket grouping (`Now`/`Next`/`Later`) from `SideBottom` (`TreeBuffer`) and drops `TaskCycleBucket` from the tree keymap, while keeping `tasks.bucket` in `state.db` and `dovetail-api::Task` (additive-only migrations). Confirm you do not want a fallback toggle to the old bucket view.

### Technical risks
- **Migration numbering:** `0024_agent_effort.sql` assumes `0023_agent_driver.sql` is still last on `main` when Stage 3 lands; rebase and renumber if another migration merges first (`scripts/check.sh` enforces this).
- **Memory budget (~100 MB RSS for TUI + core, 16 GB machine):** Opt-in effort leads mean zero extra processes for efforts that do not ask for one, and effort leads share the same cgroup cap and lifecycle controls as slices/coordinator.
- **Snapshot churn:** Replacing `SideBottom`'s bucket tree in Stage 1 will update existing `TreeBuffer` insta snapshots and any `MockCore` tests that assert `Now`/`Next`/`Later` headers; keep Stage 1 focused so snapshot diffs are easy to review.
