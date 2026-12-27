# The first real version of the GUI

**Status: waits for the user's go.** Written 2026-12-27, after "I'm pretty happy with where we've landed so I want to have a version on the actual app". Nothing is built.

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
- **The TUI stays as it is** and works on the same projects.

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
| Colours per area | Each running worker takes one of the three soft colours, so you recognise it on every screen | Each area keeps its own |
| Home and its projects | Complete: the greeter's chat, and projects opened and added directly | |

**Not in the design yet, and needed.** I would add them in its style and show them while building:

- **A permission request**: a card like a build's question, with Allow, Always allow and Deny.
- **Model, effort and permission mode**: at the right end of the line under the message box, for example "Opus, high, asks first". Pressing it opens a short list.
- **"Claude Code is not logged in"**: a line above the message box with what to do. This is what stopped the user on the Mac.

**Not in this version; the TUI still has it:** the canvas and maps, side chats and tangents, effort screens, the activity feed, take-over, the automatic upgrade.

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
- **The code enforces it.** All presses and keys become one list of actions, `Act`. Only `Act::Say` can send a prompt, and a test goes through the whole list to prove it.

Most of these already exist as commands in the core. New: editing or removing a criterion, and changing settings without the AI proposing it.

## Questions you can talk about

The user, 2026-12-27: "it's often not enough for me to just read the options. I want to still be able to use the chat to either get more context or get more ideas or talk about my own idea."

Today the coordinator writes its questions as a numbered list in the chat, and a question in the inbox is only text. So the core needs this:

| Addition | What it does |
|---|---|
| Options on a question | `core_ask_user` takes a list of options, each with a label and one line of why, the recommended one first. Several questions can form one round |
| Answer a round at once | One message with all answers. Otherwise the coordinator starts working after your first answer |
| A message about a question | `Prompt` gets `about`: the core gives the coordinator the question and its options with your words, and the chat shows "About ..." |
| An option from the talk | A new tool lets the coordinator add an option to an open question. It appears marked "new" or "yours", and a number picks it |
| The coordinator's instructions | "Ask as a round of questions with options" replaces "ask as numbered questions in your reply" |

The question stays open while you talk, and what you already picked stays picked. The TUI shows the options as numbered text, so questions work there too.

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
  - `host.rs`: starts the core, forwards commands, and starts it again when you open another project. The TUI restarts its whole process for that; the window stays open.
  - `state.rs`: the `Snapshot`, kept current with the existing `dovetail_api::apply`. The page has no copy of that logic.
  - `view/`: turns the snapshot into what a screen needs: `side.rs`, `chat.rs`, `page.rs`, `home.rs`. When areas come, mostly these files change.
  - `format.rs`: messages to HTML with `pulldown-cmark`, and code colours.
  - `act.rs`: the `Act` list and what each one does.
- **`crates/dovetail-gui/ui`**: React and TypeScript. `keys.ts` is the one table of keys; `chat/`, `side/`, `page/`, `finder/`, `home/` are the screens; the colours and sizes come from the mock.
- **Types for the page are generated from Rust** (`ts-rs`), so the two cannot drift apart, as they did in the first GUI.
- **Starting the core** moves from `crates/dovetail/src/tui.rs` into `dovetail-core`, so both apps start it the same way.
- **Changes on a worker's page**: a new `WorktreeCommand::LoadChanges` gives the files and lines changed since the branch began. The core has only the counts and the pull request today.

### New dependencies

| Dependency | Reason |
|---|---|
| `tauri`, `tauri-build` | The window (ADR 0039) |
| `tauri-plugin-dialog` | The system's folder picker, to add a project by mouse |
| `syntect` | Colours in code blocks, made in Rust so the page stays small |
| `ts-rs` (tests only) | The generated types |
| `react`, `react-dom` | The page (ADR 0039) |
| `vite`, `typescript` and React's `vite` plugin (build only) | Building the page |
| Fonts: Atkinson Hyperlegible Next, Literata, JetBrains Mono | The picked look, shipped inside the app: nothing is loaded from the internet |

## Steps

Each step ends with something the user can open.

| Step | What works after it | Who |
|---|---|---|
| **1. The window** | Your real project opens: chat with the coordinator, answers arriving live, the sidebar, Home, switching projects | Core: shared start. Platform: crate, window, checks. Screens: chat and sidebar |
| **2. What waits for you** | Requests, questions with options, talking about a question, the login line, `n` | Core: the additions. Screens: the page |
| **3. The page** | Workers with their chat and changes, research reports with sources, files named in the chat | Core: changes. Screens: the rest |
| **4. Everything direct** | The finder with every action, model and mode, settings, usage, code colours, pasted pictures | Screens, a little Core |
| **5. Daily use** | Install on Linux and the Mac, memory measured, the notes in `docs/areas/` | Platform |

- **Core and Platform continue in the sessions that exist; Screens is new.** The coordinator lands the work and runs the full checks once per landing.
- **Between steps 1 and 2 the user tries it** on their own screens. That is also the check on a real screen that ADR 0039 asks for: scrolling with the graphics driver off, on Linux and on the Mac.
- During development it runs on scratch projects with Dovetail's state under `target/`. It opens the user's real projects only when the user starts it.

## What is tested

Only what would hurt:

- **Text from outside stays text.** HTML in a message is shown as written, and unsafe links are dropped.
- **Only `Act::Say` sends a prompt**, over the whole list.
- **Questions**: a round sends one message; talking about a question leaves it open; an added option can be picked.
- **Opening another project** stops the first one's sessions and starts the second, without leftovers.
- **The page never holds more than its few spare messages** in a chat of 2,000.
- **Memory**: 500 MB is the target and 600 the limit, measured with the real core.

The screens themselves are checked by eye against the mock, at night and by day, and with the keyboard alone.

## What changes in ADR 0039

The user's go on this plan also approves these three, and the ADR is updated with it:

| Point | Was | Becomes |
|---|---|---|
| 7, the look | Plain black, Dusk purple, 16 px | The [picked design](gui-design-round-2.md): grey with a hint of blue, soft colours that each mean something, 15 px |
| Order of work | The Drop list and a screen check before the plan | The screen check happens with step 1. The Drop list is not needed first: this version leaves those things out, and the TUI keeps them |
| Left open: areas or the GUI first | Areas first | The GUI first, because the user wants to use it now. The cost: "Building now", "Queue" and "Being planned" get their full form later |

## Risks

- **A big or sharp screen may scroll less smoothly without the graphics driver.** The driver can be switched on. Rules 1 and 2 of the [memory test](../spikes/gui-tauri.md) stayed at 414 MB with it.
- **The Mac uses another web engine**, so neither its memory nor its look is known. Step 1 runs there too.
- **The checks get heavier**: the window's crate is large to compile, and the automatic checks on Linux need the web engine installed. Its checks run on their own in worker sessions.
- **Two apps on one project.** The TUI and the window must not open the same project at once. The core already allows one per project; the window has to say so clearly.
- **Agents may still ask in plain text.** The new instructions reduce it; a question asked in the chat can simply be answered there.

## Open questions

None that block step 1. The three additions under "Not in the design yet" are shown to the user when they exist.
