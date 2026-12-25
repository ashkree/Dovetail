# Dovetail's own skills

**Status:** approved by the user on 2026-12-25. All steps are built. Still to try with the user: Home changing a setting, a real pull request, and each of the three working skills on real work.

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

## Step 0: two checks before anything changes (done 2026-12-25)

Each check put a random word in a test skill and asked for it, so a right answer proves the skill was found and read. Details: [the spike](../spikes/mcp-skills.md).

1. **Does a Gemini session find a skill Dovetail hands it?** Not today: it ignores links, and Dovetail makes links. With a copy in the same place it finds, reads and uses the skill, also after reopening. This matters because 60 of the 104 workers counted in the [feature audit](../research/feature-audit.md) ran on Gemini.
2. **May a read-only Claude session use a skill?** Yes, with nothing extra.

## Step 1: how work lands

**Copies for Gemini**, first, because the rest depends on it. `sessions/launch/agy.rs` copies each skill folder into `<run_dir>/agy-skills/.agents/skills/<name>` instead of linking it, and refreshes the copies at every launch. A changed skill then reaches a Gemini session at its next start. Claude keeps the links. The tests in `sessions/launch/mod.rs` that expect links for agy change with it.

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

**Done when,** in scratch repos with a local remote, one Claude worker and one Gemini worker each land correctly with `land-on-main` and with neither skill, and one opens a pull request with a stand-in for `gh` that only records what it was asked. A real pull request is tried when the user names a repo for it. `bootstrap.sh` is tried on a scratch config folder with an old, an edited and a missing copy.

**Progress:**

- 2026-12-25, copies for Gemini: done. Each agy launch replaces its skill copies; unit and agy session tests pass.
- 2026-12-25, the two skills: written. Tried in real chats at the end of step 1.
- 2026-12-25, role prompts: `slice.md` and `coordinator.md` done. The two `AGENTS.md` lines were added by the coordinator in the review.
- 2026-12-25, `bootstrap.sh`: done. Tried in a scratch folder: an old copy is updated, an edited one kept, a missing one installed; without git history an old copy is kept with the warning.
- 2026-12-25, recipe, docs, glossary: done. Next: the short real chats.
- 2026-12-25, real chats: done, six of six used. Claude and Gemini land with `land-on-main` and with neither skill; Claude opens a pull request ([results](../spikes/mcp-skills.md)). Not tried: a real pull request, and Gemini with `open-pull-request`.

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
  | `plan-with-me` | Coordinator | Always |
  | `review-before-done` | Coordinator | Always |
  | `research-report` | Coordinator | Always |

- **`settings/portable.rs`:** `resolve_portable` takes the `Role`. It adds the "always" skills for that role, then the user's lists as today, then removes shipped skills that are not for that role. `disable_skills` still turns any of them off for a project. The user's own skills go to every role, as now.
- **`sessions/mod.rs`, `session_spec`:** Home stops skipping skills and gets only the shipped ones marked for it. It still gets no MCP servers.
- **`engine/startup.rs`:** one warning when a shipped skill is not installed, as for role prompts.
- **`app/upgrade/mod.rs`, `differing`:** compare skills too, and point to `scripts/bootstrap.sh` without `--force`.

**Tests:** unit tests in `portable.rs` (role filter, "always", `disable_skills`, Home), and one case each in `tests/sessions.rs`, `tests/agy_sessions.rs` and `tests/home_mode.rs`.

**Done when** `scripts/check.sh` passes, and Home changes a setting in a scratch config with the skill's help.

**Progress:**

- 2026-12-25, skill table, role filter and Home: done. Unit tests, and the session, agy and Home tests pass.
- 2026-12-25, start-up warning: done. One line names every shipped skill that is not installed.
- 2026-12-25, upgrade: done. It compares skill files too, and both messages point to `scripts/bootstrap.sh`, which keeps edited files.
- 2026-12-25, docs: done (`docs/self-hosting.md`, the `dovetail-mcp-skills` skill).
- **Not done:** Home changing a setting in a scratch config with the skill's help. It needs a real chat, so it is to be tried with the user.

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

**Progress:**

- 2026-12-25: the three skills are written, reviewed and reach the coordinator. `coordinator.md` went from 5,471 to 4,904 bytes; it keeps one line for each skill, with the rule that must hold when the skill is missing. No real chat has used them yet.

## Order and who does it

0 → 1 → 2 → 3. Step 1 matters most before the user's trip, because it stops workers pushing straight to `main` in projects that use pull requests. One session does all of it (the one that already knows the core), and the coordinator reviews.

No new dependency.

## Risks

- **A worker may not use the skill.** The prompt's fallback is the harmless one: a commit on a branch. Nothing is pushed by mistake.
- **Gemini workers cannot receive messages from the coordinator** (Dovetail's task #53), so comments on a pull request reach them only when the user opens that worker.
- **Running sessions keep their old prompt** until they are started fresh.
- **An older Dovetail reads the new recipe without trouble,** because `skills` exists already.

## Decided by the user (2026-12-25)

1. **A project that has not chosen:** the work stays on a branch and the user is told.
2. **Pull requests:** the user merges them, Dovetail never does.
