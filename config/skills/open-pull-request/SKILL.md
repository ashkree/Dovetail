---
name: open-pull-request
description: Land finished work as a pull request the user merges. Use when your task's work is done, or when an open pull request of yours needs changes. Comes before `land-on-main` when you have both.
---

# Open a pull request

You push your own branch and nothing else. The user merges the pull request.

1. **Find the default branch.** Commit what is left, so `git status --short` is empty. Then `git rev-parse --abbrev-ref origin/HEAD` prints `origin/<default>`. If it fails, run `git fetch origin && git remote set-head origin --auto` and ask again. Without an `origin` remote, report `done` with your branch, and say so.
2. **Rebase.** `git fetch origin`, then `git rebase origin/<default>`. In a conflict, keep the intent of both sides; if you cannot tell what the other side wanted, `git rebase --abort` and report `blocked`. Give anything your change numbers in sequence, such as a migration, the next number after the last one there. Done when your commits sit on top of `origin/<default>`.
3. **Run the project's checks on the rebased commit:** the ones its instructions name (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`), otherwise the ones its CI runs. Fix what your change broke and commit it. Done when they all pass on the commit you will push. If the project has none, say that in the pull request.
4. **Push your branch:** `git push -u origin HEAD`. When a rebase rewrote commits you had already pushed, use `git push --force-with-lease origin HEAD`, on this branch only.
5. **Open the pull request**, unless `gh pr view` shows one already open for your branch; that one now has your new commits. Otherwise `gh pr create --base <default> --head <your branch> --title … --body …`:
   - Title: what changes, in the style of the repo's recent commits.
   - Text: what changed and why, then how to check it, with the checks you ran. If the repo has a pull request template (`.github/`, `docs/` or the top folder), fill that in.

   Without a working `gh`, or on a host it does not serve, your branch is still pushed: put the title and text in your report, so the user can open it.
6. **Report `done`** with the link, or with the branch and the text from step 5.

When comments or failing checks come back, fix them on the same branch and repeat from step 2.
