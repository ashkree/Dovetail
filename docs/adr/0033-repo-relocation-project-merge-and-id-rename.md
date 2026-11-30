# A registered repo can be moved, one project merged into another, and a project's id renamed, without losing history

**Status: Accepted.** Grilled with the user and approved in the session of 2026-11-29. Plan: `docs/plan/project-move-and-merge.md`.

Refines ADR 0005 and ADR 0021 (how a folder finds its project) and digest §7 ("project identity = git common dir"): the common dir is still the identity key, but a repo whose path changes is now re-pointed rather than treated as a new project.

Why: the landing-page repo moved from `~/Documents/ssgit-landing-page` into the company folder `~/Documents/ssgit/projects/landing-page`. Dovetail stores each repo's path and git common dir and nothing updates them. Running `:project add` in the new folder would create a new project with an empty `state.db`, and the history is the point. The company itself was split across two projects, `ssgit` and `ssgit-landing-page`, when under ADR 0031 it is one project: working directory `~/Documents/ssgit` plus the landing-page repo.

## Decision

**1. Moving a repo re-points it; Dovetail never moves folders itself.** `:project move [<repo>] <path>` (TUI) and `dovetail project move <id> [--repo <name>] <path> [--dry-run]` (CLI) work as follows:
- They verify that the new path is the same repo: it is its own git root, its common dir belongs to no other project, and it shares the stored fingerprint (below).
- They refuse if the old path still holds the repo ("it hasn't moved").
- They update the registry, repair every worktree of the repo with `git worktree repair`, re-point recorded worktree symlinks, and rewrite recipe values that name the old path.
- The project id and everything in `state.db` stay as they are.
- History (chat, decisions, sources, handoffs) is never rewritten. One Activity note records the move.
- They refuse only while the coordinator or one of that repo's agents has a turn running, and name them. Idle slices keep running through the move (decided 2026-11-30); only a coordinator whose folder changes is stopped, since it restarts after a move anyway.
- A leftover symlink at the old path is offered for removal only when it points at the new location.

**2. A moved repo is recognised, never guessed.** Each repo stores a fingerprint: its root commits and its normalised remote URLs. Opening Dovetail in an unregistered repo offers "This looks like <project>, moved from <old path>. Update its location? (y/n)" only when both hold:
- the repo shares a root commit or a remote URL with a registered repo;
- that registered repo's stored path no longer holds it: the path is gone, holds a different repo, or is a symlink to this one.

A second clone therefore never looks like a move. If two projects match, Dovetail shows a warning instead of a prompt.

**3. Per-folder agent state follows a path change** (move, id rename, worktree migration):
- Claude Code: its `projects/<encoded path>/` folder is renamed to the new path's name, merged file by file and never overwritten. The per-path entry in `.claude.json` (trust, allowed tools) is copied to the new path, and the old entry is kept.
- On a move, the repo path's own folder comes along too, whether or not an agent is recorded working there: it holds the repo's memory, which slices in its worktrees read, and transcripts of sessions that ran in the main checkout. When the coordinator's folder changes with the working directory, its memory is copied (never overwriting) to the new folder's, and its old session keeps its own.
- A session still running when its folder changes keeps writing to the old folder: its `.claude.json` entry is copied at once, and its own transcript files move to the new folder when it next starts. A folder shared with a running session is never renamed under it.
- agy: resumes by conversation id with a fresh `cwd`, so nothing is rewritten. A spike confirms that a resumed conversation works in the new folder.

**4. Merging folds one project into another.** `dovetail project merge <from> <into> [--drop-repos] [--dry-run]`:
- The *into* project is the base and keeps its numbers. The *from* project's rows are imported with new ids, so its task numbers change, while old text keeps the numbers it was written with.
- Its sessions come in archived: readable, never resumed.
- Everything runs in one transaction with per-table row counts checked before commit. The *from* project's folder, registry row and recipe are deleted only after a successful commit. A failure leaves both projects as they were.

**5. A project's id can be renamed.** `dovetail project rename-id <id> <new> [--dry-run]` moves the data folder, recipe and setup state, repairs worktrees under the data folder, and carries per-folder agent state over (point 3).

**6. Merge and id rename are CLI-only and refuse while Dovetail is open on either project.** Both rewrite whole databases and move folders, so no sessions may run during them. Repo moves and working-directory changes also work from the TUI.

## Alternatives rejected

- **Keep a symlink at the old path.** It hides the real location, git reports the resolved path, and two names for one project cause confusion.
- **Archive a project read-only instead of merging.** It splits one company's work across two places for good.
- **Archive every slice before a move.** Throws away live work to re-point a folder, when `git worktree repair` fixes the links safely and can be re-run.
- **Match a moved repo by remote URL alone.** It misses repos with no remote and mistakes a second clone for a move.
- **Rewrite old paths in history.** It alters the record; the Activity note explains old mentions instead.
- **Groups of projects above the project.** A project is the top level; a company folder is a project's working directory (ADR 0031).
