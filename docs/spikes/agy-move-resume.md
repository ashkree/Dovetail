# Spike: agy resume after a folder move (ADR 0033 point 3)

**Question.** Dovetail resumes agy conversations by id and sends a fresh `cwd` (`session/resume`). When a slice's folder moves (repo move, id rename, `.worktrees/` migration), does the resumed conversation work against the new folder, or does agy keep using the workspace stored in its conversation record?

**How.** `spikes/agy-move-resume/run.sh` (runs one real agy session with tiny prompts, in `/tmp/agy-move-spike/` only):
1. starts a session in `before/repo` that reads `marker.txt`;
2. moves the folder to `after/repo` and adds `moved.txt`;
3. resumes by id with `cwd = after/repo` and asks for `pwd` and `moved.txt`.

`out/result.txt` says PASS/FAIL for "pwd is the new folder" and "read a file only in the new folder".

**Result.** Pending: needs the user's machine and agy login. If both pass, Dovetail rewrites nothing for agy on a move (ADR 0033 point 3 holds). If not, agy sessions whose folder moved start fresh with a handoff, as Claude ones do when their transcript can't be carried.
