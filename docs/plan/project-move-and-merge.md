# Plan: moving repos, `.worktrees/`, and merging ssgit-landing-page into ssgit (ADRs 0033, 0034)

## Context

On 29 Nov 2026 the landing-page repo moved from `~/Documents/ssgit-landing-page` to `~/Documents/ssgit/projects/landing-page`. A symlink at the old path keeps it working. Dovetail has no way to re-point a repo, and `:project add` in the new folder would create a new, empty project. The grilling session settled these points:

- A project is the top level. There is no grouping above it. The "company folder" `~/Documents/ssgit` is project **ssgit**'s working directory (ADR 0031), not a new concept.
- **ssgit** becomes one project: working directory `~/Documents/ssgit` plus one repo, `landing-page`. All of ssgit-landing-page's history comes along.
- Real data (read-only counts): ssgit-landing-page has 170 tasks, 411 decisions, 316 agents and 8.6k chat entries. ssgit has 5 tasks, 5 decisions, 16 agents and 4 research rounds. It is not research-only: its repo is the outer `~/Documents/ssgit` git repo, which has no commits.

## Decisions settled in the grilling (2026-11-29)

**Merge**
1. Merge rather than archive. **Landing-page's database is the base**: its task numbers stay. ssgit's 5 tasks and their research, decisions, chat and inbox are imported and renumbered. Old text keeps the numbers it was written with.
2. Afterwards the merged project's id becomes `ssgit` and its name "ssgit".
3. The merge runs in one transaction. Row counts are checked per table before commit. Old ssgit's folder is deleted only after a successful commit. Any failure leaves both projects as they were. No backups are kept.
4. The outer `~/Documents/ssgit` repo is no longer a repo of the project; it is only the working directory. Only `landing-page` is a repo, matched by its own git root.
5. Research for merged ssgit lives in `~/Documents/ssgit/.dovetail/research/` (ADR 0031's default), rebuilt from the database. `research_dir` is dropped from the recipe, and the existing `~/Documents/ssgit/research/` is left untouched.
6. The repo row is renamed `ssgit-landing-page` → `landing-page`. `slice_queue.repo` stores names, so it is updated too.
7. Old ssgit's coordinator and its 15 subagents are imported as **archived** agents: readable, never resumed.
8. Landing-page's coordinator starts **fresh** in `~/Documents/ssgit`, seeded with a handoff and the open tasks (ADR 0031 §5).
9. Merge and id rename are **CLI-only** and refuse while Dovetail is open on either project. Repo move and working directory also work from the TUI.

**Moving a repo**
10. A repo move **repairs** every worktree of that repo (`git worktree repair`). It refuses only while that repo's agents or the coordinator have a turn running, and names them.
11. Detecting a moved repo: offer "This looks like <project>, moved from <old path>. Update its location? (y/n)" only when both hold:
    - the repo shares a root commit, or a normalized remote URL, with a registered repo;
    - that registered repo's old path no longer holds it: it is gone, holds a different repo, or is a symlink to this one.

    If two projects match, there is no prompt; a warning names both and points to the CLI.
12. Per-folder agent state follows a path change, whether from a move, an id rename or a worktree migration:
    - Claude: rename `<account>/projects/<encoded path>/` to the new name, merging file by file and never overwriting. Copy the `.claude.json` per-path entry (trust, allowed tools) to the new path and keep the old one.
    - agy: it resumes by conversation id and gets a fresh `cwd`, so Dovetail rewrites nothing. A spike confirms that a resumed conversation works in a new folder.
    - Added 2026-11-30: a move also carries the repo path's own Claude folder (its memory and old transcripts) when no agent is recorded there, and a working-directory change copies the coordinator's memory to its new folder.
13. Absolute paths in **config** (recipe values, recorded worktree symlinks) are rewritten. **History** is never rewritten (chat, decisions, sources, handoffs). One Activity note records "moved from … to …".
14. A leftover symlink at the old path is offered for removal only when it points at the new location. A real folder there is never touched.

**`.worktrees/` (folded in from the Antigravity chat)**
15. Slice and subagent worktrees go in `<main checkout>/.worktrees/<name>`, anchored to the main checkout so they never nest. `.worktrees/` is added to `.git/info/exclude`. Dovetail edits no tracked files; per-tool ignores (vite, tsc, editors) are the user's.
16. Every existing Dovetail worktree in every project is migrated once, **except helix**. The scan found only 1–2 live ones (`brand-kit-path`). `dovetail worktrees migrate` takes a project list, and helix is skipped. **helix later** (you'll say when; it's mid-build): attach `helix-v2` as its repo so its slices use `helix-v2/.worktrees/`. That is a separate step, not part of this build.
17. A **one-off cleanup** comes first, with you approving each removal. Candidates:
    - the `brand-kit-path` worktree, after archiving its agent;
    - the orphan folder `shared-first-step` (holds only `.vite/`);
    - the empty Antigravity worktree folder;
    - two merged branches, `dovetail/landing-apps` and `dovetail/sma-56-book-a-call`.

    The helix `.task*` worktrees are yours and are only reported.

**General rules and Slice 5 (in progress)**
18. A relative `research_dir` resolves against the working directory when one is set, and against the first repo otherwise. Slice 5's WIP does the reverse and changes.
19. Non-git working-folder projects (helix) keep worktree-less slices that run in the folder **for now**. Slice 5 must not treat them as research projects. This stays until helix moves to `.worktrees/`. It's transitional: ADR 0031's amendment records it as such, so it can be removed once no project needs it.
20. A switcher row for a project with a working directory but no repos shows the folder path and keeps ◇.

**Process**
21. Order of work: finish and merge Wave 1 first, then this work, with Wave 2 (Slices 4 and 6) running alongside it.
22. `--dry-run` on `merge`, `rename-id` and `move` prints every change and stops. **You run the real ssgit commands yourself**, from a list I hand you, dry-runs first.

## Docs and records (written right after plan mode ends)

- `docs/plan/project-move-and-merge.md`: this plan in the repo's format (AGENTS.md "Plan before code").
- **ADR 0033: Repo relocation, project merge and id rename.** It covers decisions 1–14 and 22, and refines ADR 0021, ADR 0005 and digest §7 ("project identity = git common dir").
- **ADR 0034: Worktrees in `<repo>/.worktrees/`.** It covers decisions 15–16. It changes the worktree layout (Decision 12b, digest §7) and the "nothing in user repos" constraint, beyond what ADR 0031 allowed for `.dovetail/`. `AGENTS.md` hard constraints get updated to match.
- **ADR 0031 amendment:** decisions 18–20.
- **GLOSSARY.md:**
  - add "company folder" to the _Avoid_ list of **Working directory**;
  - add **Merge** (folding one project's history into another; the base keeps its numbers; _Avoid_: absorb, combine, import);
  - add **Moved repo** (a registered repo found at a new path; _Avoid_: relocated project).

## Implementation slices (after Wave 1 merges)

All new code reuses:
- `projects::identify` and Slice 5's `git_toplevel` and `ensure_git_exclude`;
- `worktree::create`, `remove` and `listed_worktrees` (`core/code/worktree.rs`);
- `launch::transcript_path` (`core/sessions/launch/mod.rs:203`), the one encoding function;
- the `filed_elsewhere` and `resume_plan` logic (`core/sessions/mod.rs:383–440`);
- the TUI `Confirm`/`Then` prompt (`tui/src/app/mod.rs:83–114`);
- the CLI pattern of `add.rs` and `upgrade.rs`, including upgrade's "close Dovetail first" check for a running app.

**M1: Repo fingerprints** (registry migration `0007_repo_fingerprint.sql`)
- `repos.root_commits TEXT` (sorted, space-separated) and `repos.remotes TEXT` (normalized URLs, so `git@github.com:a/b.git` and `https://github.com/a/b` are equal).
- New `core/code/fingerprint.rs`: `fingerprint(repo) -> Fingerprint`. It is captured in `registry::insert_repo` and refreshed on project open (off the core loop, in `tui.rs` before the core starts).

**M2: Path carry-over and repo move**
- New `core/sessions/carry.rs`: `carry_claude_state(home, old_cwd, new_cwd)` (folder rename and merge, `.claude.json` copy) and `rewrite_agent_paths(db, old, new)` (`agents.worktree_path` and `transcript_path`, `kept_worktrees.path`).
- New `core/tracking/relocate.rs`: `plan_move(db, paths, project, repo, to) -> MovePlan` (pure checks, list of actions) and `apply_move(plan)`. The actions:
  - verify the move: same fingerprint, old path stale, new path is its own git root, common dir not owned by another project;
  - update the `repos` path and common dir;
  - `git worktree repair <each worktree>` from the new main checkout;
  - re-point the recorded symlinks in `<state>/setup/<id>/<name>/links`;
  - rewrite recipe values that start with the old path;
  - carry Claude state over for agents whose cwd was the repo (side chats, worktree-less slices);
  - update `working_dir` if it is equal to or inside the old path, carrying the coordinator's state over;
  - post an Activity note;
  - offer to remove the symlink.
- API:
  - `ProjectCommand::MoveRepo { project, repo: Option<String>, to }`
  - `ProjectCommand::RemoveOldLink { path }`
  - `ProjectEvent::Moved { project, repo, from, to, old_link: Option<PathBuf> }`
- TUI: `:project move [<repo>] <path>` (its own parse branch, like `project new`; `Action::MoveRepo`), and a y/n prompt for the symlink.
- CLI: `dovetail project move <id> [--repo <name>] <path> [--dry-run]`, as a new `crates/dovetail/src/project.rs` subcommand group.
- When the move runs in an open project, the coordinator restarts resumed to pick up the new `--add-dir`. Agents whose cwd was the repo restart in the new place the next time they're opened or messaged.

**M3: Auto-detect**
- `projects::locate` (Candidate branch): add `Resolution::Moved { project, repo, old_path }` per decision 11.
- The core emits `ProjectEvent::LooksMoved`. The TUI shows a `Confirm` whose `then` sends `MoveRepo`, followed by the existing `Opening` switch into the project.
- Two matches produce a `Warning`.

**M4: `.worktrees/`**
- `worktree::create` puts worktrees at `<main_checkout>/.worktrees/<name>`, both from the hook (`crates/dovetail/src/hook.rs`) and from the agy path (`agents/slice.rs`). `ensure_git_exclude` adds `.worktrees/`.
- The startup sweep and `remove` work unchanged, since they use the stored path.
- One-off CLI `dovetail worktrees migrate [--dry-run]` covers every registered project: `git worktree move`, then repair, re-point links, `rewrite_agent_paths`, `carry_claude_state`, and moving the setup state.

**M5: Merge and id rename** (CLI only, apps closed)
- `dovetail project merge <from> <into> [--drop-repos] [--dry-run]`:
  - migrate both databases to the latest schema;
  - in one transaction, `ATTACH` the from-database and import every table with an id remap (tasks, efforts, criteria, decisions and evidence, deps and related tasks, research rounds, findings, sources, reports, unfiled findings, agents set to closed with the coordinator labelled "(ssgit, before merge)", conversation entries, to-do items, inbox, activity, messages, coordinator notes, canvases, blocks, cards and links, design variants, kept worktrees);
  - merge ssgit's Unsorted effort into the base's Unsorted;
  - rewrite `task_list_id` prefixes;
  - verify counts, then commit;
  - rebuild research files;
  - delete the from-project's folder, registry row and recipe.

  Without `--drop-repos`, the from-project's repos move to the into-project.
- `dovetail project rename-id <id> <new> [--dry-run]`:
  - move the data folder, recipe, `<state>/setup/<id>` and legacy data-folder worktrees, then repair them;
  - `rewrite_agent_paths`, plus `carry_claude_state` for every cwd that contains the id (coordinator `home/`, legacy worktrees);
  - rewrite `task_list_id` prefixes (and Claude's task-list folders);
  - set the name.

**M6: Tooling, spike, ssgit hand-over**
- Spike `spikes/agy-move-resume/`: a runnable script for you, since it uses one real agy session. It resumes a conversation by id with a different `cwd` and checks that file tools resolve in the new folder. The result goes to `docs/spikes/agy-move-resume.md`.
- `scripts/try-project-move.sh`: scratch-only. It uses `DOVETAIL_*` dirs under `target/dovetail-dev/`, scratch repos in a temp dir and a fake Claude home. It builds an ssgit-like setup (outer non-commit repo, inner repo with a slice worktree, two projects) and runs the full sequence with dry-runs first.
- Hand-over: the exact ssgit command list (merge `--drop-repos` → rename-id → `:project dir` → move → remove symlink), for you to run.

**Added after the ssgit run (2026-11-30):** `dovetail project add-repo <id> <path> [--name] [--dry-run]` (`tracking/add_repo.rs`), the CLI twin of `ProjectCommand::AddRepo`, for attaching helix's `projects/helix-v2` to its plain working directory.

## Edge cases

- **Live slices:** repair. Refuse only while a turn is running, naming the agents. Idle slices keep running; their Claude Code transcript moves at their next start (decided 2026-11-30).
- **Old path missing:** the normal case for a move.
- **Old path still holds the repo:** refuse with "it hasn't moved"; Dovetail never moves folders itself.
- **Old path holds a different repo:** treated as stale; the fingerprint decides.
- **Two registered projects match one repo:** no auto prompt; a warning lists both. The CLI with an explicit id resolves it.
- **Empty repo with no remote** (nothing to fingerprint): no auto-detect. An explicit move needs `--force` on the CLI.
- **New path inside another git repo** (nested): the inner repo is registered by its own `--show-toplevel`. The outer repo's ignore rules are irrelevant, and the outer repo never matches by fingerprint.
- **Target Claude memory folder already exists:** merged file by file. Name clashes are kept as they are and listed in the result.
- **Merge or rename while an app is open:** refused with "close Dovetail first".

## Verification

- **Unit tests:** fingerprint normalization; the stale-path rule (gone, different repo, symlink, clone-not-move); `carry_claude_state` (rename, merge, clash, `.claude.json` copy); the import id remap; `:project move` parsing; CLI parse tests (`main.rs` `subcommands_parse`).
- **Storage:** registry migration 0007 from v6 (temp-dir databases).
- **Integration tests** in a new `crates/dovetail-core/tests/relocate.rs`, using `repo_with_slices`, `committed_repo` and the `Harness`:
  - move with live idle slices: worktrees repaired (`git -C wt status` works), links re-pointed, project id and every table unchanged, the next slice spawn spec uses the new repo, coordinator `add_dirs` updated;
  - refusal mid-turn (fake driver);
  - auto-detect prompt and "two projects match";
  - `.worktrees/` create, exclude and migrate;
  - merge counts and renumbering, rollback on an injected failure, deletion only after commit;
  - rename-id paths and `task_list_id`;
  - research rebuilt into `.dovetail/research`.
- **TUI:** the `LooksMoved` prompt (`y` sends `MoveRepo`) and the symlink prompt (tests in `tests/projects.rs`).
- **End to end:** `scripts/try-project-move.sh` on scratch data, then `CARGO_BUILD_JOBS=2 scripts/check.sh` per slice.
- **No real projects or real Claude sessions are touched.** The ssgit run is yours.

## Risks and open questions

### Risks
1. **The merge's table list drifts.** A table added to `state.db` later and missing from the import is lost silently. The merge walks `sqlite_master`, refuses any table it has no rule for, and has a test that fails when a migration adds a table without one.
2. **Renumbered ids hidden in JSON or text columns.** Some columns hold ids inside JSON or prose (card refs, decision evidence, `task_list_id`). Each one is listed in the import rules and covered by a remap test. Prose (chat, decisions) is history and keeps the old numbers.
3. **Claude Code's folder encoding changes.** The rename relies on `launch::transcript_path`'s encoding matching Claude Code's. A Claude Code update that changes it would break resume, which already holds for resume today.
4. **agy in a new folder.** Untested until the `agy-move-resume` spike runs, and that needs the user's machine and one real session.
5. **Tools that walk `.worktrees/`.** landing-page's vite, tsc or tailwind may pick up the worktrees. The scratch run builds landing-page-like tooling once. Per-tool ignores are the user's.

### Open questions
- None blocking. helix's move to `.worktrees/` waits for the user's word.
