# Dovetail's own skills

**Status:** written 2026-12-25, waiting for the user's OK. Nothing is built.

**Goal:** a worker lands its work the way its project wants. After that, Dovetail's working procedures move from role prompts into skills that load when they are needed. The reasons are in [tools or skills](../research/tools-or-skills.md).

**Not in this plan:** the merged tools, the area notes skill and anything else that needs areas (the backend rework); the show-variants skill (it needs the GUI's page panel); roles for the user's own skills.

## What changes for the user

Today every project's workers are told to push straight to `main`. After step 1, each project says how its work lands, in `~/.config/dovetail/projects/<id>.toml`:

```toml
skills = ["land-on-main"]        # or: skills = ["open-pull-request"]
```

| The project has | A finished worker |
|---|---|
| `land-on-main` | Rebases, runs the checks, pushes to the default branch |
| `open-pull-request` | Pushes its own branch and opens a pull request. The user merges it |
| Both | Opens a pull request, the safer one |
| Neither | Commits on its own branch and pushes nothing. The coordinator tells the user, and shows the line to add |

**Every existing project needs its line once.** Until then its workers leave their work on a branch.

"Both" is what one repo in a larger project needs: `skills = ["land-on-main"]` for the project and `[repos.<name>] skills = ["open-pull-request"]` for that repo. The lists already add up (`Recipe::for_repo`).

## Step 0: two checks before anything changes

Extend `spikes/mcp-skills/run.sh --live`. Each check puts a made-up word in the body of a test skill and asks for that word, so a right answer proves the skill was found *and* read.

1. **Does a Gemini session find a skill Dovetail hands it?** (`additionalDirectories`, `<dir>/.agents/skills/<name>/SKILL.md`.) This was never confirmed, and 60 of the 104 workers counted in the [feature audit](../research/feature-audit.md) ran on Gemini. If it fails, step 1 would leave all their work on branches.
2. **May a read-only Claude session use a skill?** Home, side chats and Ask run in `dontAsk` mode, which denies anything that would ask. The documentation does not say whether a plain skill asks.

It runs in `/tmp`, on the user's accounts, with the cheapest models and one-line prompts. The result goes in `docs/spikes/mcp-skills.md`.

**If Gemini does not find them:** `sessions/launch/agy.rs` adds one line per skill to the role prompt (name, when to use it, path of its `SKILL.md`), and the session reads the file when it needs it. That becomes part of step 1.

## Step 1: how work lands

No Rust, unless check 1 fails.

**Two new skills**, in `config/skills/`:

- `land-on-main/SKILL.md`
  1. Find the default branch (`git rev-parse --abbrev-ref origin/HEAD`; if it is not set, `git remote set-head origin --auto` first).
  2. Fetch and rebase on it. Renumber anything numbered in the change, such as a migration, after the last one there.
  3. Run the project's checks on the rebased commit. Done when they pass.
  4. `git push origin HEAD:<default branch>`. If it is rejected, start again at 2.
  5. Report `done` with the commit.
- `open-pull-request/SKILL.md`
  1. Rebase on the default branch and run the project's checks, as above.
  2. Push the worker's own branch. After a later rebase, `--force-with-lease` on that branch only.
  3. `gh pr create` against the default branch, with the repo's own template if it has one: what changed and why, and how to check it. Without `gh`, or on another host, put the title and text in the report.
  4. Report `done` with the link. The user merges. Fixes go to the same branch.

**Role prompts:**

| File | Now | Becomes |
|---|---|---|
| `config/roles/slice.md` | "Build phase, no PRs: … `git push origin HEAD:main` …" | Land finished work with your landing skill: `open-pull-request` if you have it, otherwise `land-on-main`. With neither, commit on your branch, push nothing, and report `done` with the branch |
| `config/roles/slice.md` | "`done` when your work is on `main` (with the commit hash)" | `done` when your work has landed, saying where: commit, pull request or branch |
| `config/roles/coordinator.md` | "Build phase, no PRs: a slice lands its work on `main` itself …" | What to do with each answer. On the default branch: pull, then archive the slice. In a pull request: give the user the link, archive once it is merged. On a branch: tell the user which one, and the line that sets a landing skill |

The prompts name the skills, because Claude Code can drop skill descriptions when there are many, but keeps the names ([skills](https://code.claude.com/docs/en/skills)).

"(task #N)" in commit messages moves from `slice.md` to this repo's `AGENTS.md`, so it stops appearing in the history of other repos. The `AGENTS.md` line "Slice PRs" points to the two skills.

**Getting it onto the user's machines.** `scripts/bootstrap.sh` keeps any installed file that differs from the repo's, so an old prompt nobody edited is never updated. All four installed prompts checked on this machine, and the recipe, are such old copies. New rule in `bootstrap.sh`: if the installed file is identical to any earlier version in the repo's git history, nobody edited it, so replace it. An edited file is still kept, with the warning as today. This covers role prompts, skills and the recipe. The messages in `crates/dovetail/src/upgrade.rs` and `buffers/inbox/items.rs` still name `--force`; they change in step 2.

**Also:** `skills = ["land-on-main"]` in `config/projects/dovetail.toml`; the starter recipe's comment in `recipe.rs` shows the two names (a text change); `docs/self-hosting.md`, `config/skills/dovetail-mcp-skills/SKILL.md` and `GLOSSARY.md` ("landing skill") say what they are.

**Done when,** in scratch repos with a local remote, one Claude worker and one Gemini worker each land correctly with `land-on-main` and with neither skill, and one opens a pull request on a private scratch repo. `bootstrap.sh` is tried on a scratch config folder with an old, an edited and a missing copy.

## Step 2: the right skills for each role, and Home

In `crates/dovetail-core`:

- **New `settings/builtin_skills.rs`:** a table of the skills Dovetail ships.

  ```rust
  pub struct BuiltinSkill { pub name: &'static str, pub roles: &'static [Role], pub load: Load }
  pub enum Load { Always, PerProject }
  ```

  | Skill | Roles | Load |
  |---|---|---|
  | `land-on-main`, `open-pull-request` | Slice | Per project |
  | `dovetail-mcp-skills` | Coordinator, Home | Always |

- **`settings/portable.rs`:** `resolve_portable` takes the `Role`. It adds the "always" skills for that role, then the user's lists as today, then removes shipped skills that are not for that role. `disable_skills` still turns any of them off for a project. The user's own skills go to every role, as now.
- **`sessions/mod.rs`, `session_spec`:** Home stops skipping skills and gets only the shipped ones marked for it. It still gets no MCP servers.
- **`sessions/launch/claude.rs`:** if check 2 says a read-only session is refused, allow exactly the skills it was given.
- **`engine/startup.rs`:** one warning when a shipped skill is not installed, as for role prompts.
- **`app/upgrade/mod.rs`, `differing`:** compare skills too, and point to `scripts/bootstrap.sh` without `--force`.

**Tests:** unit tests in `portable.rs` (role filter, "always", `disable_skills`, Home), and one case each in `tests/sessions.rs`, `tests/agy_sessions.rs` and `tests/home_mode.rs`.

**Done when** `scripts/check.sh` passes, and Home changes a setting in a scratch config with the skill's help.

## Step 3: three working skills for the coordinator

One at a time, each with its row in the table above, and each taking its text out of `coordinator.md` in the same commit.

| Skill | What it does | Takes out of the prompt |
|---|---|---|
| `plan-with-me` | A short grill in rounds, each question with a recommendation. Then a one-page plan: goal, how we know it is done, the pieces, who does each. Work starts on the user's go | How to choose a model and effort |
| `review-before-done` | A reviewer that has not seen the work checks it against the plan and the project's standards. The worker fixes what it finds before the user hears "done" | The two-axis review line |
| `research-report` | Findings with sources, then a recommendation. An open question becomes a proposal | The two research lines |

`plan-with-me` uses today's tasks and slices, and switches to areas and jobs in the backend rework.

**This saves little context:** about 1,200 of the prompt's 5,091 characters move, and each new skill adds a description back. It is worth doing because the grill, the one-page plan and the fresh reviewer are how the user works, and no prompt describes them today.

**Done when** the user has used each one on real work and says it helps. One that does not help is removed.

## Order and who does it

0 → 1 → 2 → 3. Step 1 matters most before the user's trip, because it stops workers pushing straight to `main` in projects that use pull requests. One session does all of it (the one that already knows the core), and the coordinator reviews.

No new dependency.

## Risks

- **A worker may not use the skill.** The prompt's fallback is the harmless one: a commit on a branch. Nothing is pushed by mistake.
- **Gemini workers cannot receive messages from the coordinator** (Dovetail's task #53), so comments on a pull request reach them only when the user opens that worker.
- **Running sessions keep their old prompt** until they are started fresh.
- **An older Dovetail reads the new recipe without trouble,** because `skills` exists already.

## Decisions for the user

1. **A project that has not chosen:** leave the work on a branch and tell the user (recommended), or keep pushing to `main`.
2. **Pull requests:** the user merges them, Dovetail never does (recommended).
