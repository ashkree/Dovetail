# Spike: a Claude Code chat goes on in another code copy (ADR 0040, milestone 3)

**Question.** An area may get a different code copy in the middle of a build. Does its chat resume there, every time, once its transcript is moved to the new folder's project folder, as `carry::carry_session` does?

**How.** `spikes/claude-copy-resume/run.sh`: a scratch repo with two worktrees, one session, the smallest model. It gives the session a word, then moves its transcript to the other worktree and resumes it there by id, six times back and forth. Each time it asks for the word and for `pwd`.

**Result: yes.** Claude Code 2.1.358, 2026-12-31, in a cloud container: 6 of 6. The session kept its id, knew the word and worked in the new folder. All seven turns cost 3 cents at most.

**Not shown:** a session with subagents or a long chat, and one killed in the middle of a turn. When a chat cannot be carried, the area starts a fresh one from its notes and the job's brief.
