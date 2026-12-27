# GUI design, round 2

**Status: picked. The mock's defaults are the design ("this default looks good").** Started 2026-12-25; picked 2026-12-27. React in a Tauri window, the vim keys and the memory limits still stand.

Mock: [`mock/gui-directions/index.html`](../../mock/gui-directions/index.html). It holds only the picked direction; the first three directions and the five palettes are in git before this date.

## What the user picked (2026-12-27)

- **One line** for the chat, "a good concept", with Glass's **page beside it** for the report, changes and notes.
- **A solid background.** Glass would make it harder to read.
- **Greys with a slight tone and one accent.** The palettes were too colourful. Areas are told apart by icon and name, not colour.
- **A running build stays out of the chat**: "I want to continue doing other things with the coordinator undisturbed. So while a build is running I can just keep on building."
- **A wider reading space**: the first version was "too tight".
- **An ordinary chat comes first.** The mock "feels centered around the plans"; it now opens on an everyday conversation.
- **Questions on the side, not in the centre.** They open on the page, like the report.
- **Their own messages on the right.** Everything else in the mock's defaults stays as it is.

## The design

```
 home  Dovetail                       (ring) Filter chats by tag  2 of 4    find
 ------------------------------------------------------------------------------
  v  Yesterday     Mac version                   |  Progress  Changes  Notes
  o  You           I want to filter chats...     |
  v  Coordinator   Three things settled          |  Filter chats by tag
  o--.             Build: filter chats by tag    |   v Save the tag        Core
  o  |             It is building. Next?         |   * Build the filter    Screens
  o  |  You        Yes, plan the pictures.       |     (its question, here)
  *  |             Two questions for you         |   o Make search find tags
     |  [ message box ]                          |
```

| Part | Rule |
|---|---|
| The line | Runs down the left of the chat. Your messages sit in a soft block on the right, ending at the same edge as the message box; the coordinator's are plain text over the full width (about 740 px on a 1440 px screen, 800 px on a larger one), with lists, tables and code. Finished things fold to one line. Only the conversation with the coordinator changes it |
| Files | A file named in an answer opens on the page, with the part you talked about marked |
| A build | Leaves the line as a thin branch and joins it again when it is finished: no words, and nothing in the chat moves |
| The label at the top | A ring that fills; it does not spin. It says when a build needs you or is finished. `b` opens the build |
| The page | Opens when you ask for it, or for the questions and the plan you just asked for; never while you are typing. Progress becomes the report. A build's question waits here, not in the chat |
| The accent | "This waits for you", and nothing else |
| A round of questions | On the page, one open at a time, the coordinator's own pick first: a number picks, the last number is your own words, `y` agrees with the rest. The chat stays free, so you can ask about a question before answering it |
| Movement | The page slides when you open or close it, new messages fade in, and marks turn only on the page you opened to watch |

Checked 2026-12-27: with a build running for 18 seconds and a half-typed answer in the message box, no row of the chat moved, its text did not change and the typing was kept; the same again with a round of questions open. Lowest text contrast over all greys, night and day: 5.9 (4.5 is the usual minimum); lowest for the accent marks: 4.2 (3 is the minimum for marks).

## The viewer: Builds

The user, 2026-12-27: "I still need the viewer, the one containing the build plans, which area agents are running, what they're working on, the queue." It is the page beside the chat, opened with `b`.

| Part, top to bottom | What it shows | What a row opens |
|---|---|---|
| Summary | One sentence: what runs, whether it needs you, how many are next | |
| Building now | The build and its jobs done, then one row for each area that is on: its job and its current step, or the question it asks you. Areas that are off share one line | The build, the question, or the area |
| Next | The queue in order, and what each build does to the areas: "Screens stays on, Platform switches on, Core closes". `J` and `K`, or the arrow button, change the order | The plan |
| Being planned | Plans that wait for your answers or your go | The questions or the plan |
| Finished | Newest first | The report |

- **An area's page** has its work (now, next, finished), its own chat, and its notes.
- **`h` goes back** to where you came from: the viewer, or the chat.
- **The label at the top goes to what it names**: the question when a build needs you, the report when one is finished, otherwise the viewer. `b` always opens the viewer.
- **A question is one row here** and is answered on the build's page. Shown in full it pushed the queue off the screen.

Open, for the user: how to stop or pause a running build and take one out of the queue, and what a build looks like when an area cannot finish.

## The defaults

Slate grey, Sky blue, night; the wide reading width; the page a lighter grey at night; serif headings on the page; a build that needs you or finishes shows only at the top. The mock's Options still hold the other choices to compare.

## What it needs from the backend

- Reports and questions from areas must reach the coordinator without showing in the chat, and must not hold up its answer to the user.
- A build's progress, changes, notes and questions belong to the build, not to a chat.
- Which plan is being discussed and which build runs are separate things. Approved plans wait in the [queue](queue.md) and start by themselves.

## What the user cares about, as tests

| Their point | How it is tested |
|---|---|
| Easy to read and look at all day, consistent, clear at a glance | Contrast of every text colour in every palette; words on screen; the screen blurred, to see if what needs the user still stands out; one look for each idea |
| The UI supports what a feature is for | Steps needed to start a plan, answer a question, see an area's work, read something long |
| Feel that something happens, without overdoing it | What moves and why; how many things move at once; nothing moves when a screen opens |

## Skills looked at

Popularity on GitHub, 2026-12-25. Impeccable 4.13.21 was installed on the user's Linux computer on 2026-12-27, for all projects and without its automatic check; nothing is in this repo. Few reviews are independent: most are by people who sell a design tool.

| Skill | Stars | Used here |
|---|---|---|
| [Impeccable](https://github.com/pbakaus/impeccable) | 131k | Yes: its rules for app screens, and its critique list |
| [Emil Kowalski's skills](https://github.com/emilkowalski/skills) | 68k | Yes: when to animate, how fast, and when not to |
| [Interface Design](https://github.com/Dammyjay93/interface-design) | 6k | Yes: consistency |
| [Make interfaces feel better](https://github.com/jakubkrehel/make-interfaces-feel-better) | 5k | Yes: small details |
| [UI UX Pro Max](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill) | 171k | No: mostly a library of styles and palettes, and the user brought their own |
| [Taste](https://github.com/Leonxlnx/taste-skill) | 134k | No: a review says it leaves app screens out |

## For the build

- Nothing is see-through any more, so there is no blur to pay for in memory or power.
