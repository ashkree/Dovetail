# Platform

Dovetail runs on Linux and macOS. This area looks after what differs between them, the automatic checks (CI) and installing. Last updated 2026-12-28. Why it is built this way: [ADR 0037](../adr/0037-native-macos.md).

## What it looks after

- `crates/dovetail-platform`: folders (`dirs`), facts about running processes (`proc`), clipboard and link opener (`desktop`).
- `crates/dovetail-gui`: the window, its connection to a core, and the build of its page ([ARCHITECTURE.md](../../crates/dovetail-gui/ARCHITECTURE.md)). Screens owns `src/view/`, `format.rs`, `act.rs` and the rest of `ui/src/`.
- `.github/workflows/ci.yml`: format, lints, build, tests and both install scripts, on Linux and macOS.
- `scripts/install.sh`, `scripts/bootstrap.sh`, and "On macOS" in the [README](../../README.md).

The window's loop (`bridge.rs`) sleeps until the next message, with one timed wake-up: some 1.5 s after words stop arriving, nothing says so, and the working line must still go from "Writing" to "Thinking" (`State::quiet_at` in `state.rs`). The wake-up is counted from the time the views were made at, not from now, or an end in between is lost.

Screens changed `bridge.rs` for task #89: `publish` builds the `page` view from `view/page.rs`, and gives it the host's state, which says whether the window joined a terminal.

Core owns the code that uses the crate, including the Mac's memory limit (`sessions/memory.rs`), the file watchers, and the Linux clipboard (`app/clipboard.rs`).

## Unfinished or waiting

- **The window** ([plan](../plan/gui-first-version.md)): jobs 1b and 1d are built, but for the points below.
- **An upgrade replaces both programs or neither** (Core, `app/upgrade/`). Nobody has run a real one with a window installed yet.
- **On the Mac the window starts from a terminal only.** An entry in Launchpad needs an app bundle. One built on the user's own Mac needs no paid signing, but nobody has tried it.
- **Not tried for real:** a window that is open during `:upgrade`. A test covers it with a stand-in core.
- **The user's [Mac trial](../plan/mac-trial.md):** the TUI works on their MacBook, with no problems reported (2026-12-27). Nobody has opened the window on a real Mac yet.
- **Not known to be tried there:**
  - Pasting and copying: the test that uses the real clipboard is skipped, in CI too.
  - Opening links.
  - The memory limit with a real session.
  - Take-over (continuing a session in Claude Code's own terminal). The checklist tries it twice: once with a normal exit, once with the window closed.
- **Not built:** step 6 of the [plan](../plan/native-platform.md), a check in `scripts/check.sh` that keeps system-specific code inside the crate. A few `cfg!(target_os = "macos")` lines in Core would need an exception or a move.
- **Parked:** `agy` and previews on the Mac, and Windows. The plan keeps what was learned about Windows.

## What the window takes

It was also opened on a real desktop on 2026-12-28 (Hyprland, Wayland without XWayland). It draws correctly without the graphics driver, at scale 1 and 2.

Measured on 2026-12-28 with `scripts/measure-gui.py`: 1440 × 900 in a virtual display, a chat of 2,000 messages, paged to the first message and back. Memory is PSS of the window with its core and the web engine. The target is 500 MB, the limit 600 MB.

| | Without the driver (default) | With it |
|---|---|---|
| Chat open | 243 MB | 407 MB |
| After scrolling through it, 30 s later | 320 MB | 520 MB |
| Three workers moving | 321 MB | 514 MB |
| Most at any moment | 335 MB | 526 MB |

Step 4 has not been measured this way yet. On 2026-12-30, in a cloud container with software graphics, the grammars for the code colours added about 7 MB to the window's own process.

**WebKitGTK 2.52.6 (Ubuntu 24.04) does not start without the graphics driver** in that container: its page process ends with `Could not create default EGL display`, and the window stays blank. `graphics_driver = true` helps. The setup without the driver was measured on 2.54.
| Processor, nothing happens | 0.1 % of one core | 0.1 % |
| Processor, three workers moving | 13.3 % | 38.2 % (*) |

- (*) The virtual display has no graphics card, so the processor plays one. On a real screen this should be lower.
- **The wheel costs much more than the page keys:** without the driver about 90 % of one core at 60 pictures a second, and with three workers moving a whole core at about 40. With the driver it stayed at 60. These are from the version before Home and the keys, in a debug build.

## How both programs are built

`scripts/install.sh` and `:upgrade` (Core, `app/upgrade/`) do the same, in this order. Change them together.

1. **Check** that nothing runs `dovetail` or `dovetail-gui`. Only `install.sh` does this before building.
2. **Look for what the window needs:** `node` and `npm`, and on Linux `pkg-config --exists webkit2gtk-4.1`.
3. **The page first,** in `crates/dovetail-gui/ui`: `npm ci --no-audit --no-fund`, then `npm run build`. A release build of the window refuses to compile without it.
4. **Both programs, from the same source:** `cargo build --release --locked -p dovetail -p dovetail-gui`.
5. **Check again** that nothing runs them, as the build takes minutes.
6. **Copy both beside their places, then rename both.**

They differ in one point. When something for the window is missing, `install.sh` installs the terminal app alone and says so. An upgrade replaces nothing, because a window is already installed and would no longer match.

## Traps

**Both systems**
- "Could not read" must never become "not running". Take-over would then release a session that Claude Code still holds.
- `start_time` is clock ticks on Linux and seconds on macOS. Core stores it and compares it exactly, so changing the unit breaks stored take-overs.
- A test that starts a process must wait until it really runs. `tests/proc.rs` waits for a line of output; without that it failed now and then in CI.
- `install.sh` works out the socket folder itself. Change it together with `dirs.rs`.

**The window**
- Before it starts a core, it compares the build in `dovetail --version` with its own (`dovetail_api::BUILD`). That covers only the source of `dovetail-api`. `dovetail mcp` also uses `dovetail-tools`, so two programs with the same build can still differ in their tools. Do not widen `BUILD` for it: that would refuse joins that work. `scripts/install.sh` must install both programs together instead.
- After `cargo build -p dovetail-gui`, an old `target/debug/dovetail` may lie beside the window and be refused. Build both.
- Try it on scratch folders with a stand-in for `claude`: a script named in `config.toml` (`claude = "…"`) that answers from `plain_turn.ndjson`. It must report its real `cwd` in `init`; otherwise Core believes the coordinator moved and starts a fresh one. To get a permission request on the screen, it prints a `control_request` with the subtype `can_use_tool` and waits for the `control_response`.
- On Linux the window's environment says "no graphics driver". `window::without_driver` leaves what the user has set as it is, and records what it adds in `DOVETAIL_WINDOW_ENV`. `window::keep_from` takes only that away again. Call it for every program of the user's.
- The close button asks before it cuts off a turn, and the page then calls `ask_shown`. If it never does (crashed, hung, or drew nothing), closing again after a second closes. While the question is on the screen, closing again only asks again: Rust does not hear about "Stay", so an old question must not count as open. Tried by killing and by stopping the web engine's process.
- A window on a hidden workspace is not drawn, so a picture of one is plain grey (Hyprland).
- `scripts/measure-gui.py`: run one at a time. Two runs share the web engine's libraries, and PSS then shows too little. Sessions run in systemd units named after the project and the agent, so a trial needs a project name that nobody else has: a second one with the same name kills the first one's sessions.
- Xvfb has no window manager, so `xdotool windowquit` does nothing there. Send `WM_DELETE_WINDOW` to the window itself.
- In the loop, close the inbox before waiting for the core. A core that has just started would otherwise wait in the queue, and nobody would tell it to quit.

**Linux**
- Some machines hide other users' processes (`hidepid`). A refused command line is therefore skipped, not reported as unreadable.

**Mac**
- `sysinfo` hides failures: a fact it cannot read comes back as zero, empty or missing. Check each one, as `proc/macos.rs` does.
- If any process of the user hides its command line, a take-over with no recorded process stays locked. This is deliberate. If the trial shows a session that never unlocks, look here first.
- The temp folder is behind a symlink (`/var` is `/private/var`). Compare real paths in tests.
- The scripts run on bash 3.2, without `/proc`, `ss` or a dependable `readlink -f`.

**CI**
- Macs are scarce. A Mac job that is "cancelled" with no steps never started: it is not a test failure, though the run shows as failed. Rerun it with `gh run rerun <id> --failed`, and push in batches.
- A push that touches only `docs/`, `mock/` or Markdown in the root starts no run. Other Markdown does, because crates and tests read it. If a test starts reading `docs/` or `mock/`, change that filter.
- CI uses the newest stable Rust, so its lints can be stricter than yours.
- `bootstrap.sh` in a scratch `HOME` makes rustup download a second toolchain, unless `RUSTUP_HOME` and `CARGO_HOME` point at the real ones.

## Decisions that bind it

- [ADR 0037](../adr/0037-native-macos.md), with the detail in P1–P13 of the [plan](../plan/native-platform.md): Linux behaviour does not change, same folders on both, kitty on the Mac, built from source, no `unsafe`.
- [ADR 0039](../adr/0039-gui-main-client.md): the GUI becomes the main client, and the Mac trial comes before it.
- [ADR 0034](../adr/0034-worktrees-inside-the-repo.md) and [AGENTS.md](../../AGENTS.md): no tracked file in a user's repo is changed.
- Every new dependency needs a row in the [implementation plan](../implementation-plan.md), §2.
