# Logging and usage

**Status:** approved by the user on 2026-12-25 ("Start the build for it"). All three steps are on `main`. Still to try with the user: reading the report on their own data. The five choices below are the user's too ("go with your picks for logging").

**Goal:** answer "what is eating my Claude and Gemini limits?", and show what went wrong and which features get used, without digging through files.

| Choice | Decided |
|---|---|
| What it answers first | What uses up the Claude and Gemini limits |
| Where it is shown | A page in the GUI later; a `dovetail usage` command until then. Nothing in the status bar |
| What is saved | Numbers and names only, never message text. Each computer keeps its own |
| How long | Usage for good, problems for 30 days |
| When | Recording starts now, before the GUI |

**Not in this plan:** the GUI page, any new TUI screen, budgets or alerts, sending anything anywhere, and usage from before recording starts or from outside Dovetail.

## What the user gets

```
$ dovetail usage                          (made-up numbers)
Last 7 days, this computer

Claude     5-hour limit 41% used · weekly 63% used, resets Sun 09:00
  58%   4.1M tokens   dovetail   coordinator
  28%   2.0M tokens   dovetail   workers
  14%   1.0M tokens   quire      workers

Gemini     5-hour limit 12% used · weekly 30% used
  90%   6.2M tokens   dovetail   workers

Problems (2)
  Tue 14:02   dovetail   parser-fix    ran out of memory
  Mon 09:40   quire      coordinator   hit the Claude limit
```

- `--days <n>`: another period than 7 days.
- `--by role|agent|model`: how to group; `role` is the default.
- `--features`: how often each command and tool was used, instead of the above.

## What was checked first (2026-12-25)

All from recordings already in the repo; no new chats.

| Question | Answer |
|---|---|
| Are Claude's figures per turn? | `modelUsage` and `total_cost_usd` are **running totals**. `model_usage_since_last_result` is per turn: in 26 of 28 recorded results it equals the difference between totals |
| And the other two? | Both are resumed sessions. Claude's total **carries on from before the resume**, so there only the per-turn field is right |
| Are helpers (subagents) included? | Yes, in both fields |
| Gemini? | Per turn, covering every request of the turn. `inputTokens` leaves out cached tokens. No prices |

**A bug this found:** Dovetail assumes that totals start at zero in each process (`Live::base_cost`), so after every resume it adds the earlier cost again. Example from the recordings (`plain_turn`, then `resume`): the session cost $0.065, and Dovetail would show $0.102. Costs shown for resumed agents are too high, coordinators most of all. Saved totals cannot be put right from what is stored; step 1 stops it from growing.

## How it is stored

A new file, `~/.local/share/dovetail/usage.db`, for all projects and Home, because limits belong to an account and not to a project. It is separate from `registry.db` so it can be deleted without losing anything else.

| Table | One row per | Holds |
|---|---|---|
| `turns` | Model used in a finished turn | Time, project, agent, role, driver, model, account, the four token counts, cost (empty for Gemini), how the turn ended |
| `limits` | Change of a limit by a whole percent, or of its reset time | Time, driver, account, limit name, percent used, reset time |
| `features` | Day, project and feature | Name of the command or tool, count |
| `problems` | Problem | Time, project, agent, kind, exit code or signal |

- **Account** is the profile name from `config.toml`, or `default`. Never the email address.
- **Names** come from fixed lists in the code (`Command`, `Tool`, `ProblemKind`), or are project and agent names. An error's own text can quote a chat, so it is not saved here; it stays in the inbox and the chat.
- **Size:** there were 446 prompts to agents on 19 days of use here. Even at 20 turns for each, that is under 10,000 rows, or 1 to 2 MB.

**Share of a limit:** for Claude, by Claude Code's own cost estimate, since a cached token weighs far less than a written one. For Gemini, by tokens, because agy gives no prices. That is rougher when models are mixed: agy says its quota follows token cost.

## Step 1: record turns and limits, and fix the cost

- `dovetail-driver`: `TurnResult` gains `turn_usage: Option<Vec<ModelUsage>>` (`None`: the field was not sent). `claude/parse.rs` fills it from `model_usage_since_last_result`, `agy/turn.rs` from the answer's `usage`.
- `dovetail-core`:
  - `storage/usage.rs` (new) with `migrations/usage/0001_init.sql`, `Paths::usage_db()`, and a third connection in `Conns`, on the same DB thread.
  - `Core::on_result` writes the turn's rows and adds the turn's cost to `agent.cost_usd`. `Live::totals` (`sessions/turn_share.rs`) replaces `Live::base_cost`, and is only the fallback for a Claude Code that does not send the per-turn field: there a turn is how far the totals moved.
  - `Core::on_rate_limit` (Claude, every turn) and `Core::on_usage_loaded` (Gemini, at most every 3 minutes) write limits.
  - `Db::rename_project_id` and `Db::finish_merge` update the project id in `usage.db` too.
- If `usage.db` cannot be opened, Dovetail runs without recording and shows one start-up warning.

**Done when** replaying the recordings gives the right sums: `plain_turn` then `resume` is $0.065 and not $0.102; `double_result` is not counted twice; a helper's tokens are in; a Gemini turn is saved without a cost.

**Progress**

- 2026-12-25: built, reviewed and on `main`. Turns and limits are recorded, and costs no longer count earlier turns again after a resume. A stray result does send the per-turn field, as `{}`; a missing field is what an older Claude Code looks like. Testing two apps at once also found that both creating a new database at the same moment could fail with "database is locked"; that is fixed for all of Dovetail's databases.

## Step 2: record features and problems, and tidy up

- `Core::command` counts the user's commands and `Core::tool` counts the agents' tool calls. Counts are kept in memory and written once a minute and at quit, so typing never waits for the disk.
- `ProblemKind`: crashed, out of memory, failed to start, turn ended with an error, limit reached, tool call refused, upgrade failed. Each is written where the inbox item or notice is raised today.
- At start, problems older than 30 days are deleted, and the text log keeps its 30 newest daily files (`max_log_files`, already in `tracing-appender`). Today it is never cleaned.

**Done when** tests show each kind is written once per event, that a test sentence sent through a chat, a tool call and a failing turn appears nowhere in `usage.db`, and that a 31-day-old problem is gone after a start while a 29-day-old one stays.

**Progress**

- 2026-12-25: built, reviewed and on `main`. Feature names are a fixed list in `activity/features.rs`; what the app sends by itself (loading, paging, handing over the terminal) is not counted. A refused tool call is recorded from the turn's result only, because Claude Code reports the same call twice. A crash that turns out to be an out-of-memory kill is changed into one, not added. A failed turn is "limit reached" when Claude Code says its account is over a limit; Gemini gives no such sign, so its limits show as failed turns.

## Step 3: `dovetail usage`

- `crates/dovetail/src/usage.rs` (new) prints the report. The queries live in `storage/usage.rs` and return plain data, so the GUI page can use the same ones.
- It opens the file read-only, so it works while Dovetail runs. With nothing recorded yet, it says since when it has been recording.
- `scripts/usage-counts.py` stays until the user has decided the feature audit's Drop list, which needs the older data; then it is deleted.

**Done when** the output is right for a made-up week with two projects, both drivers, a reset limit and no problems, and the user finds it readable on their own data.

**Progress**

- 2026-12-25: built and reviewed; the user has not read it on their own data yet. It differs from the sketch above in three ways: each limit has its own line, problems are grouped by kind (the 3 newest, then a count), and a limit saved over an hour ago shows when. A limit is saved only when it changes, so that time can be earlier than when Dovetail last saw it. A file from an older or newer Dovetail gives a plain message and exit code 1.

## Who builds it

The core session, one step at a time, reviewed and landed by the coordinator. No new dependency. No real chats are needed.

## Risks

- **A turn cut off by a crash is not counted**, because its numbers arrive at the end. It shows up as a problem instead.
- **Use outside Dovetail is invisible** (the Claude app, a plain `claude`). The limits still move, so the shares are "of what Dovetail used", and the output says so.
- **Several Dovetail windows write to one file.** SQLite's write-ahead log and busy timeout handle that, as they do for `registry.db`; a test opens two.
- **Claude Code may rename the per-turn field.** The fallback keeps the cost working, and a line in the text log says the field is missing.

## Open questions

None for the user. Limits per area come with the area system.
