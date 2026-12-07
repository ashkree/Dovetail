# Plan: MCP tools to manage efforts (task #40)

Spec: task #40 brief ("MCP tools to manage efforts"). Reuses existing core effort/criterion and canvas storage/event plumbing (`dovetail_core::tracking::db::efforts`, `dovetail_core::tracking::efforts`, `dovetail_core::visual::db::canvas`, `dovetail_core::visual::canvas`). No SQL migration is required.

Closing/reopening efforts and approving criteria remain user-only (reachable only via `EffortCommand`, never via MCP tools).

## 1. Tools crate (`crates/dovetail-tools`)

- **`src/catalog.rs`**:
  - Add `Suite::Efforts` (`as_str() == "efforts"`), included in `Suite::ALL` and `Role::EffortLead::default_suites()`. `Role::Coordinator` gets it via `Suite::ALL`; `Role::Slice`, `Role::SideChat`, and `Role::Ask` do not.
  - Register in `TOOLS` (all with `old_name: None`):
    - `efforts_list`, `efforts_create`, `efforts_update`, `efforts_add_criterion`, `efforts_update_criterion`, `efforts_remove_criterion`, `efforts_set_where_was_i` (`Suite::Efforts`).
    - `canvas_remove_card`, `canvas_move_card` (`Suite::Canvas`).
- **`src/tracking/effort.rs`** (new module, exported in `src/tracking/mod.rs` and `src/lib.rs` as `pub use tracking::effort` and `Tool::Effort(EffortTool)`):
  - `EffortTool` enum (`#[serde(rename_all = "snake_case")]`):
    - `List(ListEfforts { include_closed: bool })`
    - `Create(CreateEffort { name: String, kind: EffortKind, question_or_goal: String })`
    - `Update(UpdateEffort { id: EffortId, name: Option<String>, kind: Option<EffortKind>, question_or_goal: Option<String> })` — intentionally has no `status` field.
    - `AddCriterion(AddCriterion { effort: EffortId, text: String })`
    - `UpdateCriterion(UpdateCriterion { id: CriterionId, text: String })`
    - `RemoveCriterion(RemoveCriterion { id: CriterionId })`
    - `SetWhereWasI(SetWhereWasI { effort: EffortId, last_done: Option<String>, waits_on_you: Option<String>, next_step: Option<String> })` — partial update; omitted fields keep current value, empty string clears.
  - Validation checks positive ids (`effort_id`, `criterion_id`), non-empty trimmed text where required, and at least one field on `UpdateEffort` and `SetWhereWasI`.
- **`src/tracking/task.rs`**:
  - Add `effort: Option<EffortId>` and `criterion: Option<CriterionId>` to `CreateTask`.
  - Add `effort: Option<EffortId>` and `criterion: Option<Option<CriterionId>>` (using the existing `present` deserializer so `null` clears and absent leaves unchanged) to `UpdateTask`.
  - Update `TaskTool::validate` to validate positive effort/criterion ids and include `effort`/`criterion` in the `NothingToUpdate` check.
  - No separate `tasks_move_to_effort` tool.
- **`src/visual/canvas.rs`**:
  - Add `CanvasTool::RemoveCard(CanvasRemoveCard { id: CardId })` and `CanvasTool::MoveCard(CanvasMoveCard { id: CardId, effort: EffortId, block: Option<BlockId> })`.
  - Validate positive card, effort, and block ids.
- **`src/error.rs`**:
  - Add `NotAnEffortId(&'static str)`, `NotABlockId(&'static str)`, `NothingToUpdateEffort`, `NothingToUpdateWhereWasI`, and helper `effort_id` / `criterion_id`. Update `NothingToUpdate` message to mention `effort` and `criterion`.
- **`src/lib.rs`**:
  - Wire `Tool::Effort(EffortTool)` in `Tool::name`, `Tool::parse`, and `Tool::validate`; parse `canvas_remove_card` and `canvas_move_card`.

## 2. MCP schemas & allowlist

- **`crates/dovetail/src/mcp/schema.rs`**:
  - Add JSON schemas and descriptions for all 7 `efforts_*` tools, `canvas_remove_card`, and `canvas_move_card`.
  - Update `tasks_create`, `tasks_update`, `tasks_list`, `tasks_get`, `canvas_add_block`, and `canvas_add_card` schemas/descriptions.
- **`crates/dovetail-core/src/sessions/launch/mod.rs`**:
  - `dovetail_tool_names` already derives dynamically from `tools_in(suites)`; update the `roles_get_exactly_their_suites` unit test with the new tool names (minimal diff to avoid conflicts with task #41).

## 3. Storage & Core handlers (`crates/dovetail-core`)

- **`src/tracking/db/efforts.rs` + `src/storage/mod.rs`**:
  - `update_criterion(conn, id, text) -> Result<Effort, DbError>`: validates non-empty trimmed text, updates only `criteria.text`, preserves `state` and `evidence` (allowed for `Met` criteria).
  - `remove_criterion(conn, id, now_ms) -> Result<(Effort, Vec<Task>), DbError>`: refuses removing a `Met` criterion (instructs caller that the user must return it to open first); in one transaction collects task ids with `criterion_id = ?1`, sets `criterion_id = NULL, updated_ms = ?2` on those tasks, then deletes the criterion row, returning the updated `Effort` and cleared `Task`s. No migration needed.
  - Expose `Db::update_criterion` and `Db::remove_criterion`.
- **`src/tracking/efforts.rs` + `src/mcp/tools.rs`**:
  - Route `Tool::Effort(tool)` to `Core::handle_effort_tool(&agent, tool)`.
  - `efforts_list` delegates formatting to pure helper `tracking::read::effort_list(&self.tracking.efforts, &tasks, include_closed)`: shows each effort's id, name, kind, status, `question_or_goal`, non-empty `where_was_i` fields, criteria (`[id] [state] text` + evidence if any), and non-archived tasks.
  - Wire `efforts_create`, `efforts_update` (`rename_effort` then `update_effort`, emitting one `EffortEvent::Upserted`), `efforts_add_criterion`, `efforts_update_criterion`, `efforts_remove_criterion` (emitting `EffortEvent::Upserted` and `TaskEvent::Upserted` via `emit_tasks` for cleared tasks), and `efforts_set_where_was_i` (merging provided fields into current `WhereWasI`). Replies confirm with `effort <id> (<name>)` via shared `Core::effort_label`.
- **`src/tracking/mod.rs` + `src/tracking/read.rs`**:
  - Pass `&BTreeMap<EffortId, Effort>` to `read::task_list`, `read::task_line`, and `read::task_detail`:
    - `task_line` appends `effort:<name>` (and `criterion:<id>` when set) inside the metadata brackets.
    - `task_detail` displays `Effort: <id> (<name>)` and, when set, `Criterion: <id> — <text>`.
  - `TaskTool::Create`: resolve `effort` as `task.effort.or(agent.effort_id)` and pass `task.criterion` to `NewTask` (validated by `db::efforts::check_place`). Reply confirms `effort <id> (<name>)`.
  - `TaskTool::Update`: when `effort` or `criterion` is supplied, call `db.move_task` (validated by `check_place`) before applying any remaining `TaskChange` patch so a rejected move leaves the task untouched. Moving to a different effort without specifying `criterion` clears the old criterion to `None`; keeping the same effort preserves it unless explicitly set or cleared with `null`.
- **`src/visual/db/canvas.rs` + `src/visual/canvas.rs` + `src/visual/mod.rs`**:
  - Echo `effort <id> (<name>)` (via `Core::effort_label`) in `canvas_add_block_tool` and `canvas_add_card_tool`.
  - Add `canvas_remove_card_tool` calling `db.delete_card(id, false)` and emitting `CanvasEvent::CardRemoved`.
  - Add `Db::reassign_card(id, effort, block) -> Pending<(Card, Vec<(CardId, CardId)>)>`: validates card, target effort, and optional target block (belonging to target effort); moves card to target effort's incoming strip (`block: None`, `x = 0, y = 0, seen = true`) or first free cell of target block (`seen = false`, keeping position if unchanged); deletes any `card_links` connecting across different efforts and returns them.
  - Add `canvas_move_card_tool` emitting `CanvasEvent::CardUnlinked` for each dropped cross-effort link and `CanvasEvent::CardUpserted` for the moved card.

## 4. Tests

- **`crates/dovetail-tools/tests/tools.rs`**: parsing, wire round-trip, validation, and role/suite gating for all 7 `efforts_*` tools, `tasks_create`/`tasks_update` effort & criterion (including `criterion: null`), and `canvas_remove_card`/`canvas_move_card`.
- **`crates/dovetail-core/src/tracking/read.rs`**: unit tests for `effort_list`, `task_list` with effort/criterion tags, and `task_detail` with effort and criterion text.
- **`crates/dovetail-core/tests/tracking.rs`**: integration tests for full effort CRUD over MCP, criterion add/reword/remove (Met reword allowed, Met remove refused, task `criterion_id` cleared on remove), `efforts_set_where_was_i` partial update & clear, `tasks_create`/`tasks_update`/`tasks_list`/`tasks_get` effort & criterion integration, EffortLead access, and Slice role denial for `efforts_*`.
- **`crates/dovetail-core/tests/visual.rs`**: integration tests for `canvas_add_block`/`canvas_add_card` effort echo, `canvas_remove_card`, and `canvas_move_card` (to incoming, to block, across efforts dropping cross-effort links, mismatching block/effort refused).
- Run `scripts/check.sh` end to end.

## 5. Risks and open questions

- **Updating existing test assertions**: `task_line` now includes `effort:<name>` (and `criterion:<id>` if set), and `Suite::Canvas` gains two tools; existing assertions in `tracking.rs`, `read.rs`, `visual.rs`, and `sessions/launch/mod.rs` will be updated to match.
- **Clearing criterion on cross-effort `tasks_update`**: if `tasks_update` moves a task to a different effort and omits `criterion`, clearing the previous effort's criterion to `None` (rather than failing `check_place`) is the ergonomic default; noted in the PR's Questions section.
- **No `status` on `efforts_update`**: sending `status` to `efforts_update` is ignored by serde (default struct deserialization) or rejected only if no valid field is given; we can keep it strict or document clearly in the schema that closing/reopening efforts is user-only.
