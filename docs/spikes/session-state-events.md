# Spike: does Claude Code say when it is idle?

Task #62 (a coordinator stuck on "working" after its turn ended). Run 2026-12-21 with Claude Code 2.1.351, haiku, in a scratch git repo under `/tmp`. Scripts: `spikes/session-state-events/` (run each from a scratch repo; each writes `<name>.ndjson`).

## Result: yes, with `CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1`

With the variable set, a stream-json session writes `{"type":"system","subtype":"session_state_changed","state":"running"|"idle", …}` (`requires_action` exists too, for a turn waiting on an answer). Dovetail sets the variable on every claude launch.

| Case | What the stream showed |
| --- | --- |
| plain turn | `running`, `init`, echo, assistant, `result`, `idle` |
| second input sent during a foreground tool (`folded-mid-turn.sh`) | echoed after the tool result, inside the same turn; one `result`, then `idle` |
| input sent mid-turn, then interrupt (`interrupt-queued.sh`) | `control_response`, a non-replay `[Request interrupted by user for tool use]` line, `result` `error_during_execution`, then `init`, the queued input's echo, its turn, `result`, `idle`. No `idle` between the two results |
| background task left after the reply (`background.sh`) | `result`, then `idle` at once with the task still running; when it ends: `task_notification` `completed`, `background_tasks_changed` `[]`, then a turn Claude Code starts itself (`running` … `idle`) |
| background task killed with SIGKILL (`background-killed.sh`, an OOM kill's signal) | `task_notification` `failed`, `background_tasks_changed` `[]`, then a self-started turn as above |

## What Dovetail does with it

- `idle` ends the session's work: the turn is over, nothing is queued (any input never echoed, such as one an interrupt dropped, is forgotten), and the finished-turn item is raised then (unless background tasks remain). A `result` alone no longer decides it once states are seen.
- `running` / `requires_action` mark a turn open.
- Streams without the event (agy, older Claude Code) keep the input count of stream rule 2.
- Background tasks are tracked by id, and a terminal `task_notification` removes its task even if no list follows.
- An interrupt is given up on (the turn ends, "Interrupted (the session did not confirm it)") after 15 s with no `result` and no line from the stream (`state::TurnTimeouts::interrupt`, counted from the later of the interrupt and the last line). Claude Code answers once the tool it is in gives way, which a long tool call can delay; a session still writing is never given up on, and any later line of the turn (text, a tool, a result) shows it working again until its `idle`.
- An `idle` read while an input sent since the last `result` or `running` is pending was written before Claude Code read that input: it neither drops the input nor raises a finished-turn item.
- When the last background task ends with no turn running, the work ends (finished-turn item) if Claude Code has not started a turn within 5 s (`state::TurnTimeouts::background_grace`).

### Final rules (second fix pass, 2026-12-22)

- Only a turn given up on can be revived. `abandon()` sets a flag; while it is set, a main-session text, assistant or tool line, or a late `result`, turns running back on. Any `idle` or `running` clears it. After a plain `idle`, late lines and stray `result`s change nothing (no further `idle` would come to end them).
- Subagent lines (`parent_tool_use_id` set) never touch the parent's turn state.
- An input sent while the session is idle, or followed by a stale `idle`, waits for Claude Code to take it up (`running` or a `result`). If the stream is quiet for 10 s (`state::TurnTimeouts::input_pickup`) without that, the input is taken as dropped and the session goes idle; the turn before it gets its finished-turn item then.
