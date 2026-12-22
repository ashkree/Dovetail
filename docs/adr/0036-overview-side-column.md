# One overview in the side column

**Status: Accepted.** Decided with the user through the coordinator for task #69 (decisions #100–#105, 2026-12-22).

Supersedes **ADR 0008** (inbox over tree in the side column). Refines **ADR 0035** on the sidebar tree, which this removes. The conversation full height on the left, the side column's width rule and Layout B's regions (`SideTop`, `SideBottom`, `Main`) stay as they were.

Why: the inbox list and the task tree split the column into two lists to scan, and neither said what was running, what waited for a slot or which efforts sat idle. One list ordered by what wants the user first reads faster.

## Decision

- The side column shows one buffer, the **overview** (`BufferKind::Overview`, pane title `overview`), with four sections, each hidden when empty and headed with its count:
  - **Needs you**: inbox items and claimed criteria together, newest first. Line one is the item's short `title`, which every raising tool now requires (migrations 0025 and 0026); when there is none, it falls back to the summary's first sentence. It wraps to two lines and is cut with `…` only past them. Line two is the kind and who it is from. No age.
  - **Running now**: slices and effort leads that are working, setting up, waiting on the user or have just finished a turn, grouped by effort (Unsorted last), with elapsed time and model. The coordinator's background subagents are one row, `coordinator: N helpers running`. A narrow panel drops the model first, then the elapsed time.
  - **Queued**: slices waiting under `max_slices` (the snapshot's `slice_queue`), then Now-bucket tasks nobody has started.
  - **Idle**: open efforts with nothing running, with criteria progress, plus Unsorted's leftover tasks as one line. A batch-state badge (task #68) hooks in here.
- One cursor runs through the list; `Tab`/`Shift-Tab` jump between sections. `Enter` acts by row kind:
  - an item opens its detail;
  - an agent opens its chat in the main region;
  - an effort heading folds;
  - a queued task opens its task detail.
  `o` opens a row's effort, `s` starts a slice on a queued task, and the inbox answer keys work on Needs you.
- The sidebar tree and the inbox list are deleted, with no toggle. The full board is the efforts tree (`<leader>e`). Finished and archived work leaves the overview.
- The overview has the whole column. `SideBottom` exists only while the side panel of side chats (`<leader>?`, ADR 0011) is open below it.
- Focus starts on the conversation.

## Consequences

- "Side panel" keeps meaning the side-chats pane (GLOSSARY); the new list is the **overview**.
- `docs/screens/` and the ASCII sketches still show the old stacking; they are reference only.
