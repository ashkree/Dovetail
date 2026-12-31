# Core

The part of Dovetail that runs the sessions and saves everything. It has no screen of its own: the TUI and the GUI's window are screens on it. Last updated 2026-12-30. How it is laid out: [architecture](../architecture.md) and [`dovetail-core`'s own page](../../crates/dovetail-core/ARCHITECTURE.md).

## What it looks after

- `crates/dovetail-api`: the messages between the core and its screens, and `apply()`.
- `crates/dovetail-core`: sessions, storage, worktrees, the tools agents call, settings, the project socket.
- `crates/dovetail-tools`: what agents can call, and the messages on the socket.
- `crates/dovetail`: the `dovetail` binary and its subcommands.

## Unfinished or waiting

- **How an app gets a core** (used by the TUI and the window): `start` starts one, `join` only joins a running one, `open` does either.
- **The TUI does not join.** It starts a core, or says that the project is open. This is the plan's choice.
- **Next for the GUI**: the window's side of steps 2 and 3. The core's part of both is done.

## Questions and the login

- A question's options and round sit on `InboxItem`, not inside `InboxKind::Question`, and are stored in the same `payload` JSON beside the text: no migration, and an older `dovetail` still reads the question.
- **A chat message leaves open questions open** ([ADR 0007](../adr/0007-ask-user-never-blocks.md), amended 2026-12-28): the user answers or dismisses one, the asking agent takes it back (`core_withdraw_question`), or the agent goes away. Talking about one goes through `InboxCommand::TalkAbout`, which also tells the agent which question the words are about. A fresh session does not know its earlier questions' numbers, so it cannot take those back.
- A round's id is the number of its first question. `InboxCommand::AnswerRound` sends one message; answering one at a time (the TUI) sends one each.
- What the user writes to an agent goes through `Core::say` (a prompt, an answer, talk about a question). Add to it, not beside it.
- "Not logged in" is the status warning `login` (`login:<profile>`), raised when a session reports `authentication_failed` and cleared by the first answer from the model under that Claude home. Nothing reads `.credentials.json` for it: on macOS the login is not in that file. A running session picks up a new login by itself (tried on Claude Code 2.1.358).

## A worker's changes

- `WorktreeCommand::LoadChanges` answers the asker with `WorktreeEvent::ChangesLoaded` (`code/worktree_changes.rs`). Not in the snapshot: a screen asks again to refresh. The limits are constants beside the types (`dovetail-api`, `code/worktree/diff.rs`).
- "Since the branch began" is the merge base of the worktree's `HEAD` with both the branch checked out in the main checkout and its `origin` ref, with no fetch. Origin alone would show local `main`'s unpushed commits as the worker's; local alone, what a rebased worker took from origin. Once either holds the branch, only uncommitted work shows. `SyncState::ahead` counts the same way.
- The file list and the patch are two git runs over files a worker may be editing, so each patch section's header is checked against the listed paths; on a mismatch the whole diff is read once more, then fails.
- At most 2,000 untracked files are read (`git add` is quadratic: 25,000 took 11 s). The rest count in `files_omitted`, and their lines are not in `added`.
- Untracked files are marked intent-to-add in a throwaway copy of the index in the runtime folder. The copy keeps the index's modification time, or git could miss a change. It writes nothing of the worker's; git may add the empty blob to the object store.
- Diffs run with no external diff, textconv, hooks or file system monitor. Clean filters in the repo's config still run, as they do for `git status`.

## Files a screen shows

- `WorktreeCommand::LoadFile` answers the asker with `WorktreeEvent::FileLoaded` (`code/files.rs`), off the core loop.
- **The name comes from an agent, so it is not trusted.** A relative name is tried in that agent's folder, then in each repo. Links and `..` are resolved first, and only then is the file checked against the project's repos, its worktrees, the coordinator's folder and the research folder. Only a regular file is opened, at most `MAX_VIEWED_BYTES` of it, and it must be text.

- **Pasted pictures** go to a screen as bytes, not as an event: the window calls `read_picture` (`agents/attachments.rs`) with a file name. The name is not trusted either; only a picture directly in `attachments/` is read. A joined window reads the same folder, as both run on one computer.

## Traps

**Starting programs**
- Whoever starts a program of the user's (a session, a shell, a worktree's setup, a preview, the browser, the editor) must call `dovetail_platform::window::keep_from` on it first. On Linux the window runs without a graphics driver, through variables in its environment. A core inside the window would otherwise hand them on, and the user's browser would draw without the graphics card.

**Screens**
- Every screen has its own event numbers. Send events through `emit` and `send_event`, never to one screen by hand.
- A new event must be placed in `audience` (`engine/screens.rs`): does it change the state, or answer someone? The compiler asks, but only you know.
- An answer that comes from a background job must carry its `asker`. Without one it goes to every screen.
- `ConversationEvent::Page` adds to what one screen has loaded. Sent to another, it would garble its chat.
- What a joined screen may not do is in `refuse_joined`. A new command that uses the terminal, or ends or switches the core, belongs there.

**Notes to agents**
- What Dovetail sends into a session is `EntryKind::ToAgent`, and the window leaves it out. `Notice` is for the user.
- So a failure that only an agent is told of is one the user never hears of. Where the user said yes and it failed, call `fail` too.

**Starting and ending**
- `messages` ending means the core is gone, or this screen was dropped because it stopped reading. `open` again is right for both.
- The socket's file is removed while the core still listens. The other way round, a core that ends could remove the socket of the one that follows it.
- The lock files in the socket folder (`bind.lock`, `home.lock`) stay there. Only the lock on them counts.
- Home's chat belongs to all cores together, and `greeter.lock` lets one write to it. A core takes it at the first message and keeps it until it ends.

**Builds**
- An upgrade replaces `dovetail` and an installed window together, or neither (`app/upgrade`, [ADR 0014](../adr/0014-upgrade-from-inside-the-app.md)). It builds the page with the same steps as `scripts/install.sh`: change both together.
- They are built one after the other. In one `cargo build`, both would link at the same time and need twice the memory.
- Any `dovetail-gui` beside the installed `dovetail` counts as an installed window, also an old one.
- `dovetail_api::BUILD` is a fingerprint of that crate's source. Even a changed comment there makes older builds unable to join. That is on purpose: refusing too often is safe.

## Decisions that bind it

- [ADR 0039](../adr/0039-gui-main-client.md): one core per project, run by the app that opened it first, and it ends with that app.
- [AGENTS.md](../../AGENTS.md): core and screens talk only by messages; protocol JSON stays in `dovetail-driver`; storage goes through one thread.
- [CODING_STANDARDS.md](../../CODING_STANDARDS.md): tests only for what would hurt.
