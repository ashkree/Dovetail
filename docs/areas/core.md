# Core

The part of Dovetail that runs the sessions and saves everything. It has no screen of its own: the TUI and the GUI's window are screens on it. Last updated 2026-12-28. How it is laid out: [architecture](../architecture.md) and [`dovetail-core`'s own page](../../crates/dovetail-core/ARCHITECTURE.md).

## What it looks after

- `crates/dovetail-api`: the messages between the core and its screens, and `apply()`.
- `crates/dovetail-core`: sessions, storage, worktrees, the tools agents call, settings, the project socket.
- `crates/dovetail-tools`: what agents can call, and the messages on the socket.
- `crates/dovetail`: the `dovetail` binary and its subcommands.

## Unfinished or waiting

- **GUI job 1a** of the [plan](../plan/gui-first-version.md), on branch `claude/gui-core-1a`:
  - [x] The TUI and the window start a core the same way (`dovetail_core::start`).
  - [x] A window joins a running core (`dovetail_core::attach`).
  - [ ] One call that joins or starts.
