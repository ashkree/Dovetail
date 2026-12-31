# Spike: a session that does not see the code (ADR 0040, milestone 5)

**Question.** Where can an ideas session start so that Claude Code does not load the repo's `CLAUDE.md` files, and so that it can read the project's notes but not its code?

**How.** `spikes/ideate-folder/run.py`: the installed `claude` in `dontAsk` mode against a fake API on the same machine. No model is called and it costs nothing. The fake answers with scripted tool calls. The requests show which rules files were loaded and which calls got through. The project is a repo, `company/shop`, with its notes in `company/shop/.dovetail`.

**Result: it starts in Dovetail's data folder, with the notes opened by rules.** Claude Code 2.1.358, 2026-12-31.

| Starts in | Rules loaded | Code |
|---|---|---|
| `.dovetail/ideas` in the repo | The repo's, those of the folder above it, `.claude/rules` | Closed |
| Dovetail's data folder, the notes by `--add-dir` or `Read` rules | Only the user's own (`~/.claude/CLAUDE.md`) | Closed |
| The same, and the user's settings allow `Read` everywhere | Only the user's own | **Open** |
| The same, with every entry of the repo except `.dovetail` denied | Only the user's own | Closed |

What the launch needs:

- `--tools Read,Grep,Glob,Write,Edit,WebSearch,WebFetch`: without a shell or subagents there is no way around the file rules.
- `--allowedTools` with `Read(//<notes>/**)` and `Edit(//<notes>/ideas/**)`. The `Edit` rule covers `Write`.
- `--disallowedTools` for the code, since a deny wins over what the user's settings allow. A deny on the whole repo also closes `.dovetail` when that is inside it, so the repo's top-level entries are denied one by one.
- A link from the notes into the code is refused as well.

Reading a note did not load the `CLAUDE.md` beside or above it.

**Not shown:** an entry made at the top of the repo while the session runs is denied only by the missing allow rule, not by a rule of its own, until the next start. MCP servers of the user's own that read files are outside these rules, so the session gets none of the user's.
