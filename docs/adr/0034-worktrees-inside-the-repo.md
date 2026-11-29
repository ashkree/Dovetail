# Slice worktrees live in `<repo>/.worktrees/`, hidden through `.git/info/exclude`

**Status: Accepted.** Agreed with the user on 2026-11-29 (Antigravity session) and confirmed in the grilling the same day. Plan: `docs/plan/project-move-and-merge.md`.

Supersedes the worktree location in Decision 12b and digest §7 (`~/.local/share/dovetail/projects/<id>/worktrees/<name>`). Refines the "nothing in user repos" constraint further than ADR 0031 did for `.dovetail/`: Dovetail may now also create `.worktrees/` in a repo's main checkout, never a tracked file.

Why: worktrees buried under Dovetail's data folder are hard to reach from an editor or a shell, and their paths contain the project id, so renaming a project or moving its data meant moving them too. Inside the repo they sit next to the code they belong to.

## Decision

- Every new slice and subagent worktree is created at `<main checkout>/.worktrees/<name>`, on branch `dovetail/<name>`. The path is anchored to the main checkout, never to the current worktree, so worktrees never nest.
- Dovetail adds `.worktrees/` to `<git common dir>/info/exclude`, the same way it adds `.dovetail/` (ADR 0031). It never edits `.gitignore` or any other tracked file.
- Other tools that walk the folder (dev servers, file watchers, `tsc`/`eslint` globs, editor indexers) can see the worktrees. Ignoring them there is the user's choice, per repo.
- Existing worktrees are moved once with `git worktree move`, then repaired. Their stored paths are rewritten, and per-folder agent state is carried over (ADR 0033 point 3). Projects still building something can be left for later (helix, at the user's word).
- Setup state, hook files and launch files stay under Dovetail's own state folder.

## Alternatives rejected

- **Keep worktrees under the data folder.** Out of sight, and tied to the project id.
- **A sibling folder `<repo>.worktrees/` next to the repo.** Outside every tool's walk, but it clutters the parent folder (a company folder holds several repos) and leaves a second folder behind when a repo moves.
- **Ignore through `.gitignore`.** It changes a tracked file and leaks Dovetail into shared repos.
