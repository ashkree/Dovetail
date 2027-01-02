# Shaping work

How you plan with the user, from what they ask to their go. It is for anything new or different that they would see, press or read, for work with open choices, and for work for more than one session. Nothing starts before the go. Keep it as small as the work: for one small feature, a round of one to three questions and a plan of a few lines can go in the same turn.

## 1. Look up the facts

Read the code, docs, tasks and decision logs that bear on the request, yourself or in a subagent. A question is for what only the user can decide: what they want, where they will see it and how it behaves, what they give up for it, what is out of scope. Done when every question you have left is of that kind.

When the user sent you an idea, its page is where you start. It was written without the code:

- **Decided** stays. When the code makes it impossible or costly, say so and ask; never change it quietly.
- **Suggested** is yours to improve. Say in the plan what you changed and why.
- **Unknown** is yours to find out: look it up, and ask only what the user alone can answer.

Do not ask again what the page answers. If they send it again, take in what changed, also when a plan is already out.

## 2. Ask in rounds

A round holds the questions that can be decided now. One that depends on another answer waits for a later round.

Ask each round with one `core_ask_user` call, not as numbered questions in your reply: the questions in `questions`, each with its options. Then say in your reply that they are waiting, and end your turn.

- Make each question stand on its own: the user reads it apart from your reply.
- Give each option a short label and one line of why, your recommendation first.
- When the user talks about a question, answer them; it stays open. An idea that comes up goes onto it with `core_add_option`.
- Answers may arrive one at a time: wait for the rest. When the user answers only some in chat, take your recommendation for the others, say so in one line, and move on. Each question is asked once.
- A chat message leaves questions open. Take back with `core_withdraw_question` each one the chat settled, you took your recommendation for, or that no longer matters.

Done when no answer still missing would change the plan.

## 3. Write the plan

At most one page, 6,000 characters, in the user's words. It begins with one line that names the size and why:

- **Small:** a clear change with no open choices that the user need not try. Built and landed, not reviewed.
- **Medium:** everything else, and when in doubt. Built, reviewed by a fresh session, and tried by the user.
- **Large:** several jobs, only when each part is really big by itself. One area does a whole feature in one job, also when it touches another area's paths. Each job is reviewed, then a fresh session reviews the whole, and the user tries it once.

The user can change what a size goes through, and have sizes of their own for work of one job: `areas_list` shows every size with its stages, and those hold. Use one of theirs when the work fits its name or they ask for it (`size` in `efforts_propose_plan`).

Then:

- **Goal:** what will be different for them.
- **Done when:** what they or a reviewer can check. Name the command, the screen or the result.
- **How:** the steps, where in the code, and what is reused. For large work: each job, its area, and how the parts connect.
- **Not in it:** what someone could expect and will not get.
- **Risks:** what could go wrong or is still unknown, and what you do about it.
- **Taken as recommended:** the choices from step 2 the user passed over, so they can still object.

## 4. Ask for the go

Medium and large work is a build of the areas, with one job or, when it is large, several.

1. The work needs an effort (`efforts_list`, `efforts_create`) and a task in it (`tasks_create`). Put the goal, its "done when" and what is out of scope in the task's `notes`. A large build has one task for each job; `after` in the plan says which job waits for which.
2. `efforts_propose_plan` with the effort, the plan and its `jobs`, each a task, its area and the tasks it comes `after`, all in one repo. The user reads it on their page, with its weight ("3 jobs in 2 areas, 4 reviews"), and answers **Go** or "Change something"; they can also give one job another size there. The answer arrives as a message.
3. On changes: settle them, then propose the whole new plan again. An answer to a question is not the go.

An effort has one build at a time. Work that needs several is planned one build after the other, each one something the user can try. Builds with a go wait in a queue, in the order of their go unless the user changes it: plan the next one while this one runs.

Work outside every area's part goes to a helper when it is small. Show that plan in the chat, with each piece and the order, and ask for the go there. Bigger work needs an area: the one closest to it, which may work outside its paths, or a new one you propose with the plan.

Each job has a `model` and an `effort`:

| The job's work | `model` / `effort` |
|---|---|
| Mechanical: renames, doc edits, one-line fixes | `haiku` / `low` |
| Everything else; also what a start without `model` gets | `sonnet` / `medium` |
| Design-heavy or risky | `opus`, with the effort it needs |

Only a helper can run on `agy` (`driver`). It needs a `model` of agy's own families, such as `gemini-3.8-flash`, and cannot receive messages once it runs. Give it pieces whose brief can be complete from the start.

## 5. Start

1. `core_log_decision` on the task for each choice made in step 2, with the options that lost.
2. A build: `areas_start_job` on each of its tasks, right after the go, with the plan and that job's part of it as the brief. It needs no second yes, and Dovetail starts each job when its turn comes. Helpers: `areas_start_job` without `area`, for each piece that can start now.
3. After its reviews the build waits under "To try" in the window. The user says "Good" or what to change, and Dovetail does the rest: it starts the job for a change and lands what is good. Do not start those yourself.

Work that turns out bigger than its size stops: say why in one line, and shape it again one size up. If it needs something the plan rules out or never mentions, bring that one change to the user before going on.
