# Plan: run shell commands with `!` prefix (task #44)

Spec: `docs/feature-requests.md` ("Run a command with `!`") and Decision #82 (CWD resolution).

Typing `!<command>` in a conversation's chat bar runs `<command>` locally with `sh -c`, displays the command and its output inline in the conversation without waking the agent, and prepends the result to the agent's next prompt so the agent sees what ran.

## 1. Plain-data API (`crates/dovetail-api`)

- `src/agents/conversation/command.rs`: add `ConversationCommand::RunShell { agent: AgentId, command: String }`.
- `src/agents/conversation/mod.rs`: add `EntryKind::Shell`. No SQL migration is needed because `conversation_entries.kind` is an unconstrained `TEXT` column serialized via serde (`"shell"`).

## 2. Core (`crates/dovetail-core`)

- New module `src/agents/shell.rs`:
  - Constants (single source of truth for both enforcement and user-facing badges):
    - `SHELL_TIMEOUT_SECS = 30` (`SHELL_TIMEOUT = Duration::from_secs(30)`)
    - `SHELL_MAX_OUTPUT_KIB = 64` (`SHELL_MAX_OUTPUT_BYTES = 64 * 1024`)
  - `ShellResult`: holds `command`, `cwd`, `output`, `exit_code`, `signal`, `timed_out`, `truncated`, `spawn_error`, plus `timeout_secs` and `max_output_kib` (so tests with short timeouts or small caps format accurately).
  - `running_entry_text(command)`: `"$ <cmd>\n(running…)"` (collapsing newlines in `<cmd>` to ` ↵ ` for line 0).
  - `ShellResult::entry_text(&self)`: `"$ <cmd>"` header, output body (or `(no output)` when empty with exit 0 and not truncated), and optional status badge footer (`[exit N]`, `[killed by signal N]`, `[timed out after 30s]`, `[truncated at 64 KiB]`, `[failed to run: …]`).
  - `ShellResult::prompt_xml(&self)`: formats `<shell_command cwd="..." exit="...">...</shell_command>` (with XML-escaped attributes and `truncated="true"` when truncated).
  - `run(command, cwd, timeout, max_bytes)`: spawns `tokio::process::Command::new("sh").arg("-c").arg(&command)` with `stdin(Stdio::null())`, piped stdout + stderr, `.process_group(0)`, and `.kill_on_drop(true)`. Drains stdout and stderr concurrently into one capped buffer (discarding past `max_bytes` so the child never blocks on a full pipe), kills the entire process group via `rustix::process::kill_process_group` on timeout, and always reaps the child with `child.wait().await`.
- `src/agents/mod.rs`:
  - Add `pending_shell: HashMap<AgentId, Vec<shell::ShellResult>>` to `AgentState`.
  - Handle `ConversationCommand::RunShell { agent, command }` in `Core::handle_conversation_command`:
    - Validate that `agent` exists and `command.trim()` is non-empty.
    - Resolve CWD per **Decision #82** (`Core::shell_cwd`):
      - **Slice**: the slice's worktree (`Core::session_cwd`).
      - **Coordinator / EffortLead / SideChat**: if the project has exactly one git repo (`!repo.is_folder()`), use that repo's root path; for multi-repo or non-git/research projects, fall back to `Core::session_cwd` (the coordinator folder, creating the internal `home/` directory if needed).
      - Other agent kinds (`Tangent`, `Ask`, `Subagent`): `Core::session_cwd`.
    - Immediately append a placeholder `EntryKind::Shell` entry (`$ <cmd>\n(running…)`) and spawn the async runner.
  - Add `Core::on_shell_finished` to update the entry text via `self.set_entry_text(...)` (persisting to SQLite and emitting `ConversationEvent::Appended`) and push the `ShellResult` onto `self.agents.pending_shell`.
- `src/engine/mod.rs`:
  - Add `Input::ShellFinished { agent: AgentId, entry: EntryId, result: crate::agents::shell::ShellResult }` and dispatch it to `self.on_shell_finished`.
- `src/sessions/mod.rs`:
  - In `Core::prompt`: peek `self.agents.pending_shell.get(id)` and prepend `<shell_command ...>...</shell_command>` blocks to `input.text` sent to the driver while keeping `shown_text` (and `chat_answers_questions`) as the user's raw prompt. Remove the agent's `pending_shell` entries once `send_input` succeeds.
- `src/agents/journal/mod.rs`, `src/agents/slice.rs`, `src/sessions/subagent.rs`:
  - Clear `self.agents.pending_shell.remove(id)` on `:fresh`, `:handoff`, driver switch, working-dir restart, and agent removal.
- `src/tracking/efforts.rs`:
  - Tag `EntryKind::Shell` with the agent's current effort tag in `Core::entry_tag`, matching `User`/`Assistant`/`ToolSummary`.

## 3. TUI (`crates/dovetail-tui`)

- `src/app/mod.rs` (`App::input_key`):
  - Alongside `slash::intercept(text)`, intercept `text.strip_prefix('!')`.
  - Bare `!` (empty trimmed command) restores the draft via `keep_draft`, keeps Insert mode, and sets a note.
  - Otherwise send `Command::Conversation(ConversationCommand::RunShell { agent, command })`, warn in `self.note` if image attachments were dropped, and leave Insert mode (`!chatting`).
- `src/input/chat.rs` (`ChatInput::render`):
  - When the draft starts with `!` (ignoring leading whitespace), render row 0's prompt prefix as `$ ` in bold `theme.needs_you` instead of `› ` in `theme.accent()`.
- `src/render/markdown.rs` & `src/render/transcript.rs`:
  - Extract `wrap_code_lines` from `markdown.rs` (wrapping verbatim with `  ` / `  ↳ `) and reuse it for `EntryKind::Shell` output.
  - Add `Speaker::Shell` (`── Shell · HH:MM ────`) so shell entries do not appear under the agent's header and do not dim the preceding turn.
  - Render `EntryKind::Shell` with a wrapped `$ <cmd>` header, wrapped code-styled output (folded with `fold_long` when longer than `MAX_ENTRY_LINES`), and styled running/no-output/status badges (`theme.error` for non-zero exit/timeout/failure, `theme.needs_you` for truncation).

## 4. Mock core (`crates/dovetail-mock`)

- `src/lib.rs`: handle `ConversationCommand::RunShell { agent, command }` by appending a deterministic `EntryKind::Shell` entry without waking the agent (or failing if the agent does not exist).

## 5. Verification

- API tests: `ConversationCommand::RunShell` and `EntryKind::Shell` serde round-trips.
- Core unit + integration tests: CWD resolution (slice worktree, single-repo coordinator, multi-repo coordinator, non-git/research coordinator), command execution (stdout + stderr, non-zero exit, timeout with process-group kill, output truncation at cap), `pending_shell` XML injection into `Core::prompt` (keeping `shown_text` raw), and clearing `pending_shell` on `:fresh` and `:handoff`.
- TUI unit + integration tests: `!` interception (including bare `!` refusal and dropped-attachment warning), shell-mode accent on row 0 of `ChatInput`, `EntryKind::Shell` transcript rendering (header, output wrapping, exit/timeout/truncated badges, long-output folding), and mock core integration.
- Run `./scripts/check.sh`.

## Risks & open questions

- **Multi-line `!` commands:** newlines in the command header line are collapsed to ` ↵ ` for display while `sh -c` receives the exact command text.
- **Background children holding pipes open:** wrapping both `child.wait()` and pipe draining inside the 30s timeout ensures a lingering grandchild is killed with the process group rather than hanging the task indefinitely.
- **Shell entry speaker & folding:** rendering `EntryKind::Shell` under `── Shell · HH:MM ──` without starting a new turn keeps the preceding agent reply bright while clearly distinguishing user-run shell commands from agent replies.
