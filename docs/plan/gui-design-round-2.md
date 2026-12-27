# GUI design, round 2

**Status: layout picked, colours open.** The chat and the page were picked 2026-12-27 ("this default looks good"); later that day the user asked for a sidebar that is always there and for more colour. Started 2026-12-25. React in a Tauri window, the vim keys and the memory limits still stand.

Mock: [`mock/gui-directions/index.html`](../../mock/gui-directions/index.html). It holds only the picked direction; the first three directions and the five palettes are in git before this date.

## What the user picked (2026-12-27)

- **One line** for the chat, "a good concept", with Glass's **page beside it** for the report, changes and notes.
- **A solid background.** Glass would make it harder to read.
- **Greys with a slight tone and one accent**, because the palettes were too colourful. Replaced the same day: see [The colours](#the-colours).
- **A running build stays out of the chat**: "I want to continue doing other things with the coordinator undisturbed. So while a build is running I can just keep on building."
- **A wider reading space**: the first version was "too tight".
- **An ordinary chat comes first.** The mock "feels centered around the plans"; it now opens on an everyday conversation.
- **Questions on the side, not in the centre.** They open on the page, like the report.
- **Their own messages on the right.** Everything else in the mock's defaults stays as it is.

## The design

```
  the sidebar (its icons, while a page is open) is left of all this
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
| The sidebar | Always there: see [The sidebar](#the-sidebar-builds). A step's bar fills when the step is done, and the piece being worked on breathes slowly; nothing spins |
| The page | Opens when you ask for it, or for the questions and the plan you just asked for; never while you are typing. Progress becomes the report. A build's question waits here, not in the chat |
| A round of questions | On the page, one open at a time, the coordinator's own pick first: a number picks, the last number is your own words, `y` agrees with the rest. The chat stays free, so you can ask about a question before answering it |
| Movement | The page slides when you open or close it, new messages fade in, and marks turn only on the page you opened to watch |

Checked 2026-12-27: with a build running for 18 seconds and a half-typed answer in the message box, no row of the chat moved, its text did not change and the typing was kept; the same again with a round of questions open. Checked again with the sidebar: the chat stayed still through a whole build, start to finish. Lowest text contrast over all four colour sets, three strengths, night and day: 4.6 (4.5 is the usual minimum); lowest for marks and icons: 3.5 (3 is the minimum).

## The sidebar: Builds

The user, 2026-12-27: "I still need the viewer, the one containing the build plans, which area agents are running, what they're working on, the queue." The first version was a page behind a key; then: "I don't like that I have to click it to open, let's have a persistent sidebar."

| Part, top to bottom | What it shows | What a row opens |
|---|---|---|
| Building now | The build and its jobs done, then one row for each area that is on: its job, the step it is on, and a bar with one piece per step. An area with a question shows the question. Areas that are off share one line | The build, the question, or the area |
| Next | The queue in order, and what each build changes: "Platform switches on, Core closes". `J` and `K`, or the arrow button, change the order | The plan |
| Being planned | Plans that wait for your answers or your go | The questions or the plan |
| Finished | Newest first; "new" until you open it | The report |

- **It never goes away.** While a page is open on a screen narrower than 1680 px it shrinks to its icons, so the chat keeps its reading width and no line of it wraps differently. Each row's picture sits in the first 60 px, so the narrow form is the same sidebar cut off. Options can keep it at full width instead.
- **`b` moves the keys into the sidebar** and back. From the narrow form it opens to full width while the keys are in it. `h` goes back to where you came from.
- **The bar at the top is gone.** The sidebar says what the label there said.
- **On a phone** the icons sit at the top and open the sidebar.
- **Home** shows the projects in the same place.
- **An area's page** has its work, its own chat, and its notes.

Open, for the user: what a build looks like when an area cannot finish.

## The colours

The user, 2026-12-27: "Let's add more colors actually, this design gets boring really fast." This replaces "greys and one accent". The earlier palettes were too colourful, so each colour has one meaning:

| Colour | Means |
|---|---|
| One for each area | That area: its picture, name and progress. It is grey until the area is switched on. The reviewer has no colour, because it belongs to no area |
| Orange (gold in Ember) | Waits for you, and nothing else |
| Green | Finished, and added lines |
| The set's own colour | The sidebar, the coordinator, what is selected, the main button |
| A second colour | Your own messages |

Shapes and words say the same as each colour, so nothing depends on telling two colours apart. Code is coloured as in an editor. The reading area stays a quiet grey. Four sets to compare (Harbour, Dusk, Matcha, Ember), each soft, medium or strong, at night and by day. The user has not picked one yet.

## The defaults

Harbour, medium, night; the wide reading width; serif headings on the page. Harbour follows the slate and sky blue they picked before.

## Impeccable's review, 2026-12-27

Its checker and alignment check, in Chrome, plus one design review by its scoring list (one pass, not its two separate reviewers).

- **Fixed:** everything had the same grey weight; builds were hidden behind a key; faint letters on the project pictures; text under 14 px; dots 3 px below their line; text too close to the edge on a phone.
- **Left:** chat lines of about 100 characters (it wants under 80), because the user asked for the wide reading space; the frame around a question's choices; and its warning that purple and teal are common in AI-made apps.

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
