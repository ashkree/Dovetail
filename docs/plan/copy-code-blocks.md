# Plan: Copy control on code blocks (task #45)

## Context

Code blocks and commands in agent replies wrap to the reading column with a two-space leading indent (`  `) and a dim continuation mark (`  ↳ `). Copying directly from the terminal drags in those indents and wrap marks, breaking multi-line commands and snippets.

Decision #83 settles the scope for this slice:
- **Keyboard-only first:** implement keyboard navigation (`]c` / `[c`) and copy (`y`) on code blocks in conversation views (`Conversation`, `SidePanel`, `Ask`).
- **Hold off on `EnableMouseCapture`:** do not enable terminal mouse capture, so native terminal selection and scrollback stay intact. Each code block's header line index (`header_line`) and `[copy]` badge leave the seam for a future click target if mouse support is added later.

## 1. Markdown renderer (`crates/dovetail-tui/src/render/markdown.rs`)

- Add `pub const COPY_BADGE: &str = "[copy]";`.
- Add `pub struct CodeBlock`:
  - `pub lang: Option<String>` — fenced info string (trimmed), or `None` for unlabelled/indented code blocks.
  - `pub raw: String` — exact raw text captured from `TagEnd::CodeBlock` via `code.trim_end_matches('\n')`, with zero fences, zero `CODE_INDENT`, and zero `  ↳ ` wrap marks.
  - `pub header_line: usize` — line index of the block's top header row.
  - `pub start_line: usize` — first line index of the code body (inclusive).
  - `pub end_line: usize` — one past the last line index of the code body (exclusive).
- Add `pub struct Rendered { pub lines: Vec<Line<'static>>, pub code_blocks: Vec<CodeBlock> }`.
- Add `pub fn render_with_blocks(text: &str, width: usize, theme: &Theme) -> Rendered`, keeping `pub fn render(text: &str, width: usize, theme: &Theme) -> Vec<Line<'static>>` as a thin wrapper calling it.
- Always emit a subtle dim header line at the top of every fenced or indented code block: `rust  [copy]` when a language label is present (truncating or dropping the language label if needed to stay within the available column width), or `[copy]` when unlabelled, with `[copy]` as its own `Span` so the conversation view can highlight it cleanly.
- Clamp `start_line` / `end_line` to `out.len()` in `finish()` after trailing blank lines are stripped (handles an empty code block at the end of an entry).

## 2. Transcript (`crates/dovetail-tui/src/render/transcript.rs`)

- Add `pub struct TranscriptCodeBlock { pub entry: EntryId, pub lang: Option<String>, pub raw: String, pub header_line: usize, pub start_line: usize, pub end_line: usize }`.
- Add `pub code_blocks: Vec<TranscriptCodeBlock>` to `Transcript`.
- Extend `Cache` (`Cached`) to hold `markdown::Rendered` (both `lines` and `code_blocks`) per entry so finished replies are parsed once.
- In `build`, offset each entry's code blocks by the entry's starting line index in `Transcript::lines`:
  - **Folded turns:** skipped entries produce no code blocks, so their blocks are dropped.
  - **`fold_long`:** drop blocks whose `header_line >= kept` and clamp `start_line`/`end_line` to `kept` for blocks that straddle the truncation cut (keeping their full `raw` text intact for copying).

## 3. Conversation view (`crates/dovetail-tui/src/buffers/chat/conversation.rs`)

- Add `code_blocks: Vec<TranscriptCodeBlock>` to `Layout`. When the `"↑ older history · …"` banner is inserted at index 0, shift every block's `header_line`, `start_line`, and `end_line` by `+1`.
- Add `selected_block: Option<usize>` to `AgentView`:
  - Cleared on manual scroll/movement (`MoveDown`, `MoveUp`, `GoTop`, `GoBottom`, `PageDown`, `PageUp`, `NextTurn`, `PrevTurn`, `goto_row`), fold/unfold, older-history arrival, and agent switch (`show` / `clear`).
  - Cleared in `render` if out of range of the current `code_blocks`.
- Highlight the selected block's `[copy]` badge on its `header_line` with `theme.accent().patch(theme.selected())` (leaving all other cells transparent).
- Handle `Action::NextCodeBlock` (`]c`) and `Action::PrevCodeBlock` (`[c`):
  - If there are no code blocks, emit `Effect::Note("no code blocks in this conversation")`.
  - Otherwise step cyclically through `code_blocks` (starting from the first block at/after `top` for `]c`, or the last block above the viewport bottom for `[c`, when nothing is selected), scroll the selected block into view by reusing `buffers::scroll_to`, and emit a status note (`code block i/N (lang) · y to copy`).
- Handle `Action::CopyCodeBlock` (`y`):
  - If `selected_block` is set, copy that block; otherwise pick the last code block intersecting the viewport (`end_line > top && header_line < top + page`); otherwise fall back to the last code block in the transcript.
  - Emit `Effect::Command(Command::App(AppCommand::Copy { text }))` and `Effect::Note(format!("copied {n} line(s)"))` (singular/plural), or `Effect::Note("no code blocks to copy")` when there are none.
- `SidePanelBuffer` and `AskBuffer` already wrap `ConversationBuffer` and forward unhandled actions to it, so they inherit code-block selection and copy automatically.

## 4. Keymap & discoverability (`crates/dovetail-tui/src/keymap/`)

- `action.rs`: add `Action::NextCodeBlock`, `Action::PrevCodeBlock`, `Action::CopyCodeBlock` under `Group::Chat`.
- `table.rs`: bind `]c` (`NextCodeBlock`), `[c` (`PrevCodeBlock`), and `y` (`CopyCodeBlock`) in Normal mode for `CONVERSATION`, `SIDE_PANEL`, and `ASK`.
- `command.rs`: add `("copy-code", Action::CopyCodeBlock)` so the command palette can invoke it; in `app/mod.rs`, show a note when `:copy-code` is run in a non-conversation buffer.
- `help.rs`: verify `]`/`[` continuations and `:keys` discoverability; update affected insta snapshots.

## 5. Verification

- Unit tests in `render/markdown.rs`, `render/transcript.rs`, `keymap/table.rs`, `keymap/help.rs`.
- Integration tests in `crates/dovetail-tui/tests/conversation.rs`:
  - Exact raw extraction (no fences, no indent, no `  ↳ ` wrap marks on wrapped lines).
  - `]c` / `[c` cycling, badge highlighting, and scrolling in long conversations.
  - `y` copying selected block, last visible block, fallback to last block when none visible, and note when no code blocks exist.
  - Older-history banner `+1` index shift.
  - Folded turns dropping hidden blocks and `fold_long` clamping.
  - Works in `SidePanel` and `Ask` as well.
- Update affected insta snapshots and run `./scripts/check.sh`.

## Risks and open questions

- Existing conversation and markdown tests assert exact rendered lines for code blocks; adding `[copy]` headers updates those assertions and the three `conversation__reading_at_*` snapshots plus the `:keys` count snapshot (`discoverability__keys_*`).
- Mouse click targets on `[copy]` remain parked until mouse capture is revisited (Decision #83).
