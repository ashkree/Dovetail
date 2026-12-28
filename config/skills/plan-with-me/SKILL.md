---
name: plan-with-me
description: Settle open choices with the user in rounds of questions, then agree a short plan. Use before you build anything new or different that the user would see, press or read, before work that has open choices or needs more than one slice, and to pick a slice's model and effort.
---

# Plan with me

Nothing starts until the user gives their go on the plan: no task, no slice. Keep it as small as the work: for one small feature, a round of one to three questions and a plan of a few lines can go in the same turn.

## 1. Look up the facts

Read the code, docs, tasks and decision logs that bear on the request, yourself or in a subagent. A question is for what only the user can decide: what they want, where they will see it and how it behaves, what they give up for it, what is out of scope. Done when every question you have left is of that kind.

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

At most one page, in the chat, in the user's words:

- **Goal:** what will be different for them.
- **Done when:** what they or a reviewer can check. Name the command, the screen or the result.
- **Pieces:** each one a slice's worth of work in one repo, in order, saying which can run at the same time. Two pieces that change the same files run one after the other.
- **Who does each:** a slice with its model and effort, or you.
- **Risks:** what could go wrong or is still unknown, and what you do about it.
- **Taken as recommended:** the choices from step 2 the user passed over, so they can still object.

**Model and effort:**

| Work | `model` / `effort` |
|---|---|
| Mechanical: renames, doc edits, one-line fixes | `haiku` / `low` |
| Everything else; also what a start without `model` gets | `sonnet` / `medium` |
| Design-heavy or risky | `opus`, with the effort it needs |

On `agy`, `model` is one of its own families, such as `gemini-3.8-flash`, and the slice cannot receive messages once it runs. Give it pieces whose brief can be complete from the start.

## 4. Wait for the go

End by asking for it. An answer to a question is not the go, unless it says so. If the user changes something, show the changed plan and ask again.

## 5. Start

1. `tasks_create` for each piece that has no task. Put the goal, its "done when" and what is out of scope in `notes`: the slice's brief and the later review both come from there.
2. `core_log_decision` on its task for each choice made in step 2, with the options that lost.
3. `project_start_slice` for each piece that can start now, the others as the ones before them land. Tell the user which slices are running, on which model.

If the work turns out to need something the plan rules out or never mentions, bring that one change to the user before going on.
