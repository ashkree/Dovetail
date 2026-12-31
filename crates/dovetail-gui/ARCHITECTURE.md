Dovetail's window: a React page in Tauri, on the same core as the terminal UI. The plan is `docs/plan/gui-first-version.md`.

The page holds no state of its own beyond what is on screen. Rust keeps the [`dovetail_api::Snapshot`], makes a small view of it for each part of the screen, and formats the messages.

# Layout

```text
src/
  main.rs      the command line and the window
  launch.rs    restarts the program once, with the environment the window needs
  host.rs      the connection to a core: opens one, and another when it ends or the user switches
  connect.rs   finds the core: joins the one that runs, else starts one; checks the dovetail binary
  logging.rs   the window's log, dovetail-gui.log.<date> in the state folder
  state.rs     the Snapshot, kept current with dovetail_api::apply
  bridge.rs    the page's four calls, and the loop that handles them and the core's messages
  view/        what each part of the screen needs: side, chat, page, board, home
  act.rs       everything the user can do, and what each does
  direct.rs    the part of it that needs no agent: tasks, goals, models, settings
  colour.rs    comments and words of the language in a piece of code
  format.rs    messages to HTML
  picture.rs   pasted pictures and their previews, at addresses of their own (picture://)
  serve.rs     the bridge over HTTP, to work on the page in a browser (debug builds)
ui/            the page: React and TypeScript, built by Vite into ui/dist
  src/gen/     the types that cross over, generated from Rust
```

# One change, end to end

```text
 core ── Event ──► host thread ──► loop ── apply ──► State ── view ──► ViewMsg ──► page
 core ◄─ Command ─────────────────  loop ◄────────────────────────────── Act ──────  page
```

A view is sent only when it differs from the one sent before. A chat's view carries no messages, only a revision; when that changes, the page asks for the rows near the screen with `chat_slice`.

# The core behind it

The window joins the core that already runs its project (or Home), and starts one only when there is none. `dovetail_core::open` does both.

| What happens | What the window does |
|---|---|
| The user opens another project | Leaves, waits until a core of its own has stopped, then opens the next. The old project's state is cleared |
| The core says `ProjectEvent::Opening` | The same: Home's agent asked for it |
| A joined core ends | Opens again, which starts a core here |
| It ends for an upgrade (`UpgradeRestarting`) | Only tries to join for up to 30 seconds, so the terminal app gets its project back. Then opens |
| Two cores in a row end within 5 seconds | Stops and says so. Opening the project again starts over |
| The close button would cut off a turn | Asks. The page confirms that the question is on the screen. If it has not, because it crashed or hangs, pressing close again after a second closes |
| The window closes | Leaves, and waits up to 10 seconds for a core of its own |

Sessions run their tools from a `dovetail` binary, never from the window: the one beside the window, else `~/.local/bin/dovetail`. Without one the window can only join.

# How it starts

The program restarts itself once, with the hidden argument `--prepared`, because a running process cannot safely change its own environment:

- **Graphics (Linux):** the web engine reads its settings from the environment. Without `graphics_driver = true` under `[window]` in `config.toml`, no graphics driver is loaded.
- **`PATH`:** an app menu gives a short one, so `claude` or `git` would not be found. Without a terminal, the window asks the user's shell for theirs, for at most 3 seconds.

# Working on it

- **The window on a state of its own:** `scripts/dev.sh --window`. It uses `target/dovetail-dev/`; add `--mock` for sample data.

- **The window:** `npm ci && npm run build` in `ui/`, then `cargo run -p dovetail-gui -- --mock`.
- **The page in a browser:** `cargo run -p dovetail-gui -- --mock --serve` and, in `ui/`, `npm run dev`; then open <http://localhost:47815>. It reloads as you save.
- **The window with the live page:** `npm run dev`, then `cargo run -p dovetail-gui --no-default-features -- --mock`.
- **Memory and processor use:** `scripts/measure-gui.py`, on the release build, with a stand-in for `claude`.
- **After changing a type that crosses over:** `UPDATE_TYPES=1 cargo test -p dovetail-gui types`.

Rust builds without Node: if the page was never built, the window says how to build it. A release build refuses instead.
