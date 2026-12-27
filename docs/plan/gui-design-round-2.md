# GUI design, round 2

**Status: the direction is picked, the grey and the accent are not.** Started 2026-12-25; picked 2026-12-27. React in a Tauri window, the vim keys and the memory limits still stand.

Mock: [`mock/gui-directions/index.html`](../../mock/gui-directions/index.html). It holds only the picked direction; the first three directions and the five palettes are in git before this date.

## What the user picked (2026-12-27)

- **One line** for the chat, "a good concept", with Glass's **page beside it** for the report, changes and notes.
- **A solid background.** Glass would make it harder to read.
- **Greys with a slight tone and one accent.** The palettes were too colourful. Areas are told apart by icon and name, not colour.
- **A running build stays out of the chat**: "I want to continue doing other things with the coordinator undisturbed. So while a build is running I can just keep on building."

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
  *  |  Coordinator  [ two questions ]           |   o Make search find tags
     |  [ message box ]                          |
```

| Part | Rule |
|---|---|
| The line | Who on the left, what on the right. Finished things fold to one line. Only the conversation with the coordinator changes it |
| A build | Leaves the line as a thin branch and joins it again when it is finished: no words, and nothing in the chat moves |
| The label at the top | A ring that fills; it does not spin. It says when a build needs you or is finished. `b` opens the build |
| The page | Opens when you ask for it, or when the plan you just answered for is ready. Progress becomes the report. A build's question waits here, not in the chat |
| The accent | "This waits for you", and nothing else |
| A round of questions | One card with the coordinator's own picks first: `1` to `3` picks, `y` agrees with all, or type an answer |
| Movement | The page slides when you open or close it, new messages fade in, and marks turn only on the page you opened to watch |

Checked 2026-12-27: with a build running for 18 seconds and a half-typed answer in the message box, no row of the chat moved, its text did not change and the typing was kept. Lowest text contrast over all greys, night and day: 5.9 (4.5 is the usual minimum); lowest for the accent marks: 4.2 (3 is the minimum for marks).

## Still to pick, in the mock

The grey (Slate, Stone, Moss, Plum, Plain), the accent (Orange, Dusk purple, Sage, Sky, Sand), and under Options: the page at night, headings, how much the label says, and whether a build may add one line to the chat.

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

Popularity on GitHub, 2026-12-25. Nothing was installed. Few reviews are independent: most are by people who sell a design tool.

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
