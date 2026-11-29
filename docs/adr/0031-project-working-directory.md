# A project has an optional local working directory; human-readable outputs go in `.dovetail/`

**Status: Accepted.** Grilled with the user and approved in the session of 2026-11-29.

Refines ADR 0021 (points 3, 7 and 8: coordinator folder, folder lookup and legacy non-git folder projects), `docs/design-v2.md` §3 ("not tied to a folder and never found from the current folder"), and the "nothing in user repos" constraint (allowing opt-in `.dovetail/` locally ignored via `.git/info/exclude`).

Why: Dovetail is moving from an agent wrapper into a project management platform. Non-code projects can happily live in Dovetail's internal data directory, while other projects need a visible local directory on disk:
- **Multi-work projects** (e.g. a company folder `~/Work/SSGIT/`) that hold non-code docs, notes and files alongside one or more attached code repos (`landing-page`).
- **Single-repo code projects** (e.g. a standalone GitHub repo `~/code/my-app/`) where the user wants the project's working folder to be the repo itself without an extra wrapper folder.

## Decision

**1. Project shape: one optional `working_dir` plus `0..N` exclusive git repos.**
- `projects` in `registry.db` gains `working_dir TEXT UNIQUE` (nullable).
- `working_dir` is **opt-in**: new projects default to `NULL` (even when created with a single repo), which uses Dovetail's internal `~/.local/share/dovetail/projects/<id>/home/`.
- A custom `working_dir` belongs to **at most one** project.
- Git repos remain **exclusive to one project** (`git_common_dir UNIQUE`).
- Legacy non-git folder projects (`repos` rows with `git_common_dir IS NULL`, from ADR 0005) migrate into `projects.working_dir` so `repos` holds **git repositories only**.
- Projects keep `1 optional working_dir + 0..N git repos`; multiple non-git folder attachments are not added.

**2. Three supported folder layouts.** A custom `working_dir` may point to any local directory:
1. **Standalone folder:** `working_dir = ~/Work/SSGIT/`, repos elsewhere (e.g. `~/code/landing-page/`).
2. **Parent folder containing repos:** `working_dir = ~/Work/SSGIT/`, repo at `~/Work/SSGIT/landing-page/`.
3. **A registered repo's own root:** `working_dir = ~/code/my-app/`, repo at `~/code/my-app/`.

The coordinator (and side chats) run with `cwd = working_dir` (or internal `projects/<id>/home/` when `working_dir` is `NULL`). Every registered repo is passed via `--add-dir` / `additionalDirectories`, **skipping any repo whose path is equal to or inside `working_dir`** to avoid redundant attachments. Coding work still runs in slice worktrees so the coordinator stays free for parallel work.

**3. Launching `dvtl` from a folder.**
`projects::locate(dir)` matches both `repos` and `projects.working_dir` (including subfolders of a `working_dir`). When paths nest (for example, a repo inside `~/Work/SSGIT/` that belongs to a different project), the most-specific path wins.

**4. Internals vs. human-readable outputs, and git hygiene.**
- **Dovetail internals** (`state.db`, `worktrees/`, ephemeral handoffs, launch files, sockets) stay under `~/.local/share/dovetail/projects/<id>/`.
- **Human-readable outputs** (`research/` today) live in `<working_dir>/.dovetail/research/` whenever a custom `working_dir` is set (and stay under `~/.local/share/dovetail/projects/<id>/research/` when `working_dir` is `NULL`).
- An explicit `research_dir` in `~/.config/dovetail/projects/<id>.toml` (ADR 0015) continues to override the default location when set.
- Whenever a custom `working_dir` is inside a git repository, Dovetail ensures `.dovetail/` is listed in **`.git/info/exclude`** — never modifying `.gitignore` or any tracked file.

**5. Setting, changing and missing `working_dir`.**
- **Auto-create on set:** if the user sets `working_dir` to a path that does not exist yet, Dovetail creates it (`create_dir_all`).
- **Missing on open:** if a previously configured `working_dir` has been deleted or moved outside Dovetail before opening the project, Dovetail warns and refuses to silently recreate an empty directory.
- **Changing `working_dir` on an existing project:**
  - The coordinator restarts in the new folder (at once if idle, or after its current turn) as a fresh session seeded with the handoff and open tasks, because Claude Code ties transcripts to `cwd`.
  - Dovetail rebuilds `.dovetail/research/` from `state.db` in the new location.
  - Dovetail never moves or deletes files in the old folder; it posts an Activity note naming the old path so the user can move anything they want by hand.

## Alternatives rejected

- **Edit `.gitignore` to ignore `.dovetail/`.** Mutates a tracked file and leaks Dovetail paths into shared, client or open-source PRs. `.git/info/exclude` gives the same local ignore with zero tracked changes.
- **Visible `<working_dir>/research/` for non-git folders and `.dovetail/` only for git repos.** Two inconsistent layouts, risks colliding with a user's own `research/` folder, and breaks if a non-git folder later runs `git init`.
- **Forbid pointing `working_dir` at a git repo root.** Forces single-repo GitHub projects to either stay hidden under `~/.local/share/dovetail/` or invent an artificial wrapper folder. Relying on the coordinator's role prompt to use slices for code edits is an acceptable tradeoff.
- **Default single-repo projects to `working_dir = repo`.** Would create `.dovetail/` and touch `.git/info/exclude` in user repos without explicit opt-in.
- **Multiple non-git attached folders or shared git repos across projects.** Adds lookup ambiguity and cross-project worktree/branch collisions without a current need.
- **Auto-move user files when changing `working_dir`.** Too risky if the user has unrelated files in the old directory; rebuilding Dovetail's own mirrored `research/` from `state.db` and reporting the old path is safer.

## Consequences

- **Registry migration `0006`:** adds `working_dir TEXT UNIQUE` to `projects`, migrates any `repos` rows with `git_common_dir IS NULL` into `projects.working_dir` (and removes them from `repos`), and enforces `git_common_dir NOT NULL` on `repos`.
- **Commands & API:** `ProjectSummary` gains `working_dir: Option<PathBuf>`, `ProjectCommand::Create` accepts an optional `working_dir`, and `ProjectCommand::SetWorkingDir { id, path: Option<PathBuf> }` sets or clears it (exposed via `:` commands and Home).
- **Research files & coordinator launch:** `research::files::root` checks `recipe.research_dir` → `<working_dir>/.dovetail/research` → `<data>/projects/<id>/research`; `ProjectState::coordinator_folder` and `attached()` use `working_dir` and deduplicate nested/equal repos.
- **Git exclude helper:** setting a custom `working_dir` inside a git repo appends `.dovetail/` to `<git_common_dir>/info/exclude` (idempotently).

## Amendment (2026-11-29, approved by the user in the grilling for ADR 0033)

- **Relative `research_dir`.** A relative `research_dir` in the recipe resolves against the working directory when one is set, and against the first repo only when there is none. Research belongs to the project, not to whichever repo is listed first, so attaching a repo never moves it.
- **Non-git working folders keep slices, for now.** A project with a working directory and no repos (a legacy non-git folder project such as helix) is not a research project: its slices run in the working directory without a worktree, as before. This is transitional. It goes once such projects attach their git repo and use `.worktrees/` (ADR 0034). A research-only project is one with no repos and no working directory.
- **Project switcher.** A project with a working directory and no repos shows its folder path on its row and keeps the ◇ marker.
