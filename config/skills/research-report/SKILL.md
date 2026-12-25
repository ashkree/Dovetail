---
name: research-report
description: Research a question and report the findings with their sources, what is uncertain, and one recommendation. Use before you launch any research subagent, and when research leaves a question open.
---

# Research report

The user decides; the report gives them what they need for it. Every claim in it can be followed to a source.

## 1. Open the round

Research belongs to a task: use the one that asks the question, or `tasks_create` one. Then call `research_start_round` **before** launching any research subagent, because Dovetail files their reports and sources only while a round is open.

- `brief`: what the user wants to know and what matters to them, in their own words where you can.
- `kind`: `decision` when they have to choose something, `question` when they want to know something.

If it returns `queued`, launch nothing until the message "Round N for #T is now open; send its subagents."

## 2. Send the subagents

One question each, with no overlap. Ask each one to:

- go to the source itself (official documentation, the code, the standard, the original data) rather than someone's summary of it;
- give, for every claim, where it says so;
- look for what speaks against the likely answer;
- say what it looked for and did not find.

Done when each part of the brief has an answer with a source, or a named gap. Where two sources disagree, look at both before you believe either.

## 3. Write the report

`research_write_report` takes the whole report and closes the round. Cite findings as `[F3]` and sources as `[S12]`; read one back with `research_get` when you need its wording. If the result lists uncited claims, add the citation or say the claim is your own estimate, and write it again.

A **question** report has three parts, in this order:

1. **Findings:** what is known, the most important first, each with its citation.
2. **Uncertain:** what the sources disagree on, what is old or second-hand, what nobody could find.
3. **Recommendation:** one, with the reason in a sentence or two.

A **decision** report opens with the lines `**Recommendation:**` (one) and `**Confidence:**` (high, medium or low, and why). Then these headings, which Dovetail requires:

- `## Key figures`: a table of figure, value and basis, each marked **Sourced**, **Derived** (show the calculation) or **Estimate**.
- `## Options`: what speaks for and against each, with citations.
- `## What would change this`: what is uncertain, and what finding would turn the recommendation around.
- `## Open questions`

## 4. Propose, never settle

Call `research_propose` for each thing the user should answer:

- the recommendation, when it is a choice: a `decision` with the `evidence` ids it rests on;
- every open question worth more work: an `idea` saying what to find out and why it matters.

They answer in Needs you and you get a message. Until then the question is open, also in how you write about it. `core_log_decision` is not for this: an accepted decision is logged for you.

## 5. Tell the user

In a few lines: the findings that matter, what is uncertain, your one recommendation, and what is waiting in Needs you. The rest is in the report.
