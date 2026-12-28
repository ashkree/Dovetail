Dovetail's window: a React page in Tauri, on the same core as the terminal UI. The plan is `docs/plan/gui-first-version.md`.

The page holds no state of its own beyond what is on screen. Rust keeps the [`dovetail_api::Snapshot`], makes a small view of it for each part of the screen, and formats the messages.

# Layout

```text
src/
  main.rs      the command line and the window
  host.rs      the connection to a core: opens one, and another when it ends or the user switches
  state.rs     the Snapshot, kept current with dovetail_api::apply
  bridge.rs    the page's three calls, and the loop that handles them and the core's messages
  view/        what each part of the screen needs: side, chat, page, home
  act.rs       everything the user can do, and what each does
  format.rs    messages to HTML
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

# Working on it

- **The window:** `npm ci && npm run build` in `ui/`, then `cargo run -p dovetail-gui -- --mock`.
- **The page in a browser:** `cargo run -p dovetail-gui -- --mock --serve` and, in `ui/`, `npm run dev`; then open <http://localhost:47815>. It reloads as you save.
- **The window with the live page:** `npm run dev`, then `cargo run -p dovetail-gui --no-default-features -- --mock`.
- **After changing a type that crosses over:** `UPDATE_TYPES=1 cargo test -p dovetail-gui types`.

Rust builds without Node: if the page was never built, the window says how to build it. A release build refuses instead.
