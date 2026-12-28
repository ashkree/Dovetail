# The GUI becomes the main client, built with React and Tauri; the TUI stays until it is ready

**Status: Accepted, being built** ([plan](../plan/gui-first-version.md)). Approved by the user as written on 2026-12-25; changed with the build plan on 2026-12-28 ([below](#changed-with-the-build-plan)).

Supersedes:
- [ADR 0030](0030-tui-main-client.md) on the client: the TUI as the main client (point 1), the shelved GUI (point 2), the reader page (point 4) and the order of work (point 7). Point 9 stands: previews stay dropped.

Brings back [ADR 0023](0023-gui-hosts-the-core.md), the Tauri window that hosts the core, with the change in point 3 below.

Evidence: [the memory test](../spikes/gui-tauri.md), [the feature audit](../research/feature-audit.md), and the mock in `mock/gui-next/index.html`.

## Why now, after going back to the TUI in November

ADR 0030 dropped the GUI for reasons that were right about that GUI. Each needs an answer:

| What was wrong | Answer now |
|---|---|
| The mouse came first | The TUI's vim keys, `Space` shortcuts and `Ctrl-K` finder carry over. Everything works without a mouse. |
| Slow to start | The test showed the chat 0.2 s after launch, without the real core |
| About 510 MB of memory | The test peaked at 277 MB with 2,000 messages, without the real core |
| Not intuitive or appealing | The look was chosen by the user, variant by variant, in the mock |
| Outside the terminal | Accepted. A terminal can be built in if it is missed |

What the GUI gives in return: real typography, which the user needs to read comfortably, and freedom in layout.

## Decision

1. **The GUI is the main client.** New screens are designed for it.
2. **The TUI keeps working and gets fixes only**, until the user says the GUI is ready. Then it is removed.
3. **React in a Tauri window, with the core in the same process** (ADR 0023). One change: the Rust side keeps the chats and formats the messages, and the page asks for the ones it needs.
4. **The page never holds messages far from the screen.** It has the visible ones and a few spares above and below, so that scrolling shows no gaps.
5. **Memory: 500 MB is the target and 600 MB the limit**, for the app, the core and the web engine together, without Claude Code's own sessions. It is measured with `measure.py` from the test, or its successor, before each release.
6. **On Linux the graphics driver stays off by default**, with a setting to turn it on. This depends on the check on a real screen (below).
7. **The look is the mock's**: plain black, thin lines, Dusk purple on buttons and small marks, amber for "look here", Atkinson Hyperlegible at 16 px.
8. **It is built around the workflow.** Opening it lands on the greeter. In a project: the coordinator's chat, the plan with Go in it, and a side column with only the areas that have something to do. A feature gets a screen when a step of the workflow needs it. The feature audit decides what carries over.
9. **The separate reader page is dropped.** The GUI reads long reports itself.

## Changed with the build plan

Approved by the user with the plan's go, 2026-12-28:

- **Point 3: the window joins a core that already runs.** If a TUI has the project open, the window connects to its core through the project's socket instead of starting one. The user wants both open at once, and to see sessions that are already running. This is not `dovetail serve`: no process of its own, and the core still ends with the app that started it.
- **Point 7: the look** is the [picked design](../plan/gui-design-round-2.md) with its [style guide](../plan/gui-style-guide.md): grey with a hint of blue, soft colours that each mean one thing, single lines, corner marks for what is selected, 15 px.
- **Order of work:** the Mac trial is done. The check on a real screen happens with the plan's step 1. The decisions on the feature audit are not needed first, because the first version leaves those features to the TUI.
- **The GUI comes before areas**, because the user wants to use it now.

## Order of work

1. The user's Mac trial, and fixes from it.
2. The user's decisions on the feature audit.
3. A check on a real screen: scrolling with the driver off, on the user's monitors and on a Mac.
4. A build plan in `docs/plan/`, for the user's OK.

## Left open

- **Areas first, or the GUI first?** The GUI's main screen shows areas, and areas belong to the backend rework (ADR 0038). Settled: the GUI first (above).
- **Dovetail on a phone.** The mock has a phone layout, but a Tauri window runs on the computer only. A phone would need the core to serve a page (`dovetail serve`), which stays parked.

## Consequences

- New dependencies, each needing a row in `docs/implementation-plan.md` §2 when it is added: `tauri`, `react`, `react-dom`, the build tool `vite`, three fonts. `react-markdown` is not needed, because Rust formats.
- Messages contain text from outside. The page shows any HTML in them as plain text and drops unsafe links, with tests for both.
- `AGENTS.md` (reading order, scope, constraints, low-memory rule), `docs/architecture.md` and ADR 0030's header were changed to match.
- The code on `gui-shelved` is a reference, not a starting point: it loaded every message into the page.

## Alternatives rejected

- **Stay with the TUI.** It reads worse, and the user wants the freedom in layout.
- **A native Rust GUI.** It could use less memory: the egui test in November peaked at 216 MB, measured another way. The user chose React with Tauri.
- **Bring the shelved GUI back as it was.** It has the old look, no areas, and the 510 MB.
