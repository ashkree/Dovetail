# Screens

Everything the user sees, presses and reads in the GUI. Last updated 2026-12-30. What is being built: [the first version](../plan/gui-first-version.md).

## What it looks after

- `crates/dovetail-gui/ui/src/`, except `main.tsx`: colours and sizes (`tokens.css`), night and day (`light.ts`), the parts (`parts/`), the screens (`chat/`, `side/`, `home/`, `finder/`, `ask/`, `picture/`) and the keys (`keys.ts`, `useKeys.ts`).
- `crates/dovetail-gui/src/`: `view/`, `format.rs`, `colour.rs`, `act.rs` and `direct.rs`.

Platform owns the rest of the crate, the fonts and the Vite setup. The exact split is in the plan, "Who edits what".

## Where it is

- **Job 1c, part 1: done.** `tokens.css`, `light.ts` and the parts that the chat, the sidebar, Home and the simple finder need.
- **Part 2: done.** The chat, the sidebar, Home, the question before leaving, the keys and the finder. Tried in a browser against real cores on scratch folders, and briefly in WebKitGTK. Not tried: the real window, a Mac, memory.
- **Step 2, requests and Stop: done** (task #89). A permission request is answered on the page beside the chat, and Stop or `Ctrl+C` ends a turn. Tried in the window on a virtual display, against a real core with a stand-in for `claude`, and on the sample project. Not tried: the user's own screen, a window joined to a terminal (where the upgrade's yes is off), a Mac, memory with the page open.
- **Step 2, questions and the login line: done** (GUI step 2, task #70). Questions and rounds are answered and dismissed on the page, talked about in the chat, and a missing login shows above the message box. Tried in the window on a virtual display with a stand-in for `claude`: one question, a round closed and opened again, "Explain it", "More ideas", your own words with options added by them, dismissing by key and by mouse, a question taken away from a second screen (also while its answer was being typed), held keys and a double press, the login line coming and going, and windows of 700 and 640 px. Not tried: the user's own screen, a real Claude Code, day mode, a worker or Home's greeter asking, a Mac, memory.
- **Step 3, research and file pages: done** (GUI step 3, task #75). Tried in the window on a virtual display with a stand-in for `claude` and research seeded into a scratch project: a running and a written task, sources by keyboard and mouse, a missing source, the Sources tab, a finding opened whole, a message about the report, an idea dropped and a decision accepted, files inside and outside the project, the finder, and a window 700 px wide. Not tried: the user's own screen, a real research run, opening a web page in the browser, day mode, a window joined to a terminal, a Mac, memory with a long report open.
- **Step 3b, a worker's page: done** (task #72). Its work, its chat and its changes, in three tabs. Tried in Chromium on the sample project at 1750, 1500 and 700 px: opening by mouse, the tabs, a message to the worker while the coordinator's box stays as it is, Stop, a worker that waits for an answer. Not tried: the window itself, a real core, a long diff, day mode, a Mac, memory.
- **Step 4, everything direct: done.** The finder's actions, the line under the message box, the pages for a task, the goals, the usage limits and the settings, colours in code, pasted pictures. Tried in Chromium on the sample project at 1750, 1300 and 700 px, by keyboard; then in the window on a virtual display, on a real core with a stand-in for `claude`: a new task, a worker started and closed, a setting written to `config.toml`, a criterion added, usage. Not tried: the user's own screen, a picture on a real clipboard, real usage limits, a change of model in a real session, day mode, a Mac.
- **Parts left for later steps:** `AreaTag` and `ProgressRing`.

## How the look is kept in one place

- A value is in `tokens.css`. A part's look is in `parts/<Part>.css`, beside `<Part>.tsx`, under its name in the [style guide](../../mock/gui-style-guide/index.html).
- CSS layers follow the guide's family tree: `base, shared, parts, groups, screens, states`. A later layer wins, so nothing needs `!important`. A rule outside a layer beats all of them: do not write one.
- The selection shape is one rule, `.Corners` in `tokens.css`. `Pressable` and `Field` have it, and everything else is built from those two.
- `Message` shows HTML from `format.rs`, and only that. For code, tables and files, `format.rs` must write the class names in `CodeBlock.css`, `Table.css` and `FileLink.css`. A button in it has the classes `Pressable Corners` as well.

## How the chat keeps its place

- Rust hands out a few rows around one message (`view/chat.rs`; the call's `from` is that message's id), the page shows exactly those (`chat/useRows.ts`), and after every change it puts the row being read back where it was.
- Rows are named by their id, never by a number from the top: older messages load above, and the oldest are dropped.
- At the end of the chat, an answer comes up until its first line is at the top of the screen, then grows out of sight. The round arrow above the message box (`parts/ToEnd.tsx`), or `G`, goes to the very end, and from there the chat follows every line.
- What you typed stays in the box until it shows up in the chat (`chat/Writer.tsx`). So there is nothing to put back when sending fails.

## The working line

- One line above the message box (`chat/Working.tsx`), there for the whole turn and always the same height, so nothing moves. It also says "N questions for you" while the open chat's agent has questions that are not on the page, at work or not. Rust says what it shows (`Chat.now`); only the elapsed time ticks in the page.
- The core does not say when an answer is complete. "Writing" means words arrived in the last 1.5 s (`state.rs`), and the loop in `bridge.rs` looks again when that runs out.
- The clock starts when the window first sees the agent working, as in the terminal app. It starts again after "Waiting for you".

## The page

- `view/page.rs` says what the page shows. `Page` has a kind for each thing it shows: a request, a round (`view/round.rs`: one question, or the open ones of a round), a research task (`view/report.rs`), a worker (`view/worker.rs`) and a file (`view/file.rs`). `Shown` keeps what is on it. A file lies over everything, and closing it brings back what was under it.
- A request is worded from the shape of its input, not the tool's name, so a new tool still reads well. **Every field of the input is on the page:** what the wording does not use is listed below it. Text goes over as text, with the characters nobody can see written as `⟨U+…⟩` (`format::visible`). The page writes no HTML.
- **Opens by itself:** only what the coordinator asks, or Home's agent on Home: a request that holds its turn first, then a question. Rust names it (`Closed.due`); `App.tsx` waits until nothing has been typed for 2 s, and for a question also while the message box holds text, which would become words about it. One that was closed does not come back by itself.
- Permission items that Dovetail raises itself (settings, a task done, an effort, a worker to start or remove, a lock, an upgrade) hold no turn. **Nothing turns orange for them**, so only `n` finds them. A question turns nothing orange in the sidebar either; `n` opens it on the page and goes to the asker's chat. A round is one stop, and each question asked alone is its own.
- Answers are ignored for 0.5 s after a request shows, and a held key does not repeat them: a key pressed for one request must not answer the next.
- "Always allow" lists the rules the core offers, in its words, and they last as long as the session.
- While the keys are in the box, `y`, `d`, `x` and the numbers type. The page says "Esc first".

## Research and files on the page

- **What the snapshot does not keep, the view asks for** (`Shown::wanted`, called by `bridge.rs`): the report and the list of findings, and again when they change. `Shown::take_in` drops an answer for anything that is no longer on the page.
- A report reaches the page as HTML from `format::report`, which turns `[F3]` and `[S2]` into numbered buttons. `parts/Words.tsx` is the one place HTML goes into the page; a test refuses it anywhere else.
- **The open source is put into the report's own words** (`underSentence` in `page/Report.tsx`): after the sentence, or after a whole table. It is a portal into an element that React does not know, so it is taken out again before the words change.
- The page remembers each report's tab, scroll and open source, so a file opened over it does not lose your place.
- **A report's choice is only what the core stores**: an idea or a decision (`InboxKind::Proposal`), answered as in the terminal app. There are no options to pick between, and no "Find out". The core expires these at a restart.
- "About the report" puts one line in front of your words that names the report, and sends them as `Act::Say`. Nothing is added that you cannot see in the chat.
- **File names in words are buttons** (`format::file_ref`): in a sentence a name needs a folder and an ending, or an ending and a line. In code marks a known ending is enough.
- A file page holds at most 1,000 lines; a report or a full text is cut at 200 KB.
- A full stop can wrap to the next line after a file link or a number. The engine allows a break there, and a word joiner does not stop it.

## A worker's page

- **Its chat is a tab on its page, and the coordinator's stays where it is.** It is a view of its own (`ViewMsg::Beside`), so that words arriving do not send the changes along again. One chat never shows twice: opening a worker's page takes its chat out of the open place, and `OpenChat` for it closes the page. The open place still shows a worker's chat when you talk about its question.
- **Two message boxes can be on the screen.** `useDoes(does, part)` holds only while the keys are in `part`, and then goes first. Without it `Enter` in one box would send the other's text. `Ctrl+C` on a worker's page stops that worker, never the coordinator.
- **The changes are asked for** when the page opens and whenever the core has looked at the worktree again (`WorktreeInfo::checked_ms`), one question at a time. Opening the page and "Read them again" also send `WorktreeCommand::Refresh`: the core gathers commits and pull requests only when asked.
- Files open by themselves up to 200 lines together, until you open or close one. Only open files take their lines to the page.
- A worker that is closed while its page is open keeps the page, without a chat.

## What is done directly

- **`direct.rs` has all of it**, as `Act::Direct` with the project's id: every project counts its tasks and criteria from one, so one for another project is refused. What cannot be taken back asks first (`sure`), with the question the page already has for leaving.
- **A list of choices is made in Rust** (`view/board.rs`, `Offer`): its words, whether it is so now, and the act behind it. The finder shows any such list, and the page never puts a model's name or a setting together itself.
- **The finder has steps** (`finder/modes.ts`): `Pick` is a list, `Write` is something to type. A page opens one with `use(OpenFinder)`. So no page has a text field for these. What is on the page comes first in the finder, under its name.
- After something that just happens, the keys go back to where they were. After a question or a new page they do not.
- `Shown.board` is the task, the goals, the usage or the settings on the page. Usage and settings are not in the snapshot: they are asked for when the page opens.
- **Settings are a closed list** in the core (`app::Setting`). Which program runs, which account is billed and what sessions may do is not in it; the page names the file for the rest.
- `n` goes to the goals when nothing else waits and a criterion is said to be met.
- A worker started here is named after its task's title and gets "Do this task." as its brief: the core adds the task and its notes. With several repos, the task's page offers one start for each.
- **Code has two colours**, comments and the language's own words, as in the style guide. `colour.rs` finds them with `syntect`. TypeScript takes JavaScript's grammar; TOML has none. Long pieces stay plain, because a message is made anew with every word that arrives.

## Pictures

- **Three ways in.** A paste without text asks the core for the clipboard. A pasted line that begins like a path, and files dropped on the window (`main.rs`, then `Answer::Dropped`), go to the core as `Act::PasteText`. What is no picture comes back as `Answer::Text` and is typed at the cursor.
- Beside the box, a picture stays until its message has arrived in the chat.
- **A view has only a picture's name** (`chat::Picture`). The page's `<img>` asks for `picture://localhost/<name>`, and with `?small` for a preview (`src/picture.rs`). In a browser it is `/bridge/picture/<name>`. So the full picture is read only when it is opened.
- **Previews are made in Rust**, one at a time, as PNGs of 192 by 144, and the last 100 are kept. `SMALL` is twice the size in `Pictures.css`: change both together.
- **The core decides what is shown** (`dovetail_core::read_picture`): a plain file name, directly in `attachments/` once links are resolved, whose first bytes are PNG, JPEG, GIF or WebP. The content rules allow `picture:` for images only.
- The core deletes the pictures of an archived agent. A thumbnail then says "Not available".
- Tried in Chromium on a real core with a stand-in for `claude`, and in the Mac's web engine: previews, the full picture, and dropped files handed in by a test. Not tried: a drop by hand, WebKitGTK, a picture on a real clipboard, day mode.

## Questions

- A number picks. A question asked alone is answered at once. In a round the picks stay in Rust (`Shown.picks`) until every question has one, then go as **one** message (`AnswerRound`); `y` takes the recommended answer for the rest and sends. The page opens a round on its first question without a pick.
- The last number is your own words. Text not sent is kept in the page for as long as the window lives.
- **Talking** ("Explain it" `e`, "More ideas" `m`, "Talk about it" `i`): the message box says "About …", and `Writer.tsx` then sends `TalkAbout` instead of `Say`. The question stays open and the picks stay. The page only makes way where it covers the chat (below 800 px), and "Open it" leads back.
- **Dismiss** (`x`, or the button): the first press asks at the foot of the page, where it is always in sight; the second takes away the one question shown. Anything else takes the asking back. The second press is refused for 0.5 s, so a double click is one press.
- `Shown.round` remembers which questions came to the page. One answered elsewhere or taken back is said to be gone, and an act for it sends nothing. What was typed for it is shown ("You had typed: …").
- A new question, a new option, or one question more or less takes no answer for 0.5 s, like a request.
- The login line is the core's warning (`Warning::is_login`), shown in every chat of the project, and goes when the core takes the warning back.

## What the sidebar shows

- `view/side.rs` decides where each thing goes. A task shows once: with its worker, in the queue, or as not started or finished. Research also shows beside a worker on the same task.
- A started task that has no worker stays under "Building now", so it does not disappear.
- The core does not record when a task was finished, so "newest first" goes by the task's number.
- Below 800 px, and below 1680 px while the page is open, the sidebar shows only its pictures, and section names get shorter. `App.tsx` sets the class `rail`. Below 800 px the page lies over the chat.
- A worker that waits with a request opens the request when pressed, and its page when pressed again.
- Without a connection its lights stand still, and "Thinking" goes away.

## Going somewhere else

- `act::perform` decides. It asks only when this window runs the core, somebody works in it, and the way leads out. `CloseWindow` goes the same way: Platform sends it for the window's own close button.
- Every question is an `Answer::Ask` with the act that a yes sends, so the page decides nothing. One about leaving lies over the window; one from Home's agent waits above the message box and takes no key while the user types.
- When the loop in `bridge.rs` goes to another project, it sends `Answer::Leaving` before anything else. The page drops everything of the last one, so an error stands alone (`trip` in `App.tsx`). A project whose own core ended keeps its chat on screen.
- A first message from Home's agent is shown whole. After the yes the loop keeps it, and sends it once the project's first full state is there. It takes the message out before sending, so a core that comes back cannot get it again. Going elsewhere drops it. If the project does not open, it becomes a draft in that project's message box.

## Home, the keys and the finder

- Home starts anew each time you come to it, with what was said before one step away. While its agent works or waits for you it shows the chat instead, and keeps showing it. Otherwise its question and what waits would never show again after the first message.
- Each key is one line in `keys.ts`, for the places where it holds. A screen says what a key does with `useDoes`; the screen that came last wins.
- **One press does one thing.** A key that answers, sends or presses is in `ONCE` (`useKeys.ts`), and `Pressable` ignores a held `Enter`. A new one goes there too.
- **The keys never jump out of typing.** One question and a round are one React tree, so a field being typed in is not made anew. When a field with the keys goes away, call `fieldGone()`: keys are then not commands until typing has paused. The page takes the keys only when asked within the last second, and not from a field with something written in it (`page/open.ts`). A page that goes while it has the keys hands them to the one that takes its place (`stayOnPage`).
- `j` and `k` go to the next thing to open while it is in sight, and scroll the text otherwise.
- `Ctrl+C` copies when text is selected, also in the message box, and stops the open chat's turn otherwise.
- The finder looks at names, and for workers also at their job. Not at folders: "home" would find everything under `/home`.

## Traps

- **`dovetail-gui --mock` starts the real core as soon as you leave the sample project.** Set the four `DOVETAIL_*_DIR` to scratch folders first, and a stand-in for `claude`, as in [Platform's notes](platform.md).
- **Home's core has a coordinator too.** Ask `started_at_home`, not who is there.
- **Trying it on a virtual display:** `Trial` in `scripts/measure-gui.py` starts the window; `xdotool` presses. To change something from outside, as a terminal would, connect to `run/<project>.sock`, send `{"id": 1, "body": {"kind": "attach", "build": …}}` with the build from `dovetail --version`, then bare `Command` lines.
- **The key hints under the message box wrap in a narrow chat.** `ChatPane.css` keeps room for two lines below 570 px, so the box does not move. A third hint line would move it again.
- **`Trial`'s virtual screen is 1280 px wide**, and the window 1440: a scripted pointer never reaches the right edge. Make the window 1280 first (`xdotool windowsize`).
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
- Only what the user writes or asks in their own name is sent as their message: `Act::Say`, `Act::TalkAbout` ("Explain it" and "More ideas" are it too), and `Act::OpenWithMessage` after the user saw the text and said yes. An answer, a dismissal and an allow are direct: the core tells whoever asked. A test in `act.rs` goes through every act.
