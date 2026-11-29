# Prune maps, the worktree buffer, the kanban board and daily journals; replace the board with a full-screen efforts tree

**Status: Accepted.** Grilled with the user and approved in the session of 2026-11-29.

Supersedes:
- **Decision 23** (visual maps, `dovetail-maps`, `maps_draw`) and **ADR 0025** point 7 (`map` card kind on canvases);
- **Decision 16** on the **Board** (kanban columns) and **Worktree view** (dedicated buffer/tab);
- **Decision 17** and **ADR 0012** on the **daily journal** (`journal/YYYY-MM-DD.md`), morning review and "Close the day?" quit prompt (keeping `:handoff` and driver-switch handoff as internal ephemeral state).

Refines **ADR 0015 / ADR 0018** on research findings rendering (finding text before sources).

Why: Daily use of Dovetail is centred on **plain chat**, **research reports**, and **parallel coding slices** (which keep the coordinator free). Several v1/v2 views and subsystems carry real maintenance and UI weight without earning their keep:
- External **Excalidraw MCP** already handles diagramming better than a bespoke Rust diagram layout engine (`dovetail-maps`).
- The **Worktrees buffer** is never visited; slices and worktree recipes stay valuable, the dedicated tab does not.
- A multi-column **Kanban board** fights the terminal; a full-screen tree of `Efforts → Tasks → Agents` fits keyboard navigation and the v2 hierarchy.
- **Daily journals** were only ever used to carry handoff context across context fills, driver switches and fresh starts — not as a permanent diary.
- **Research findings** were underused largely because a long list of sources appeared before the readable finding text.

## Decision

**1. Drop built-in visual maps completely.**
- Remove the `dovetail-maps` crate, the `maps_draw` MCP tool, Kitty-image map rendering, the TUI Maps buffer and map shelf, and the `map` card kind from canvases.
- Existing `maps` rows in `state.db` are left untouched (migrations never destroy existing data), and any stale `map` canvas cards show as missing per ADR 0025 point 4.
- Diagramming is left to external MCP tools such as Excalidraw MCP (and standard formats like Mermaid/SVG on the reader page later).

**2. Keep slices and worktrees; drop the dedicated Worktrees buffer/tab.**
- Coding work continues to run in Dovetail-managed slice worktrees with `recipe.toml` setup hooks so the coordinator stays free while multiple slices run in parallel.
- Remove the dedicated Worktrees buffer/tab (`:worktrees` / `WorktreesBuffer`).
- Useful slice-level worktree actions (open worktree in `$EDITOR`, copy worktree path, archive slice) belong on the slice itself (in the tree / switcher / `:` commands), not in a separate screen.

**3. Replace the Kanban Board with a full-screen `Efforts → Tasks → Agents` tree buffer.**
- Drop the Kanban Board concept and `BoardBuffer` completely.
- Replace it with a full-screen **Efforts tree buffer** — an expanded, full-width version of the sidebar's `Efforts → Tasks → Agents` tree, giving room for effort goals/criteria, task status, and running slices/subagents.

**4. Retire daily journals; keep handoffs as internal, ephemeral state.**
- Retire the "daily journal" / "morning review" concept, the `:eod` command, and the "Close the day?" prompt on quit.
- Keep **`:handoff`** (fresh coordinator on context fill or by hand) and **driver-switch handoffs** as internal, ephemeral Dovetail state under `~/.local/share/dovetail/projects/<id>/` (never written into `<working_dir>/.dovetail/`).
- Ongoing cross-session context transitions to v2's per-effort **"Where was I" cards** (`docs/design-v2.md` §4).

**5. Keep findings and decision logs; render finding text before sources.**
- Both findings/sources (backing evidence for research reports) and decision logs stay for now.
- Finding markdown and TUI reading views show the **readable finding body first**, with the **sources list at the bottom** instead of burying the text beneath dozens of sources.

## Alternatives rejected

- **Drop worktrees/slices and let the coordinator edit code directly.** Ties up the coordinator during coding and breaks parallel multi-slice work, which the user relies on.
- **Keep `dovetail-maps` dormant "just in case".** Carries a whole workspace crate, layout/render code, MCP schema and UI surface for a solved problem.
- **Keep the Kanban Board for the web page later.** The user explicitly wants an expanded `Efforts → Tasks → Agents` tree rather than a kanban board.
- **Mirror `journal/` into `<working_dir>/.dovetail/journal/`.** Journals are meant to expire after handing off context; surfacing ephemeral handoffs inside user folders adds clutter without value.
- **Drop findings and decision logs now.** Findings power research reports under the hood (context isolation), and fixing their readability (text before sources) addresses the main reason findings went unread.

## Consequences

- **Workspace cleanup:** `crates/dovetail-maps` leaves the Cargo workspace, along with its API types, MCP tool, core handlers, and TUI buffer/tests (a significant cut in code, dependencies and compile time).
- **TUI declutter:** the Worktrees, Maps and Board tabs/buffers are removed; the Efforts full-screen tree buffer takes the Board's place alongside the v2 Efforts work (ADR 0030 §7).
- **Handoff simplification:** `journal` code in `dovetail-core` shrinks to internal handoff/fresh-start/driver-switch plumbing (no `:eod` or quit-close prompt).
- **Findings readability:** `research::files` and the TUI research reader reorder finding sections so prose comes first and sources follow at the end.
- **Docs to update:** `AGENTS.md`, `docs/design-v2.md`, `docs/architecture.md` and `GLOSSARY.md` drop maps, the worktree buffer, the kanban board and daily journals.
