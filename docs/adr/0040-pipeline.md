# ADR 0040: The pipeline says what happens next, areas say who does it

Date: 2026-12-30. Status: accepted (the user settled the concept and gave the go on the same day). Built, in six milestones: [`docs/plan/areas-and-pipeline.md`](../plan/areas-and-pipeline.md).

## Context

[ADR 0038](0038-areas.md) made areas the workers and was not built. The order in which work is shaped, approved, built, reviewed and landed lived in role prompts and skills, where nothing enforced it. The user asked for both in one go, and settled the concept after a comparison with other workflows.

## Decision

1. **Work goes through stages, and Dovetail moves it.** The names are ideate, shape, build, review, land, try. An agent ends its stage with `coordination_finish_stage`; it never picks the next one.
2. **Three sizes.** Small: build, land. Medium: shape, go, build, review, land, try. Large: several jobs and a review of the whole. Medium when unsure. These are the defaults: the user can change what a size goes through, add sizes and stages, in `pipeline.toml` ([milestone 4](../plan/areas-and-pipeline.md#milestone-4-make-it-yours)). `build`, and `land` as the last stage of a job, are always there.
3. **Review comes before landing**, by a fresh session that cannot change files, in the area's code copy, while the area is off. The area fixes what it finds. Work sent back twice stops, and the coordinator decides.
4. **An area is a stored record**: a name, paths, a page of notes, a colour. Its chat lasts for one build; the notes are what lasts.
5. **Code copies belong to the project** and are borrowed for a job. Dovetail never commits for an area and never hands on a copy with unsaved work.
6. **"Try" follows how the project lands its work**: after landing on the default branch, before a pull request is made.
7. **Ideas are worked out away from the code**, in a chat of their own that sees the project's notes and writes one page. Only the user sends that page to the coordinator, and no work starts from it before. It starts in Dovetail's data folder, and its access is a set of permission rules ([spike](../spikes/ideate-folder.md)).

## What it changes

- **[ADR 0024](0024-task-status-from-slices.md):** a task's status follows its job's stage. Review is reached when the job has landed.
- **[ADR 0038](0038-areas.md):** review before landing; a chat per build in place of point 9; efforts stay, as builds; the queue is Dovetail's.
- **Decision 8c** (`docs/design.md`): a stage's prompt is a file of its own, sent with the job, on top of the role prompt.

## Consequences

- The coordinator cannot skip a stage. It can only continue or drop a job that stopped.
- A landing before the review cannot be prevented, because an area has a shell.
- That the coordinator reads no idea before it is sent rests on its prompt: its session can open every file of the project.
- Slices run next to areas until the last milestone.
