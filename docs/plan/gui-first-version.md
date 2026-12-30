# The first real version of the GUI

**Status: being built. Steps 1 and 2 are on `main`.** Written 2026-12-27, approved 2026-12-28: "Start building the first gui version. If possible make it so that i can get the GUI with the TUI already running." Progress is in [Steps](#steps).

**Goal:** a Dovetail window the user can work in every day, with the [picked design](gui-design-round-2.md), on the Dovetail that exists today.

## Keywords

| Word | Meaning |
|---|---|
| Core | The part of Dovetail that runs the sessions and saves everything. It has no screen of its own |
| Worker | Today's worker session: one job, one copy of the code ("slice" in the code). [Areas](../adr/0038-areas.md) replace workers later |
| Page | What opens beside the chat: a question, a worker, a report, a file |
| Direct action | Something you press that Dovetail does by itself, without the AI |

## In short

- **It starts now, on today's core.** The parts of the design that need areas (one plan with one go, the build queue, notes) come with the backend rework and fill the same places on screen.
- **Two small additions to the core** make questions work as the user asked: options you can pick, and talking about a question while it stays open.
- **Nothing you press goes through the AI**, unless it is a message you send.
- **You can try it after step 1**, not only at the end.
- **The TUI stays as it is**, and the window can open beside it on the same project ([below](#beside-the-terminal-app)).

## What you see, and where it comes from

| In the design | In the first version | Later, with areas |
|---|---|---|
| The chat with the coordinator | Complete | |
| Building now: a build and its areas | The running workers, each with its job, what it is doing now, and its to-do list as the bar | One build with its areas under it |
| Queue: approved plans | Workers waiting for a free place | Whole builds, in an order you can change |
| Being planned | Tasks not started yet | Plans that wait for your answers or your go |
| Research | The questions being researched and their reports. Progress counts findings, not questions | Progress per question, and what a helper is reading now |
| Finished | Finished tasks and reports, newest first | Finished builds |
| Questions on the page, with options | Complete, with the additions below | |
| Talk about a question | Complete, with the additions below | |
| An area's page: work, chat, notes | A worker's page: work, chat, changes | Notes |
| Colours per area | Each running worker takes one of the six soft colours, so you recognise it on every screen | Each area keeps its own |
| Home and its projects | Complete: the greeter's chat, and projects opened and added directly | |

**Not in the design yet, and needed.** I would add them in its style and show them while building:

- **A permission request**: shown like a build's question, with Allow, Always allow and Deny.
- **Model, effort and permission mode**: at the right end of the line under the message box, for example "Opus, high, asks first". Pressing it opens a short list.
- **"Claude Code is not logged in"**: a line above the message box with what to do. This is what stopped the user on the Mac.

**Not in this version; the TUI still has it:** the canvas and maps, side chats and tangents, effort screens, the activity feed, take-over, the automatic upgrade.

## Beside the terminal app

The user, 2026-12-28: "make it so that i can get the GUI with the TUI already running", and it should "pick up existing work, like a session thats already running".

**One core per project, and the window joins it.** Whoever opens a project first runs its core. A window that finds one running joins it through the project's socket and gets what the TUI gets: the full state, then every change. No session stops or starts for it.

```
 terminal app (first)                 window (second)
 +---------------------------+        +------------------+
 |  TUI  <--- core --------------------->  the page      |
 |             |             | socket |                  |
 |          sessions         |        +------------------+
 +---------------------------+
```

| When you open the window | What happens |
|---|---|
| The TUI has the project open | It joins. Both show the same chat, live, and you can type in either |
| The TUI is closed | The window runs the core. Chats, tasks and reports are all there, and sessions continue where they stopped |
| The TUI has another project open | Each runs its own. Nothing is shared |
| Both on Home | It joins too, so that one greeter chat is never run twice |
| One of the two is an older version | The window says so, and what to do: close both and open them again |

- **Closing the window** ends nothing while the TUI runs the core.
- **The window asks before it cuts off a turn.** When it runs the core itself and an agent is working, closing it, going Home or opening another project asks first, as the TUI does. When it only joined, nothing stops, so it does not ask.
- **After `:upgrade` in the TUI,** the window waits for the TUI to come back before it starts a core of its own, so the TUI is not shut out of its own project.
- **The greeter's chat has one writer.** The first app you write to it in keeps it until that app closes. The others say so instead of mixing up two chats.
- **Closing the TUI, or opening another project in it,** ends its core, so a turn that is running is cut off, as today. The window waits, starts its own core and carries on from there.
- **The other way round is not built:** with the window first, the TUI still says that the project is open. It would need the terminal for things the window's core cannot give it.
- **Claude Code sessions started outside Dovetail** (in a terminal, or in Claude's own app) are not picked up. Dovetail does not know them today either.

How it works in the code:

- `SocketRequestBody::Attach { build }`: the connection then carries `ServerMsg` lines out and `Command` lines in. `build` is a fingerprint of the source of `dovetail-api`, where all messages are, and must be equal. It needs no git and covers uncommitted changes. The message types change too often for a hand-kept version number.
- `dovetail_core::attach(...)` returns the same `CoreLink` as `spawn`, so the window's code does not care which one it has.
- **Each screen has its own numbering.** An answer to one screen (a paste, a path list, a failed command) goes to that screen only.
- **A joined screen cannot** quit the core, switch its project, or borrow the terminal (editor, take-over). `Quit` only leaves.
- A joined screen that stops reading is dropped. It must never slow down the core.

## Direct actions

The rule, from the user on 2026-12-27: "actions that don't need intelligence don't have to go through the AI and can just be triggered directly."

How you can tell: **if the AI is involved, you see it as your message in the chat. If not, it just happens.**

| Direct, at once | Goes to the AI, as your message |
|---|---|
| Open or add a project, add a repo, choose its account | Anything you type in a message box |
| Answer a question, allow or deny a request | "Explain it" and "More ideas" under a question |
| Start a worker on a task, stop it, close it | Asking for a plan or for research |
| Create, rename, reorder or finish a task | |
| Approve or return a goal's criteria | |
| Switch model, effort or permission mode | |
| Open a file, a report, a source, a link; copy | |
| Handoff, fresh start, usage, settings | |

- **An answer you pick goes straight to whoever asked.** The coordinator does not read it first and pass it on.
- **A worker is an AI, so starting one uses it.** The press itself does not: no session has to understand what you meant.
- **The finder (`Space`) lists every direct action by name**, so each has a key, a mouse press and a name.
- **The code enforces it.** All presses and keys become one list of actions, `Act`. Only what you write or ask in your own name can send a prompt (`Act::Say`, and `Act::TalkAbout` for talking about a question), and a test goes through the whole list to prove it.

Most of these already exist as commands in the core. New: editing or removing a criterion, and changing settings without the AI proposing it.

## Questions you can talk about

The user, 2026-12-27: "it's often not enough for me to just read the options. I want to still be able to use the chat to either get more context or get more ideas or talk about my own idea."

Today the coordinator writes its questions as a numbered list in the chat, and a question in the inbox is only text. So the core needs this:

| Addition | What it does |
|---|---|
| Options on a question | `core_ask_user` takes a list of options, each with a label and one line of why, the recommended one first. Several questions can form one round |
| Answer a round at once | One message with all answers. Otherwise the coordinator starts working after your first answer |
| A message about a question | A command of its own, `InboxCommand::TalkAbout`: the core gives the agent that asked the question and its options with your words, and the chat shows "About ..." |
| An option from the talk | A new tool lets the coordinator add an option to an open question. It appears marked "new" or "yours", and a number picks it |
| The coordinator's instructions | "Ask as a round of questions with options" replaces "ask as numbered questions in your reply" |

The question stays open while you talk, and what you already picked stays picked. An ordinary message leaves it open too; the agent takes back one the chat has settled (decided 2026-12-28, ADR 0007). The TUI shows the options as numbered text, so questions work there too.

## How it is built

```
 one window, one process
 +-----------------------------------------------------------+
 |  the page (React)          only what is near the screen   |
 |     ^ views                          | Act                |
 |     |                                v                    |
 |  dovetail-gui (Rust)       keeps the Snapshot, formats    |
 |     ^ Event                          | Command            |
 |     |                                v                    |
 |  dovetail-core             unchanged, on its own thread   |
 +-----------------------------------------------------------+
        sessions call the `dovetail` binary, as today
```

- **`crates/dovetail-gui`**, its own binary. If it were inside `dovetail`, every session's helper process (`dovetail mcp`, `dovetail hook`) would load the web engine too.
  - `main.rs`: the window and the web engine's settings, including the graphics driver switch.
  - `host.rs`: joins a running core or starts one, forwards commands, and does so again when you open another project or the core it joined ends. The TUI restarts its whole process for that; the window stays open.
  - `state.rs`: the `Snapshot`, kept current with the existing `dovetail_api::apply`. The page has no copy of that logic.
  - `view/`: turns the snapshot into what a screen needs: `side.rs`, `chat.rs`, `page.rs`, `home.rs`. When areas come, mostly these files change.
  - `format.rs`: messages to HTML with `pulldown-cmark`, and code colours.
  - `act.rs`: the `Act` list and what each one does.
- **`crates/dovetail-gui/ui`**: React and TypeScript. `keys.ts` is the one table of keys; `chat/`, `side/`, `page/`, `finder/`, `home/` are the screens; the colours and sizes come from the mock.
- **Types for the page are generated from Rust** (`ts-rs`), so the two cannot drift apart, as they did in the first GUI.
- **Starting the core** moves from `crates/dovetail/src/tui.rs` into `dovetail-core`, so both apps start it the same way.
- **Changes on a worker's page**: a new `WorktreeCommand::LoadChanges` gives the files and lines changed since the branch began. The core has only the counts and the pull request today.

### How the two halves connect

The page knows only these, all generated from Rust. Platform makes them with the first few fields; Screens fills them.

| Call | What it does |
|---|---|
| `subscribe(channel)` | Sends the page a `ViewMsg` whenever something it shows changes: first everything, then only the part that changed (`Side`, `Chat`, `Page`, `Home`, `Host`) |
| `chat_slice(agent, from, count)` | Formatted messages for the rows near the screen, and how many there are |
| `act(Act)` | Everything the user does. Returns at once; what follows arrives as a `ViewMsg` |

`Host` says who runs the core (this window, the TUI, or nobody yet) and what the user can do when joining failed.

**It also runs on the mock core** (`dovetail-gui --mock`), which hands out the same `CoreLink`. So the screens are built and checked without real sessions, and before the core's part is ready.

**Who edits what in `crates/dovetail-gui`**, so that two areas never write the same file:

| Platform | Screens |
|---|---|
| `Cargo.toml`, `build.rs`, `tauri.conf.json`; `src/main.rs`, `host.rs`, `state.rs`, `bridge.rs`; `ui/package.json`, `ui/index.html`, `ui/*.config.ts`, `ui/src/main.tsx`; the fonts | `src/view/`, `format.rs`, `act.rs`; everything else in `ui/src/` |

**The look** comes from the [style guide](gui-style-guide.md): its values become `ui/src/tokens.css`, and its parts keep their names. Screens and layout come from the [mock](gui-design-round-2.md). Where they differ, the style guide wins. The user is still marking the guide, so a part's look must be changeable in one place.

### New dependencies

| Dependency | Reason |
|---|---|
| `tauri`, `tauri-build` | The window (ADR 0039) |
| `tauri-plugin-dialog` | The system's folder picker, to add a project by mouse |
| `syntect` | Colours in code blocks, made in Rust so the page stays small |
| `ts-rs` (tests only) | The generated types |
| `react`, `react-dom` | The page (ADR 0039) |
| `vite`, `typescript` and React's `vite` plugin (build only) | Building the page |
| Fonts: Atkinson Hyperlegible Next, Chakra Petch, JetBrains Mono | The picked look, shipped inside the app: nothing is loaded from the internet |

## Steps

Each step ends with something the user can open.

| Step | What works after it | Who |
|---|---|---|
| **1. The window** | Your real project opens, also beside a running TUI: chat with the coordinator, answers arriving live, the sidebar, Home, switching projects | Core: shared start, joining. Platform: crate, window, checks. Screens: chat and sidebar |
| **2. What waits for you** | Requests, questions with options, talking about a question, the login line, `n` | Core: the additions. Screens: the page |
| **3. The page** | Workers with their chat and changes, research reports with sources, files named in the chat | Core: changes. Screens: the rest |
| **4. Everything direct** | The finder with every action, model and mode, settings, usage, code colours, pasted pictures | Screens, a little Core |
| **5. Daily use** | Install on Linux and the Mac, memory measured, the notes in `docs/areas/` | Platform |

- **Dovetail's own coordinator leads from here** ([handover](#handover-to-dovetails-coordinator)). "Who" names the area: each job goes to a worker that reads that area's page in [`docs/areas/`](../areas/) first and updates it at the end.

**Step 1, job by job:**

| Job | Area | Needs | State |
|---|---|---|---|
| 1a. Start the core from `dovetail-core`; join a running one | Core | | **Done** 2026-12-28 |
| 1b. The crate, the window on the mock core, the three calls, the checks on Linux and the Mac | Platform | | **Done** 2026-12-28 |
| 1c. The parts, the chat, the sidebar, Home, the keys | Screens | 1b's first push (the parts need nothing) | **Done** 2026-12-28 |
| 1d. The real core in the window: join, start, switch project, take over when the TUI closes; install | Platform | 1a, 1b | **Done** 2026-12-28 |
| 1e. Review against this plan, memory measured, installed on the home computer, then the user tries it | Coordinator | all | Reviewed, measured and tried beside a real TUI 2026-12-28. The user is trying it |

**Step 2, job by job:**

| Job | Area | State |
|---|---|---|
| 2a. Options and rounds on a question, talking about one, options added and questions taken back by the agent, the login warning | Core | **Done** (`9c87a70`, `df851a7`) |
| 2b. Permission requests on the page, and Stop | Screens | **Done** (`bb89b37`) |
| 2c. Questions on the page: rounds, talking, dismissing, the login line, `n` | Screens | **Done** 2026-12-30 (task #70). The user has not tried it |

**Step 3, job by job:**

| Job | Area | State |
|---|---|---|
| 3a. A worker's changes since its branch began | Core | **Done** (`dff836f`, `83c8a3e`) |
| 3b. A worker's page: work, chat, changes | Screens | **Done** (task #72). Not tried in the window or against a real core yet |
| 3c. Research tasks and reports with their sources, files named in the chat | Screens, a little Core | **Done** 2026-12-30 (task #75). The user has not tried it |

**Step 4, job by job:**

| Job | Area | State |
|---|---|---|
| 4a. A permission mode set directly, criteria reworded and removed, settings changed without the AI | Core | **Done** |
| 4b. The finder with every action, the line under the message box, a task, the goals, usage, settings | Screens | **Done**. Tried in the window on a virtual display, on a real core with a stand-in for `claude` |
| 4c. Code colours, pasted pictures | Screens | **Done**. A real clipboard is not tried yet |

**Installed on the home computer** on 2026-12-28, as the user asked. Their yes covered that one time. The Mac and the work computer were not included.

- **Between steps 1 and 2 the user tries it** on their own screens. That is also the check on a real screen that ADR 0039 asks for: scrolling with the graphics driver off, on Linux and on the Mac.
- **What the check of step 1 showed** (2026-12-28, release build, scratch folders, a stand-in for `claude`): writing from both sides, closing either one, taking over, and the question before cutting off a worker all work. With 2,000 messages it takes 243 MB, and 335 MB at most. On the home computer's own desktop (Hyprland, Wayland) it draws correctly without the graphics driver; how scrolling feels is for the user to say.
- **Waits for the user's word:** ADR 0014 should say that an upgrade replaces the window too, or nothing.
- During development it runs on scratch projects with Dovetail's state under `target/`. It opens the user's real projects only when the user starts it.

## Handover to Dovetail's coordinator

On 2026-12-28 the user moved the lead of this plan from a session in the Claude desktop app to Dovetail's own coordinator. Dovetail's coordinator on the home computer leads it since 2026-12-30. The desktop session starts nothing more on the window. All its work is on `main`, and what its Core, Platform and Screens sessions knew is in [`docs/areas/`](../areas/).

**Where it stands**

- Steps 1 and 2 are on `main`. A blocked agent can be answered in the window: requests, questions and rounds. What was tried is in [the Screens notes](../areas/screens.md#where-it-is).
- The user is trying step 1. Still to hear from them: does scrolling feel smooth without the graphics driver (`graphics_driver = true` under `[window]` in `config.toml` turns it on), and is it right that Home starts fresh each time?
- The installed build is `20e17a8`. Newer on `main`: notes to agents stay out of the chat, a failure after the user's yes is shown to them, a crashed window can be closed, `dovetail upgrade` refuses early, and the steady working line.
- **Installing the newer one needs the user's yes.** Both programs are replaced together, with Dovetail closed. Copy `~/.local/share/dovetail` first: migration 0027 changes the saved chats, and an older `dovetail` cannot open them afterwards.

**Waits for the user's word**

- ADR 0014 should say that an upgrade replaces the window too, or nothing.
- How many areas and builds may run at once, and which checks they run: [checks and limits](../research/checks-and-limits.md). It also needs memory numbers from the work computer.

**Asked before and passed over.** Wait until the user brings them up:

- which style and pattern is final (Hairline with Depth is their top pick, and is what is built);
- "Find out first" as an answer to a question;
- pausing a running build, or taking one out of the queue;
- the Drop list of the [feature audit](../research/feature-audit.md), and the list of features that need no model.

**Good to know**

- The user can mark parts "Fine" or "Change" in the online copy of the [style guide](gui-style-guide.md). It had no marks on 2026-12-28. Ask for them before each step.
- To try the window without touching anything real, use `Trial` in `scripts/measure-gui.py`: scratch folders, a virtual display and a stand-in for `claude`.
- A red cross on `main` can mean that GitHub had no Mac free: its jobs then end after 15 minutes as "cancelled", with no steps run. Look at the jobs before you look for a bug.

## What is tested

Only what would hurt:

- **Text from outside stays text.** HTML in a message is shown as written, and unsafe links are dropped.
- **Only `Act::Say` and `Act::TalkAbout` send a prompt**, over the whole list.
- **Questions**: a round sends one message; talking about a question leaves it open; an added option can be picked.
- **Opening another project** stops the first one's sessions and starts the second, without leftovers.
- **Joining**: the state is complete and in order, leaving ends no session, a screen that hangs does not hold up the core, and a different build is refused.
- **The page never holds more than its few spare messages** in a chat of 2,000.
- **Memory**: 500 MB is the target and 600 the limit, measured with the real core.

The screens themselves are checked by eye against the mock, at night and by day, and with the keyboard alone.

## What changes in ADR 0039

The user's go on this plan also approved these, and the ADR is updated with it:

| Point | Was | Becomes |
|---|---|---|
| 7, the look | Plain black, Dusk purple, 16 px | The [picked design](gui-design-round-2.md): grey with a hint of blue, soft colours that each mean something, 15 px |
| Order of work | The Drop list and a screen check before the plan | The screen check happens with step 1. The Drop list is not needed first: this version leaves those things out, and the TUI keeps them |
| Left open: areas or the GUI first | Areas first | The GUI first, because the user wants to use it now. The cost: "Building now", "Queue" and "Being planned" get their full form later |
| 3, the core in the window's process | Always | Unless a TUI already runs it: then the window joins that one |

## Risks

- **A big or sharp screen may scroll less smoothly without the graphics driver.** The driver can be switched on. Rules 1 and 2 of the [memory test](../spikes/gui-tauri.md) stayed at 414 MB with it.
- **The Mac uses another web engine**, so neither its memory nor its look is known. Step 1 runs there too.
- **The checks get heavier**: the window's crate is large to compile, and the automatic checks on Linux need the web engine installed. Its checks run on their own in worker sessions.
- **Two screens on one project.** Each could show the other's answers, or a slow one could hold up the core. Both are tested. The user's TUI must be updated once and opened again before a window can join it.
- **Agents may still ask in plain text.** The new instructions reduce it; a question asked in the chat can simply be answered there.

## Open questions

None that block step 1. The three additions under "Not in the design yet" are shown to the user when they exist.
