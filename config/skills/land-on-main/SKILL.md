---
name: land-on-main
description: Land finished work on the default branch, without a pull request. Use when your task's work is done and `open-pull-request` is not among your skills.
---

# Land on main

Everything stays in your worktree and on your branch; the default branch moves only by the push in step 4. "Main" here means whatever the repo's default branch is called.

1. **Find the default branch.** Commit what is left, so `git status --short` is empty. Then `git rev-parse --abbrev-ref origin/HEAD` prints `origin/<default>`. If it fails, run `git fetch origin && git remote set-head origin --auto` and ask again. Without an `origin` remote there is nowhere to land: report `done` with your branch, and say so.
2. **Rebase.** `git fetch origin`, then `git rebase origin/<default>`. In a conflict, keep the intent of both sides; if you cannot tell what the other side wanted, `git rebase --abort` and report `blocked`. Give anything your change numbers in sequence, such as a migration, the next number after the last one there. Done when your commits sit on top of `origin/<default>`.
3. **Run the project's checks on the rebased commit:** the ones its instructions name (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`), otherwise the ones its CI runs. Fix what your change broke and commit it. Done when they all pass on the commit you will push. If the project has none, say that in your report.
4. **Push:** `git push origin HEAD:<default>`, always a plain push. If it is rejected because the branch moved, go back to step 2. If it is refused for another reason, such as a protected branch or missing rights, report `blocked` with the message.
5. **Confirm and report.** After `git fetch origin`, `git merge-base --is-ancestor HEAD origin/<default>` succeeds. Report `done` with the commit hash, the branch it is on, and the checks you ran.
