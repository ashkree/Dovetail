# Plan: Project working directories & feature pruning (ADRs 0031 & 0032)

**Specs:**
- [ADR 0031 — Project working directory](../adr/0031-project-working-directory.md)
- [ADR 0032 — Prune maps, worktree buffer, kanban board and daily journals](../adr/0032-prune-maps-worktree-buffer-board-and-journal.md)
- [GLOSSARY.md](../../GLOSSARY.md)

## Goal

Deliver all changes from ADRs 0031 and 0032 as **six self-contained slices** on separate branches. Every slice leaves the workspace building cleanly and passing `CARGO_BUILD_JOBS=2 scripts/check.sh` before merging to `main` — no half-migrated or broken builds on `main`.

## Slice map & branch order

```text
Wave 1 (independent branches off main — safe to run in parallel)
├── Slice 1  dovetail/findings-text-first      Research findings: prose before sources
├── Slice 2  dovetail/drop-maps                Remove dovetail-maps, maps_draw, Maps buffer
├── Slice 3  dovetail/retire-daily-journal     Remove :eod, morning journal & quit-close prompt
└── Slice 5  dovetail/project-working-dir      Optional working_dir, .dovetail/research, .git/info/exclude

Wave 2 (rebase on main after Wave 1 — avoids keymap/tab merge conflicts)
├── Slice 4  dovetail/drop-worktrees-buffer    Remove Worktrees buffer; move slice actions onto slices
└── Slice 6  dovetail/efforts-tree-buffer      Replace BoardBuffer with full-screen Efforts → Tasks → Agents tree
```

> **Note on ordering:** Slices 1, 2, 3 and 5 touch mostly disjoint modules (only `crates/dovetail-tui/src/keymap/command.rs` and `action.rs` overlap lightly, which rebases trivially). Slices 4 and 6 both modify `crates/dovetail-tui/src/layout/tabs.rs` and `crates/dovetail-tui/src/buffers/tasks/`, so landing Slice 4 before Slice 6 avoids rework.

---

## Slice 1 — Findings: readable prose before sources

- **Branch:** `dovetail/findings-text-first`
- **Depends on:** none
- **ADR:** 0032 §5

### Changes
- **`crates/dovetail-core/src/research/files.rs`** (`finding_md`):
  - Keep YAML front matter and `# F<n> — <title>` heading at top.
  - Render `## Report` (the finding body `finding.body.trim_end()`) immediately after the title.
  - Render `## Sources` (the `[S n]` bullet list or empty notice) **after** the body.
  - Because `crates/dovetail-core/src/research/mod.rs` (`content_of`, `ResearchWhat::Finding`) calls `files::finding_md` directly, this fixes both markdown files on disk and the TUI reading column at once.
- **Tests:**
  - Update unit tests in `crates/dovetail-core/src/research/files.rs` and integration tests in `crates/dovetail-core/tests/research.rs` / `research_tools.rs` that assert `## Sources` precedes `## Report`.
  - Update any affected TUI snapshots in `crates/dovetail-tui/tests/snapshots/` if a finding snapshot exists.

### Done when
- Opening any finding in TUI reading mode or on disk shows the prose body before the sources list.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Slice 2 — Drop built-in visual maps (`dovetail-maps`)

- **Branch:** `dovetail/drop-maps`
- **Depends on:** none
- **ADR:** 0032 §1

### Changes
- **Workspace & scripts:**
  - Delete `crates/dovetail-maps/`.
  - Remove `dovetail-maps` from root `Cargo.toml` (`members` / `workspace.dependencies`), `crates/dovetail-core/Cargo.toml`, `crates/dovetail-mock/Cargo.toml`, `crates/dovetail/Cargo.toml`.
  - Remove `crates/dovetail-maps` from `libs=(...)` in `scripts/check.sh` and remove the `maps_draw` assertion from `scripts/live-checks.sh`.
- **`crates/dovetail-api`:**
  - Remove `src/visual/map/` (types, `MapCommand`, `MapEvent`, `MapApply`) and map fields on `Snapshot` (`maps`).
  - In `src/visual/canvas/`: remove `CardKind::Map` / `RefKind::Map` (keep deserialization/loading resilient to legacy DB rows showing as missing per ADR 0025 §4).
  - Update `tests/features/` coverage tests.
- **`crates/dovetail-tools` & `crates/dovetail` MCP:**
  - Remove `crates/dovetail-tools/src/visual/map.rs`, `Tool::Map`, and `"maps_draw"` / `"draw_map"` entries from `crates/dovetail-tools/src/catalog.rs`, `src/lib.rs`, and `crates/dovetail/src/mcp/schema.rs`.
  - Delete `crates/dovetail/src/paint.rs` (`MapPainter` adapter) and remove its wiring in `crates/dovetail/src/main.rs` / `ARCHITECTURE.md`.
- **`crates/dovetail-core`:**
  - Remove `crates/dovetail-core/src/visual/map.rs` and map dispatch/storage handlers (leave SQLite migration `0012_maps.sql` untouched — migrations never drop historical tables).
  - Remove `"maps_draw"` from allowed tool lists in `src/sessions/launch/mod.rs` and `src/mcp/tools.rs`.
  - Update `crates/dovetail-core/tests/visual.rs`.
- **`crates/dovetail-mock`:**
  - Delete `crates/dovetail-mock/src/maps.rs` and map validation tests in `crates/dovetail-mock/tests/mock.rs`.
- **`crates/dovetail-tui`:**
  - Remove `crates/dovetail-tui/src/canvas/` (map painter, outline, kitty map canvas), `BufferKind::Maps`, `Action::ShowMaps` and map-specific actions, `("maps", ...)` command, `<leader>M` binding, map shelf rendering in `TreeBuffer`, and `maps_draw` redraw prompt in `src/app/mod.rs`.
  - Delete `crates/dovetail-tui/tests/map_canvas.rs`, `tests/maps.rs`, and `tests/snapshots/maps__*.snap`.
- **Docs:**
  - Update `crates/dovetail/ARCHITECTURE.md`, `docs/architecture.md`, `AGENTS.md`, `docs/design-v2.md` to drop `dovetail-maps` and `maps_draw`.

### Done when
- No references to `dovetail-maps` or `maps_draw` remain in `Cargo.toml`, `crates/`, or `scripts/`.
- Existing SQLite databases with a `maps` table open cleanly with zero errors.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Slice 3 — Retire daily journals; keep internal ephemeral handoffs

- **Branch:** `dovetail/retire-daily-journal`
- **Depends on:** none
- **ADR:** 0032 §4

### Changes
- **`crates/dovetail-api`:**
  - Remove `JournalCommand::EndOfDay` (keep `JournalCommand::Handoff` / `FreshSession` — or rename cleanly if appropriate while keeping `JournalState` minimal for in-flight `:handoff` status indicator).
  - Remove `needs_close` / "Close the day?" fields if only used by quit confirmation.
- **`crates/dovetail-core`:**
  - In `crates/dovetail-core/src/agents/journal/mod.rs`:
    - Remove `end_of_day()`, `morning()` day-boundary check, and the `"<Day> wasn't closed; kept that coordinator. :eod to close it."` Needs-you item.
    - Keep `:handoff` / `:fresh` (`handoff_start`) and driver-switch handoff (`switch.rs`), storing ephemeral handoff notes internally under `~/.local/share/dovetail/projects/<id>/` (never in `<working_dir>/.dovetail/`).
    - Simplify `start_coordinator_for_day` (or rename to `start_coordinator`): resume existing coordinator unless `:handoff` / driver switch / `filed_elsewhere` triggers a fresh start.
  - Check `crates/dovetail-core/src/agents/tangents.rs` (`morning_tangents`): ensure `:tangents` triage still works independently without requiring `journal::LastUse` day-close rules.
  - Update `crates/dovetail-core/src/engine/mod.rs` (`Input::CloseDay` → only handoff write) and `src/agents/mod.rs`.
- **`crates/dovetail-mock`:**
  - Remove `:eod` handling in `crates/dovetail-mock/src/world.rs`.
- **`crates/dovetail-tui`:**
  - Remove `Action::EndOfDay`, `("eod", Action::EndOfDay)` in `src/keymap/command.rs`, and the `"Close the day? [y/n/Esc]"` quit prompt overlay in `src/app/` (quitting when idle quits cleanly; quitting during a running turn still confirms as today).
  - Keep `:handoff` (and `:fresh` alias) + status bar indicator while a handoff turn is running.
- **Tests:**
  - Update `crates/dovetail-core/tests/agents.rs`, `crates/dovetail-core/tests/research_projects.rs`, `crates/dovetail-core/tests/tangents.rs`, and `crates/dovetail-tui/tests/working.rs` (plus snapshots).

### Done when
- `:eod` and the "Close the day?" quit prompt are gone.
- `:handoff`, `:fresh`, and driver-switch handoff continue to pass all tests and store state internally under `~/.local/share/dovetail/projects/<id>/`.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Slice 4 — Drop the Worktrees buffer; move slice actions onto slices

- **Branch:** `dovetail/drop-worktrees-buffer`
- **Depends on:** Wave 1 (recommended after Slice 2/3 so `keymap/` and `layout/tabs.rs` merge cleanly)
- **ADR:** 0032 §2

### Changes
- **`crates/dovetail-tui`:**
  - Delete `crates/dovetail-tui/src/buffers/tasks/worktrees.rs` (`WorktreesBuffer`).
  - Remove `BufferKind::Worktrees`, `Action::ShowWorktrees`, `Action::WorktreeOpen`, `("worktrees", ...)`, `<leader>g`, and the `worktrees` tab from `src/layout/tabs.rs`, `src/layout/region.rs`, `src/buffers/mod.rs`, `src/keymap/action.rs`, `src/keymap/command.rs`, `src/keymap/table.rs`, `src/app/mod.rs`, `src/app/focus.rs`.
  - Repurpose / keep slice-level actions on the selected slice in the sidebar tree (and later in Slice 6's Efforts tree):
    - Open selected slice's worktree in `$EDITOR` (`AppCommand::OpenEditor`, lending the terminal via existing `event_loop.rs` machinery).
    - Copy selected slice's worktree path to clipboard.
    - Archive selected slice (existing `AgentCommand::Archive`).
  - Delete `crates/dovetail-tui/tests/worktrees.rs` and `tests/snapshots/worktrees__*.snap`; update `tests/discoverability.rs` and `tests/view_tabs.rs`.
- **`crates/dovetail-core` & `crates/dovetail-api`:**
  - Keep `crates/dovetail-core/src/code/worktree.rs`, `recipe.rs`, worktree hooks, and `AppCommand::OpenEditor` completely intact (slices & custom worktree setup are unchanged).
  - Prune `WorktreeCommand::Refresh` / `WorktreeEvent::Listed` and `crates/dovetail-core/src/code/worktree_info.rs` if no other view or tool consumes them (confirm with `rg` before removing).

### Done when
- The Worktrees tab/buffer is gone; slices and their worktree setup hooks work identically.
- Opening a slice's worktree in `$EDITOR`, copying its path, and archiving it still work from the selected slice.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Slice 5 — Project `working_dir`, `.dovetail/research/`, and `.git/info/exclude`

- **Branch:** `dovetail/project-working-dir`
- **Depends on:** none (can run in Wave 1 in parallel with Slices 1–3; rebase on `main` if Slice 1 touches `research/files.rs`)
- **ADR:** 0031

### Changes
- **Registry migration `0006` (`crates/dovetail-core/src/storage/migrations/registry/0006_working_dir.sql`):**
  - Rebuild `projects` adding `working_dir TEXT UNIQUE` (nullable).
  - Copy any `repos` row where `git_common_dir IS NULL` into its project's `working_dir` (when `working_dir IS NULL`) and delete those non-git rows from `repos`.
  - Rebuild `repos` with `git_common_dir TEXT NOT NULL UNIQUE` so `repos` holds git repositories only.
  - Wire migration `0006` in `crates/dovetail-core/src/storage/mod.rs`.
- **`crates/dovetail-api/src/tracking/project/`:**
  - Add `#[serde(default)] pub working_dir: Option<PathBuf>` to `ProjectSummary` (`mod.rs`).
  - Add `#[serde(default)] pub working_dir: Option<PathBuf>` to `ProjectCommand::Create` (`command.rs`).
  - Add `ProjectCommand::SetWorkingDir { id: ProjectId, path: Option<PathBuf> }` (`command.rs`).
- **`crates/dovetail-core/src/storage/registry.rs` & `src/tracking/projects.rs`:**
  - Add `pub working_dir: Option<PathBuf>` to `Project`; make `Repo.git_common_dir: PathBuf` (non-optional) and `NewRepo.git_common_dir: PathBuf`.
  - Add `registry::set_working_dir(conn, id, path)` enforcing uniqueness (clear `DbError::Refused` message naming the owning project if taken) and `registry::find_by_working_dir`.
  - Update `Project::home(&self, paths: &Paths) -> PathBuf` to return `self.working_dir.clone().unwrap_or_else(|| paths.project_home(&self.id))`.
  - Update `projects::locate(db, dir)`:
    - Match both `repos` (by `git_common_dir`) and `projects.working_dir` (exact or ancestor directory).
    - When both a `working_dir` and a nested `repo` match (e.g. a repo inside `~/Work/SSGIT/` belonging to another project), pick the **most-specific path** (deepest path component count).
  - Add `ensure_git_exclude(dir: &Path)` helper: if `projects::identify(dir)` succeeds, idempotently append `.dovetail/` to `<git_common_dir>/info/exclude` (creating `info/` if needed; never touching `.gitignore`).
- **`crates/dovetail-core/src/tracking/project_admin.rs` & `registration.rs`:**
  - Add `ProjectOp::SetWorkingDir { id: ProjectId, path: Option<PathBuf> }` and thread `working_dir` through `ProjectOp::Create`.
  - When setting a custom `working_dir`:
    - Expand leading `~`, auto-create the directory (`std::fs::create_dir_all`) if missing, canonicalize, check uniqueness, persist in `registry.db`, and call `ensure_git_exclude` if inside git.
  - Update `ProjectState::attached(&self, paths: &Paths)`:
    - Return every repo path **not equal to and not inside** `coordinator_folder(paths)` (canonicalized comparison), so Setup 2 (parent folder) and Setup 3 (repo root) never pass duplicate `--add-dir` flags.
  - Update `Core::open_project_changed`:
    - Detect `old.working_dir != new.working_dir`:
      - Trigger coordinator restart via existing `reattach_coordinator` / `filed_elsewhere` fresh-start flow (idle at once, or after turn ends) seeded with handoff + open tasks.
      - Rebuild research files into the new research root from `state.db` (`research::files::rebuild` across tasks with research).
      - Post an Activity note naming the previous folder (`old_dir`) so the user knows where any personal files remain untouched.
  - Update `Core::register_project` (ADR 0005 `:project add` in a non-git folder): registers a project with `working_dir = Some(dir)` and `0` repos (for a git folder, registers with `working_dir = None` and `1` repo, matching ADR 0031 §1 opt-in default).
- **Startup missing-dir guard (`crates/dovetail-core/src/engine/startup.rs`):**
  - When opening a registered project whose `working_dir` is `Some(path)` and `!path.exists()`, refuse to silently create an empty directory — surface a clear error (`ProjectError::MissingWorkingDir(path)`) so the user can fix or clear it.
- **Research root (`crates/dovetail-core/src/research/files.rs` & `src/research/mod.rs`):**
  - Update `files::root` and `research::root_of` precedence:
    1. Explicit `recipe.research_dir` (absolute, or relative to first repo — or `working_dir` when no repos).
    2. `<working_dir>/.dovetail/research` when `project.working_dir` is `Some(wd)` (calling `ensure_git_exclude(wd)` before writing if inside git).
    3. `<data>/projects/<id>/research` when `project.working_dir` is `None`.
- **TUI commands (`crates/dovetail-tui/src/keymap/command.rs`, `src/app/projects.rs`):**
  - Add `:project dir <path>` (`Action::SetWorkingDir`) and `:project dir --clear` (resets to internal `home/`).
  - Show `working_dir` (when custom) in the project switcher / Home list.
- **Tests (`crates/dovetail-core/tests/tracking.rs`, `research.rs`, `sessions.rs`):**
  - Migration `0006`: upgrades v5 registry DB, moves `git_common_dir NULL` repo rows into `projects.working_dir`, keeps git repos intact.
  - All 3 folder setups (standalone, parent containing repo, repo root) verify `spec.cwd` and deduplicated `spec.add_dirs`.
  - `.git/info/exclude` gets `.dovetail/` idempotently and `.gitignore` is untouched.
  - `projects::locate` matches `working_dir` + subfolders, and prefers a nested repo belonging to another project.
  - `SetWorkingDir`: auto-creates non-existent dir, refuses duplicate across projects, restarts coordinator with fresh seed, rebuilds `.dovetail/research/` from `state.db`, leaves old folder untouched, and errors on open if a configured `working_dir` disappeared externally.

### Done when
- All three setups work end to end; `working_dir` is opt-in and defaults to internal `home/`.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Slice 6 — Replace Kanban Board with full-screen `Efforts → Tasks → Agents` tree buffer

- **Branch:** `dovetail/efforts-tree-buffer`
- **Depends on:** Slice 4 (clean `layout/tabs.rs` and `buffers/tasks/`)
- **ADR:** 0032 §3

### Changes
- **`crates/dovetail-tui/src/buffers/tasks/`:**
  - Delete `board.rs` (`BoardBuffer`, `COLUMNS`).
  - Add `efforts_tree.rs` (`EffortsTreeBuffer`) implementing `Buffer`:
    - Reads `snap.efforts`, `snap.tasks`, `snap.agents`, `snap.inbox` (already populated in `dovetail_api::Snapshot`).
    - Row hierarchy:
      - **Effort row** (`EffortId`): expand/collapse chevron, title, kind badge (`feature`/`fix`/`cleanup`/`research`/`experiment`), status, goal/question summary, acceptance criteria progress (`met/total`), running-slice count; `UNSORTED_EFFORT` last (hidden when empty).
      - **Task row** (`TaskId`): status glyph/word (`todo` / `in progress` / `review` / `done`), `#id`, title, needs-you marker, drift indicator when `criterion_id` is `None` on a non-Unsorted effort with criteria, research summary badge.
      - **Agent row** (`AgentId`): kind (`slice` / `subagent`), live working indicator, repo name + branch, cost/context, expandable to-do items.
    - Full-width responsive columns (uses the main region's full width cleanly at 80–200+ cols).
    - Actions on focused row:
      - `Enter`: open agent conversation (on agent), open task detail (on task), toggle fold (on effort).
      - `h`/`l` or `Space`: collapse/expand effort, task, or agent.
      - `c` / `a` / `s` etc.: task status/create/archive actions plus slice worktree actions (`e` open in `$EDITOR`, `y` copy worktree path).
- **Wiring (`crates/dovetail-tui/src/`):**
  - Replace `BufferKind::Board` → `BufferKind::Efforts`, `Action::ShowBoard` → `Action::ShowEfforts`, `("board", ...)` → `("efforts", ...)`, and the `board` tab → `efforts` tab in `layout/tabs.rs`, `layout/region.rs`, `buffers/mod.rs`, `keymap/action.rs`, `keymap/command.rs`, `keymap/table.rs`, `app/mod.rs`, `app/focus.rs`.
  - Update `crates/dovetail-mock/src/world.rs` so mock data seeds 2–3 realistic efforts (plus tasks and slices) for snapshot tests and `scripts/dev.sh --mock`.
- **Tests:**
  - Replace board tests/snapshots with `crates/dovetail-tui/tests/efforts_tree.rs` covering fold/unfold, cursor stability across live updates, 80/120/200-column snapshots, `UNSORTED_EFFORT` hiding when empty, and jumping from an agent row into its conversation.
  - Update `crates/dovetail-tui/tests/keymap` / `help.rs` / `view_tabs.rs`.

### Done when
- Kanban `BoardBuffer` is completely removed.
- Full-screen `Efforts → Tasks → Agents` tree buffer opens from the tab bar and `:efforts`, renders cleanly at 80–200 columns, and navigates tasks/slices smoothly.
- `CARGO_BUILD_JOBS=2 scripts/check.sh` passes.

---

## Final doc sync (after Slice 6 lands, or alongside each slice)

- Update `AGENTS.md`, `docs/design-v2.md`, `docs/architecture.md`, and `README.md` so no top-level doc still mentions `dovetail-maps`, the Worktrees tab, the Kanban board, daily journals, or "projects are never tied to a folder".
- Keep `docs/design.md` untouched (frozen v1 baseline).

---

## Risks and open questions

### Risks
1. **Merge noise in `dovetail-tui` keymap/tabs:** Slices 2, 3, 4 and 6 all touch `keymap/action.rs`, `keymap/command.rs`, `keymap/table.rs`, and `layout/tabs.rs`. Keeping Slices 4 and 6 in Wave 2 (rebased after Wave 1 merges) avoids repeat conflict resolution.
2. **Legacy `maps` / `map` cards in existing user `state.db`:** Dropping `dovetail-maps` must not break opening existing databases that already ran `0012_maps.sql` or have `cards` rows with `ref_kind = 'map'`. Leave migration `0012_maps.sql` in place and ensure canvas card decoding handles unknown `ref_kind` gracefully.
3. **Symlinks & path canonicalization in `working_dir`:** Comparing `repo.path` against `working_dir` for `--add-dir` deduplication and `projects::locate` nesting must canonicalize both sides so symlinks (e.g. `/var` → `/private/var` or symlinked home dirs) don't cause false mismatches.
4. **Tangents morning triage coupling:** `crates/dovetail-core/src/agents/tangents.rs` currently calls `morning_tangents(last_used)` using `journal::LastUse`. Slice 3 must decouple that cleanly without breaking `:tangents` or existing tangent tests.

### Open questions (small UX decisions to confirm before Slices 4–6)
1. **Keybinding for the full-screen Efforts tree (Slice 6):** Keep `<leader>b` (muscle memory from Board) or switch to `<leader>e` (for Efforts)?
2. **Command syntax for setting `working_dir` (Slice 5):** Are `:project dir <path>` and `:project dir --clear` (plus showing current `working_dir` on bare `:project dir`) good, or do you prefer another subcommand name (e.g. `:project cd` or `:project workdir`)?
3. **Slice worktree actions after dropping Worktrees buffer (Slice 4):** On a selected slice row in the tree, are `e` (open worktree in `$EDITOR`) and `y` (copy worktree path) the keys you want, or should those be `:` commands only?
