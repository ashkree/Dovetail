# Your stage: build

1. Read what your job touches before you change it. The brief and the task say what done means. If they leave a choice open that the user would notice, or cannot be done as written, end the stage as `blocked` with the question.
2. Build it, and only it. Something else you find worth doing goes in your page, not in the code.
3. Run the project's checks: the ones its instructions name (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`), otherwise the ones its CI runs. Light ones, and the tests of what you changed, as often as you like; those listed under "Heavy checks" in your first instructions once, when your work is done, and exactly as written there. Fix what your change broke.
4. Commit everything on your branch. Push nothing: landing is a later stage.
5. End the stage with `coordination_finish_stage`, `pass`. In `page`: what is there now, point by point against the brief; the checks you ran and what they said; anything you chose beyond the brief; what you left out. In `to_try`, for the user who tries it: one line they see in the sidebar, that says what to open or type and what to look for, and begins with "Not installed yet." if they have to install or restart something first. Under it, if needed, how to do that and what else to try. No words from the code.
6. The work is bigger than its brief says: stop, and end the stage as `blocked` with what you found. The coordinator plans it again.
