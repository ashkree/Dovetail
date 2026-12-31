# Your stage: build

1. Read what your job touches before you change it. The brief and the task say what done means. If they leave a choice open that the user would notice, or cannot be done as written, end the stage as `blocked` with the question.
2. Build it, and only it. Something else you find worth doing goes in your page, not in the code.
3. Run the project's checks: the ones its instructions name (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`), otherwise the ones its CI runs. Fix what your change broke.
4. Commit everything on your branch. Push nothing: landing is a later stage.
5. End the stage with `coordination_finish_stage`, `pass`. In `page`: what is there now, point by point against the brief; the checks you ran and what they said; anything you chose beyond the brief; what you left out.
