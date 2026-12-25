# Plan: Dovetail on macOS (`dovetail-platform`, first part)

**Status: built and on `main` (2026-12-25).** Still to do: step 4, the user's [trial on a Mac](mac-trial.md). Step 6 is not built. Replaces the notes of tasks #77–#83 (2026-12-11).

Goal: the user runs Dovetail natively on their Mac before travelling in a few days. Linux behaviour does not change. **Windows is parked** (user, 2026-12-25: the work machine runs Linux); what we learned about it is kept at the end. New features, including #72 (chat tags filter), wait until this is done.

## What breaks on a Mac today

Read from the code, not yet compiled on macOS. The first CI run gives the real list.

| Area | Where | On macOS today |
| --- | --- | --- |
| File watching | `notify` with `default-features = false` | Likely does not compile: its macOS backend is the feature we turned off. Our filter was also written for Linux's events. |
| Is a process alive | `code/worktree.rs` `pid_alive`, `app/upgrade` build lock | `/proc` is missing, so always "dead": a running worktree setup or build looks abandoned. |
| Take-over check | `sessions/takeover.rs` | Reads a missing `/proc` entry as "ended", so after a restart it would release a session native `claude` still holds. |
| Memory display | `sessions/memory.rs` | No readings. Sessions run uncapped, with the existing warning. |
| Upgrade blockers | `app/upgrade`, `scripts/install.sh` | Helpers still running the binary are not seen; an open app is, through its socket. |
| Clipboard | `app/clipboard.rs` | Copy and paste fail: only `wl-clipboard` and `xclip` are known. |
| Opening links | `app/external.rs` | Fails without `$BROWSER`: `xdg-open` only. |
| Socket folder | `settings/paths.rs` | Falls back to `$TMPDIR`, which is long and which macOS cleans. |

Expected to work as is: Unix sockets, `sh -c`, process groups, signals and Ctrl-Z, symlinks, private file modes, worktrees, kitty graphics, SQLite.

## Decisions

| # | Decision | Why |
| --- | --- | --- |
| P1 | New leaf crate `dovetail-platform`, no workspace dependencies, with only what differs on a Mac: `dirs`, `proc`, `desktop`. Other modules come with Windows. | Keeps the agreed direction (OS code in one place) without spending the few days on seams macOS does not need. |
| P2 | Process facts (alive, parent, memory, start time, executable, command line) go through `proc`: `/proc` on Linux, `sysinfo` (`system` feature only) on macOS. | Agreed 2026-12-11. Fixes four rows of the table at once. |
| P3 | Clipboard on macOS through `arboard`, text and images. Linux keeps its tools. Links open with `open`. | `pbpaste` cannot read images, and Dovetail pastes images. |
| P4 | Sockets on macOS live in `run/` inside the state folder, mode 0700. | Short enough for macOS's 104-byte limit, and not cleaned like `/tmp` and `$TMPDIR`. |
| P5 | `notify` uses `macos_fsevent`; the event filter gets a macOS case and a test. | Needed to compile, and for task lists and live config. |
| P6 | Supported terminal on the Mac: kitty. | The user's preferred terminal, and Dovetail's target. |
| P7 | GitHub Actions on Linux and macOS: build, clippy and tests. | There is no CI, and no Mac toolchain on the Linux machine. |
| P8 | `unsafe` stays forbidden, in the new crate too. | Workspace lint. |
| P9 | The Mac uses the same folders as Linux: `~/.config/dovetail`, `~/.local/share/dovetail`, `~/.local/state/dovetail`. | User, 2026-12-25. Replaces `~/Library/Application Support` from 2026-12-11. |
| P10 | Installed by building from source on the Mac with `scripts/install.sh`; `:upgrade` works the same way. No prebuilt downloads. | User, 2026-12-25. |
| P11 | The Mac starts with empty Dovetail data; the user copies `config.toml` over and adds projects again. No moving of history between machines. | User, 2026-12-25. The database holds `/home/mave/...` paths. |
| P12 | Memory caps work on the Mac with the same `[memory]` settings (`coordinator_gb`, `slice_gb`). Only the enforcement is new: the sampler that already sums a session's process tree kills the largest process under the session when the sum passes the cap, and the session itself only when it is the largest. The existing out-of-memory notices are reused. | The settings are shared, but `systemd-run` enforces them, so on a Mac they would do nothing. Killing a tool before the session matches `OOMPolicy=continue` on Linux. It samples, so a fast spike can pass the cap briefly. |
| P13 | `agy` and slice previews are out of scope. | User on `agy`, 2026-12-25. Previews served the shelved GUI's viewer; the TUI has no key for them. |

## Steps

1. **CI and compile.** Workflow, `notify` feature, whatever else the macOS build reports. ADR 0037.
2. **`dovetail-platform`** with `dirs`, `proc`, `desktop`; move the call sites in the table.
3. **Install:** `install.sh` and `bootstrap.sh` on macOS (no `/proc`, no `systemd-run` failure line), README section.
4. **Try it on the Mac** from a checklist: open a project, coordinator and slice, questions, text and image paste, open a link, quit and resume, take-over, `:upgrade`.
5. **Memory caps (P12).** Built while the user tries step 4. If time runs out this is what slips; sessions then run uncapped with the existing warning.
6. **After the trip:** the guard in `scripts/check.sh` against OS code outside the crate.

## Sessions

| Session | Owns |
| --- | --- |
| **Platform** | `crates/dovetail-platform`, CI, ADR 0037, the macOS build, scripts and README |
| **Core** | call sites in `dovetail-core` and the `dovetail` binary: `proc`, watcher, clipboard, opener, memory caps |

No TUI or driver session: neither crate needs a macOS change that reading the code shows. Platform lands each module's API first, Core moves onto it. Sessions run targeted checks; the coordinator runs `scripts/check.sh` once before the Mac trial.

## New dependencies

macOS only: `sysinfo`, `arboard`. Each gets a row in `docs/implementation-plan.md` §2.

## Risks

1. CI proves it builds and its tests pass, not that it feels right. Only the Mac trial shows that, so it needs to happen before the trip with time left to fix things.
2. `sysinfo`'s start time and command line must be good enough for the take-over check. If either is unreadable the answer must be "unknown", never "ended".
3. Fallback if something is broken while away: `ssh` from the Mac to a Linux machine that runs Dovetail. Works today, without image paste.

## Parked: Windows

Kept so it need not be found again. Git Bash, no PowerShell (agreed 2026-12-11).

- `crossterm` 0.29 never reports a paste on Windows: pasted newlines arrive as Enter. Keyboard flags are Unix-only there.
- IPC needs named pipes (`interprocess`), with an explicit owner-only security descriptor.
- No safe crate found sets a job object's memory limit (`win32job`: working set only; `process-wrap`: kill-on-close only). A watcher of ours could cap both macOS and Windows.
- `canonicalize` returns `\\?\C:\…` (called in 20 files of `dovetail-core`); use `dunce`. `HOME` is normally unset.
- Symlinks need a right: junctions and hard links instead, removed before any recursive delete.
- Find Git Bash through `CLAUDE_CODE_GIT_BASH_PATH` or next to `git.exe`, never `bash` on `PATH`. No `.gitattributes` yet.
- Claude Code's cross-session messaging needs 2.1.234 on native Windows. kitty has no Windows build.
