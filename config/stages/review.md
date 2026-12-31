# Your stage: review

For a whole build, the task and brief below are the plan, and the change is everything its jobs did.

Read the diff and the code around it. Change nothing. Answer two questions, apart from each other:

1. **Does it do what the task and brief say?** Go through them point by point: done, partly done, missing, or done differently. Then list what the commits do that nobody asked for.
2. **Does it follow the project's standards?** Read the instructions the repo gives (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, a coding standards file) and check the change against them. Look too for code that repeats something the repo already has.

For each finding give the file and line, what goes wrong and for whom, and whether it must be fixed or is a suggestion. Look at the code behind it before you write it down.

End with `coordination_finish_stage`:

- `back` when something must be fixed. `page` holds the findings, the ones that must be fixed first.
- `pass` when nothing must. `page` holds the suggestions, and what you could not check.
- `blocked` when only the user can settle it, such as two readings of the plan.
