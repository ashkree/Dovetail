---
name: review-before-done
description: Have a fresh reviewer check finished work against its plan and the project's standards, and get it fixed. Use when a slice, a worker from before helpers, reports done, before you tell the user or archive its task, or when the user wants landed work checked.
---

# Review before done

The user hears "done" once, after the review and the fixes. Until then the work is "in review", and its slice stays open so it can fix what is found.

## 1. Collect the plan and the commits

- **The plan:** the task's notes and decisions (`tasks_get`), and the brief you gave the slice. If they never said what done means, take it from what the user asked for.
- **The commits:** the repo's path and the range `<base>..<head>`. The slice's report says where its work is. Landed on the default branch: `git -C <repo> pull --ff-only` first. In a pull request or on a branch: the branch is in the same repo, and its base is `git -C <repo> merge-base origin/<default> <branch>`.

Done when `git -C <repo> log --oneline <base>..<head>` lists the slice's commits and nothing else.

## 2. Send a fresh reviewer

Start one new subagent. It gets the plan, the repo's path and the range, and these instructions. Keep the slice's report and your own opinion of the work out of it: a reviewer that has read "all tests pass" stops looking.

> Read the diff and the code around it. Change nothing. Answer two questions separately:
>
> 1. **Does it do what the plan says?** Go through the plan point by point: done, partly done, missing, or done differently. Then list what the commits do that the plan does not ask for.
> 2. **Does it follow the project's standards?** Read the instructions the repo gives (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, a coding standards file) and check the change against them. Look too for code that repeats something the repo already has.
>
> For each finding give the file and line, what goes wrong and for whom, and whether it must be fixed or is a suggestion. Say which points you could not check.

If you cannot start a subagent, tell the user the work has not been reviewed.

## 3. Sort the findings

Look at the code behind each finding; a reviewer can be wrong. Drop what does not hold up. A choice only the user can make, such as a different reading of the plan, goes to the user as a question.

## 4. Get them fixed

Send the slice everything that must be fixed in one message, and wait for its next `done`. An `agy` slice cannot receive messages, and a finished job's worker is gone: start a job on the same task with `areas_start_job`, whose brief has the findings and the commits to build on.

Then have the reviewer check the new commits against its own findings. Two rounds of fixes are enough; what is still open after that goes in your answer.

## 5. Tell the user

- What they have now, and where it is: commit, pull request or branch.
- What the review found and what was fixed, in a line or two.
- **Not fixed:** each finding that is left, with why. If there are none, say so.
- What nobody could check.

Then `tasks_propose_done` with the review as part of the evidence. Once the work has landed and the user has said yes, `tasks_archive` closes the slice with its task.
