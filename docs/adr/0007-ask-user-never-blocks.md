# `ask_user` never blocks

Refines the `ask_user` behaviour in the design (Decision 7a–c's "blocked flag" and Decision 25's "optionally blocking"). Task #2, decision #4; approved by the user in the coordinator session of 2026-11-09.

A blocking `ask_user` (`blocking: true`) held the tool call open until the user answered from Needs you. While it was held, the session's turn could not end, so chat messages the user typed to that session queued silently behind it. The user reads questions more easily in the chat than in the inbox, and expects a chat reply to reach the agent at once.

**Decision:** `ask_user` always returns at once ("Question sent; the answer will arrive as a new message"). The `blocking` parameter is gone from the tool schema; an old caller that still passes it is not refused, the field is ignored.

**Consequences:**

- The question is still an inbox item (`InboxKind::Question { text }`, no `blocking` field), and it is also shown in the agent's conversation as a notice.
- Answering it from the inbox sends the agent a normal user message, as the non-blocking path already did.
- A chat message to a session with open questions goes through immediately and resolves those items as answered with the message's text. *(Superseded 2026-12-28: see the amendment.)*
- Questions no longer put the agent in "needs you", and no longer sort above permission requests. At restart a waiting question no longer stands in for a cut-off turn's report, since the agent kept working after asking.
- The `blocking` column of `inbox_items` stays for old rows; new rows write 0. Old stored payloads with `"blocking"` still parse.
- The spike result that long holds work (`docs/spikes/mcp.md`) stays true but is no longer relied on.

**Amended 2026-12-28 (user's decision, task #88).** An ordinary chat message no longer closes an agent's open questions, in the window and in the TUI alike. It still goes through at once, and the question stays in Needs you. A question closes only when the user answers or dismisses it, when the asking agent takes it back (`core_withdraw_question`, its own open questions only; the user is not asked), or when the agent itself goes away, as before. The roles that ask through the tool take a question back once the chat has settled it or it no longer matters. Only questions change: everything else a message clears still clears.
