# Screens

Everything the user sees, presses and reads in the GUI. Last updated 2026-12-28. What is being built: [the first version](../plan/gui-first-version.md).

## What it looks after

- `crates/dovetail-gui/ui/src/`, except `main.tsx`: colours and sizes (`tokens.css`), night and day (`light.ts`), the parts (`parts/`), the screens (`chat/`, `side/`, `home/`, `finder/`, `ask/`) and the keys (`keys.ts`, `useKeys.ts`).
- `crates/dovetail-gui/src/`: `view/`, `format.rs` and `act.rs`.

Platform owns the rest of the crate, the fonts and the Vite setup. The exact split is in the plan, "Who edits what".

## Where it is

- **Job 1c, part 1: done.** `tokens.css`, `light.ts` and the parts that the chat, the sidebar, Home and the simple finder need.
- **Part 2: done.** The chat, the sidebar, Home, the question before leaving, the keys and the finder. Tried in a browser against real cores on scratch folders, and briefly in WebKitGTK. Not tried: the real window, a Mac, memory.
- **Step 2, requests and Stop: done** (task #89). A permission request is answered on the page beside the chat, and Stop or `Ctrl+C` ends a turn. Tried in the window on a virtual display, against a real core with a stand-in for `claude`, and on the sample project. Not tried: the user's own screen, a window joined to a terminal (where the upgrade's yes is off), a Mac, memory with the page open.
- **Parts left for later steps:** `StepRow`, `Steps`, `OptionRow`, `Question`, `AskMore`, `SourceNumber`, `SourceNote`, `AreaTag`, `ProgressRing`, and `FileLink` as a React part (its look is there).

## How the look is kept in one place

- A value is in `tokens.css`. A part's look is in `parts/<Part>.css`, beside `<Part>.tsx`, under its name in the [style guide](../../mock/gui-style-guide/index.html).
- CSS layers follow the guide's family tree: `base, shared, parts, groups, screens, states`. A later layer wins, so nothing needs `!important`. A rule outside a layer beats all of them: do not write one.
- The selection shape is one rule, `.Corners` in `tokens.css`. `Pressable` and `Field` have it, and everything else is built from those two.
- `Message` shows HTML from `format.rs`, and only that. For code, tables and files, `format.rs` must write the class names in `CodeBlock.css`, `Table.css` and `FileLink.css`. A button in it has the classes `Pressable Corners` as well.

## How the chat keeps its place

- Rust hands out a few rows around one message (`view/chat.rs`; the call's `from` is that message's id), the page shows exactly those (`chat/useRows.ts`), and after every change it puts the row being read back where it was.
- Rows are named by their id, never by a number from the top: older messages load above, and the oldest are dropped.
- At the end of the chat, an answer comes up until its first line is at the top of the screen, then grows out of sight. "More below" goes to the very end, and from there the chat follows every line.
- What you typed stays in the box until it shows up in the chat (`chat/Writer.tsx`). So there is nothing to put back when sending fails.

## The working line

- One line above the message box (`chat/Working.tsx`), there for the whole turn and always the same height, so nothing moves. Rust says what it shows (`Chat.now`); only the elapsed time ticks in the page.
- The core does not say when an answer is complete. "Writing" means words arrived in the last 1.5 s (`state.rs`), and the loop in `bridge.rs` looks again when that runs out.
- The clock starts when the window first sees the agent working, as in the terminal app. It starts again after "Waiting for you".

## The page and its requests

- `view/page.rs` says what the page shows. `Page` has two kinds, closed and request; questions, workers and reports become more kinds. `Shown` keeps which item is on it.
- A request is worded from the shape of its input, not the tool's name, so a new tool still reads well. **Every field of the input is on the page:** what the wording does not use is listed below it. Text goes over as text, with the characters nobody can see written as `⟨U+…⟩` (`format::visible`). The page writes no HTML.
- **Opens by itself:** only a request that holds the turn of the coordinator, or of Home's agent on Home. Rust names it (`Closed.due`); `App.tsx` waits until nothing has been typed for 2 s. One that was closed does not come back by itself.
- Permission items that Dovetail raises itself (settings, a task done, an effort, a worker to start or remove, a lock, an upgrade) hold no turn. **Nothing turns orange for them**, so only `n` finds them. A plain question turns nothing orange either, and `n` opens its chat. One agent's questions are one stop.
- Answers are ignored for 0.5 s after a request shows, and a held key does not repeat them: a key pressed for one request must not answer the next.
- "Always allow" lists the rules the core offers, in its words, and they last as long as the session.
- While the keys are in the box, `y` and `d` type letters. The page says "Esc first".

## What the sidebar shows

- `view/side.rs` decides where each thing goes. A task shows once: with its worker, in the queue, or as not started or finished. Research also shows beside a worker on the same task.
- A started task that has no worker stays under "Building now", so it does not disappear.
- The core does not record when a task was finished, so "newest first" goes by the task's number.
- Below 800 px, and below 1680 px while the page is open, the sidebar shows only its pictures, and section names get shorter. `App.tsx` sets the class `rail`. Below 800 px the page lies over the chat.
- A worker that waits with a request opens the request when pressed, and its chat when pressed again.
- Without a connection its lights stand still, and "Thinking" goes away.

## Going somewhere else

- `act::perform` decides. It asks only when this window runs the core, somebody works in it, and the way leads out. `CloseWindow` goes the same way: Platform sends it for the window's own close button.
- Every question is an `Answer::Ask` with the act that a yes sends, so the page decides nothing. One about leaving lies over the window; one from Home's agent waits above the message box and takes no key while the user types.
- When the loop in `bridge.rs` goes to another project, it sends `Answer::Leaving` before anything else. The page drops everything of the last one, so an error stands alone (`trip` in `App.tsx`). A project whose own core ended keeps its chat on screen.
- A first message from Home's agent is shown whole. After the yes the loop keeps it, and sends it once the project's first full state is there. It takes the message out before sending, so a core that comes back cannot get it again. Going elsewhere drops it. If the project does not open, it becomes a draft in that project's message box.

## Home, the keys and the finder

- Home starts anew each time you come to it, with what was said before one step away. While its agent works or waits for you it shows the chat instead, and keeps showing it. Otherwise its question and what waits would never show again after the first message.
- Each key is one line in `keys.ts`, for the places where it holds. A screen says what a key does with `useDoes`; the screen that came last wins.
- `j` and `k` go to the next thing to open while it is in sight, and scroll the text otherwise.
- `Ctrl+C` copies when text is selected, also in the message box, and stops the open chat's turn otherwise.
- The finder looks at names, and for workers also at their job. Not at folders: "home" would find everything under `/home`.

## Traps

- **`dovetail-gui --mock` starts the real core as soon as you leave the sample project.** Set the four `DOVETAIL_*_DIR` to scratch folders first, and a stand-in for `claude`, as in [Platform's notes](platform.md).
- **Home's core has a coordinator too.** Ask `started_at_home`, not who is there.
- **A focused element that is removed sends no `focusout`**, so the hints keep naming its keys. Call `keysGone()` (`useKeys.ts`) when such a screen goes.
- **An effect must not return what `scrollIntoView` returns.** Newer engines give a promise, and React then breaks the page. Write `void` before it.

- **The grain fades out a quarter of the way down in the chat and on the page** (`--grain-end`), as the user asked in [the design](../plan/gui-design-round-2.md). The sidebar and the finder have it from top to bottom. The style guide does not show this.
- **The parts use short class names inside (`.top`, `.body`, `.note`).** In a screen's CSS, reach your own elements with `>`, or you restyle every row.
- **Ids of messages are not always in order.** The sample data gives an answer its id before the messages sent while it was written.
- **`:first-child` in a chat is the first message in the page, not in the chat.** `Thread` has `above` and `below` for that, and `ends` on the last row before a message, so no height depends on a neighbour that is not loaded.
- The grain is a picture made in the page (`data:`), and so is the pattern. The window's content rules must allow `img-src data:`.
- The fonts must be registered as "Atkinson Hyperlegible Next", "Chakra Petch" (500 and 600) and "JetBrains Mono". The packages from Fontsource add "Variable" to two of the names.
- `Notice` closes when its line has run out, so that animation must also run with "reduce motion". It is only invisible then.
- To see the parts in the window's own engine without the app: WebKitGTK through Python (`gi`, `WebKit2` 4.1) under `xvfb-run`. On that virtual screen, medium and bold text is spaced a little wider than in Chrome. Compare on a real screen.

## Decisions that bind it

- [ADR 0039](../adr/0039-gui-main-client.md), and the user's picks in [the design](../plan/gui-design-round-2.md) and [the style guide](../plan/gui-style-guide.md). Where those two differ, the style guide wins.
- Selected is four corners and no fill. Filled is the main thing to press, one at most. Orange waits for the user, green is finished. What works moves, what waits stands still.
- Only `Act::Say` sends a prompt, and `Act::OpenWithMessage` after the user saw the text and said yes.
