# GUI design, round 2

**Status: accepted, 2026-12-27**: "I'm pretty happy with where we've landed so I want to have a version on the actual app." The plan for that is [the first version](gui-first-version.md). The last changes, made with that message, are the sidebar's sections, [talking about a question](#talking-about-a-question) and [what happens without the AI](#without-the-ai). Then: [lines instead of cards, and no purple](#lines-not-cards). Open since that evening: [the style, the pattern and how progress moves](#hairline-or-soft); Hairline with Depth is the user's top pick so far, with the pattern on the sidebar and the popups, never in the chat. Started 2026-12-25. React in a Tauri window, the vim keys and the memory limits still stand.

Mock: [`mock/gui-directions/index.html`](../../mock/gui-directions/index.html). It holds only the picked direction; the first three directions and the five palettes are in git before this date.

## What the user picked (2026-12-27)

- **One line** for the chat, "a good concept", with Glass's **page beside it** for the report, changes and notes.
- **A solid background.** Glass would make it harder to read.
- **Greys with a slight tone and one accent**, because the palettes were too colourful. Replaced the same day: see [The colours](#the-colours).
- **A running build stays out of the chat**: "I want to continue doing other things with the coordinator undisturbed. So while a build is running I can just keep on building."
- **A wider reading space**: the first version was "too tight". With the sidebar in place they went back to the narrower one: see [The defaults](#the-defaults).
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
| The line | Runs down the left of the chat. Your messages are on the right, held by a short line of their own that ends at the same edge as the message box; the coordinator's are plain text over the full width (up to 640 px), with lists, tables and code. Finished things fold to one line. Only the conversation with the coordinator changes it |
| Files | A file named in an answer opens on the page, with the part you talked about marked |
| A build | Leaves the line as a thin branch and joins it again when it is finished: no words, and nothing in the chat moves |
| The sidebar | Always there: see [The sidebar](#the-sidebar-builds). A step's bar fills when the step is done, and the piece being worked on breathes slowly; nothing spins |
| The page | Opens when you ask for it, or for the questions and the plan you just asked for; never while you are typing. Progress becomes the report. A build's question waits here, not in the chat |
| A round of questions | On the page, one open at a time, the coordinator's own pick first: a number picks, the last number is your own words, `y` agrees with the rest. The chat stays free: see [Talking about a question](#talking-about-a-question) |
| Movement | The page slides when you open or close it, new messages fade in, and marks turn only on the page you opened to watch |

Checked 2026-12-27: with a build running for 18 seconds and a half-typed answer in the message box, no row of the chat moved, its text did not change and the typing was kept; the same again with a round of questions open. Checked again with the sidebar: the chat stayed still through a whole build, start to finish. Lowest text contrast in the picked colours: 6.0 at night, 4.8 by day (4.5 is the usual minimum); lowest for marks and icons: 3.9 (3 is the minimum).

## Lines, not cards

The user, 2026-12-27: "I actually don't like the purple here. And can we move away from the card centric format, let's do the one line style as a divider."

There is one background, and nothing sits in a box. A single line does each job:

| Part | Line |
|---|---|
| Sidebar, chat and page | One line down between them |
| Sections of the sidebar | One line across, from edge to edge, with the name under it in the serif of the page's headings |
| Your own messages | A short line at their right edge |
| What is selected | A line at its left edge, on a quiet band |
| What waits for you | The same line in orange, with orange words, for an area's question, a plan and a report alike |
| A build's question | The line of the build turns orange beside it |
| Code, changes, the message box | A line above and below, or only above |
| An area's own chat | The same line as the main chat |

Still filled, because they are pressed or looked up: buttons, number keys, the areas' pictures. The finder keeps its frame, because it lies on top of everything.

## Hairline or Soft

**Status: Hairline with Depth leads, and the chat has no pattern.** The user, 2026-12-27, after a round with Mesh: "I meant hairline with depth. Have that on the sidebar and the popup instead of the main chat area, the main chat area is kind of hard to look at because of it." That is what the mock opens with now. Depth's grid lines are about 30% fainter than before. In Hairline the key labels, source numbers and second buttons are outlines. The other styles and patterns stay in the mock until the pick is final.

How it came about, 2026-12-27, in several messages: "give it this dark paper kind of grainy look with white line or gray squares, think of it like a graphing paper look but dark mode. The chat area will mainly stay empty but the top part like 1/3 or 1/4 would have the graphing paper texture that fades into the background. We could even replace the square graph with a dovetail pattern." Then: "Suggest a few versions of the UI with that concept, think of it like hairline kind of. One critical requirement for me is visual sign posting of progress, basically something that moves or indicates that something is moving. I would need a better delimiter between the options and the question, right now I can't tell what is what at a glance." Then two pictures: a dark sidebar lit from above ("minimal but it feels premium like a mac") and one with corner marks round the selected row ("a more retro vibe, could be useful for the hairline style"). Then a page of wallpapers: hairline grids in perspective with lit points. Then another, with meshes of thin lines and points, "add a version as well that uses this kind of style", and: "the grain is a little too strong especially on the main chat view, just fade the grain towards 1/4 line as well and reduce overall graininess everywhere. I want to see the grain but I don't want it to take over."

Two choices in the mock's top bar. Every style goes with every pattern.

| Style | What makes it |
|---|---|
| Hairline | Every shape is an outline one pixel wide. The selected row stands between four corner marks. Squared headings (Chakra Petch). |
| Soft | Light from above: a raised thing has a lit top edge and a small shadow, a field is sunk. One raised sheet carries the chat and the page; no cards inside it. Plain headings. |

| Pattern | At the top of the chat | How a running job moves |
|---|---|---|
| Graph paper | Squares of 24 px, every fifth line stronger | A pen climbs one stair for each step |
| Dovetail | Rows of joints | One joint is cut for each step |
| Depth | A grid in perspective, lit where lines cross | Lights run along three rails to the next post |
| Mesh | Thin lines between lit points, a few faint faces, fewest where the text is | A lit point runs along the threads; two triangles close for each step |
| Ruler | Rows of measuring marks | A pointer slides over the marks |
| Plain | Nothing | A gleam passes through a bar |

**One rule for progress, whatever the pattern:** drawn is done, moving is being worked on, still and orange waits for the user, faint is to come. It shows on every running area in the sidebar, on the job on the build's page, on an area's page and on each question of a research run. When the sidebar has shrunk to its pictures, and on a phone, a light runs round the picture of whoever is working. Nothing about a build moves in the chat.

**A question and its answers:** a small orange line says who asks, or which question of how many. The question is large, in the heading's type. A line follows. The answers hang under it, further in, each behind the number that picks it, with a thin line between them. Another line, then the ways to talk about it.

**The paper:** one small tile of grain, drawn once, at about half its first strength. The sidebar and the finder have it from top to bottom; in the chat and on the page it fades out a quarter of the way down (a third is an option).

**What is selected:** four corners, no fill, everywhere, the chat included. Asked for with a picture of the mock's own switch: "Let's decide on a consistent design style. First, selected style would have these corners including the chat." Bright corners are where the keys are, quieter ones are what is open. The rules and every other part get [their own style guide](gui-style-guide.md).

**The chat's grey** is one step deeper than the sidebar and the page, "just to distinguish it better". By day it is one step lighter.

**Where the pattern goes:** at the top of the sidebar, of the page beside the chat and of the finder. It sits behind names, tabs and the search field and is gone before the first text you read. The chat and Home have none.

**For the build:** movement must be true. A step has no known length, so its line slows down and never reaches the end by itself; when an area has been quiet for a while, the light should stop. The power this movement uses still has to be measured in the real window; it stops when the window is hidden, and with "reduce motion" it only fades in and out.

## Talking about a question

The user, 2026-12-27: "it's often not enough for me to just read the options. I want to still be able to use the chat feature to either get more context or get more ideas or talk about my own idea."

| Under every open question | What happens |
|---|---|
| **Explain it** (`e`) | The coordinator explains it in the chat, with what each option means for you |
| **More ideas** (`m`) | It adds another option to the question, marked "new" |
| **Talk about it** (`i`) | The keys go to the message box, which says "About One tag at a time, or several?" Your idea becomes an option marked "yours", and a number picks it |

- The question stays open beside the chat, and what you already picked stays picked.
- The message box is about whatever is open on the page: a question, a plan, a report, a file. The cross takes that off, and you talk about something else.
- The same for a build's question and a report's choice.
- On a phone, where only one of the two fits, the chat comes to the front and "Open it" leads back to the question.

## Without the AI

The user, 2026-12-27: "actions that don't need intelligence don't have to go through the AI and can just be triggered directly."

**If the AI is involved, you see it as your message in the chat. If not, it just happens**, by mouse or by key: picking an option, Go, the order of the queue, opening anything. Go now leaves one short line ("In the queue, number 2. It starts by itself.") instead of an answer from the coordinator. The full list is in [the plan](gui-first-version.md#direct-actions).

## The sidebar: Builds

The user, 2026-12-27: "I still need the viewer, the one containing the build plans, which area agents are running, what they're working on, the queue." The first version was a page behind a key; then: "I don't like that I have to click it to open, let's have a persistent sidebar."

| Part, top to bottom | What it shows | What a row opens |
|---|---|---|
| Building now | The build and its jobs done, then, hanging from it on a line, one row for each area that is on: its job, the step it is on, and a bar with one piece per step. An area with a question shows the question. Areas that are off share one line | The build, the question, or the area |
| Queue | "Starts by itself, in order", numbered, and what each build changes: "Platform switches on, Core closes". `J` and `K`, or the arrow button, change the order | The plan |
| Research | What is being looked into, with one piece of the bar per question; then the report, in orange while it waits for a choice | The progress, then the report |
| Being planned | "Not started": plans that wait for your answers or your go | The questions or the plan |
| Finished | Newest first; "new" until you open it | The report |

- **Each section starts with a line from edge to edge**, and its name stands at the edge in serif, where no row starts. The first version had small grey headings that read like rows: "it's hard to tell what each section is". Narrow, each section keeps a short name: Now, Report, Queue, Plans, Done.
- **It never goes away.** While a page is open on a screen narrower than 1680 px it shrinks to its icons, so the chat keeps its reading width and no line of it wraps differently. Each row's picture sits in the first 60 px, so the narrow form is the same sidebar cut off.
- **`b` moves the keys into the sidebar** and back. From the narrow form it opens to full width while the keys are in it. `h` goes back to where you came from.
- **The bar at the top is gone.** The sidebar says what the label there said.
- **On a phone** the icons sit at the top and open the sidebar.
- **Home** shows the projects in the same place.
- **An area's page** has its work, its own chat, and its notes.

Open, for the user: what a build looks like when an area cannot finish.

## Research

The user, 2026-12-27: "I just realize this doesn't cover the research mode." Taken to mean what [research](../research.md) does today, including reading mode ([ADR 0018](../adr/0018-reading-mode-layout.md)). It follows the [feature audit](../research/feature-audit.md): one report with its sources, and no rounds to open and close.

Reading mode's three columns are already in this design, so it is not a separate mode:

| Reading mode today | Here |
|---|---|
| Library | The sidebar and the finder |
| Reading column | The page |
| Ask | The chat beside the page: with a report open, the message box says "About the report" |

| Step | What you see |
|---|---|
| 1. Ask in the chat | "Find out what it takes to use Dovetail from my phone." The coordinator says how many sides it looks at, and one row stays in the chat: "Research: Dovetail on my phone" |
| 2. It runs | Only in the sidebar. The page shows each question and what its helper is reading; the Sources tab fills as they read |
| 3. The report is ready | The row turns orange when there is something to choose. A report without a choice goes to Finished, marked "new" |
| 4. Read it | The answer first and how sure it is, then what was found, the ways side by side, and what is not certain |
| 5. Check a claim | A number in the text opens its source right under that sentence, so you never lose your place |
| 6. Ask for more | "Find out" beside anything uncertain. The answer appears in the same spot, also when the answer is "nobody says" |
| 7. Settle it | `y` takes the recommendation, a number picks another way, or use your own words. The choice stays with the report, and the coordinator offers to plan the build from it; that plan links back to the report |

- **It runs beside a build.** Helpers work inside the coordinator's own session, so research needs no area and no place in the queue. They have no colour, like the reviewer.
- **Keys:** `]` and `[` go from source to source, `l` opens and closes one, `o` opens it in the browser. The rest is as on every page.
- **Finished** mixes builds and research, newest first. A book means a report, a check means something was built.
- **A project with only research** is the same window without areas and builds. The mock only lists one on Home.
- **A helper's full text** opens from its question on the Sources page. Not in the mock, which shows the short answer only.

The sample report uses real pages, read on 2026-12-27. Its memory figure is made up.

Checked 2026-12-27: while research ran from start to finish beside a build, no row of the chat moved and a half-typed message was kept, apart from the chat finishing its own smooth scroll after your last message, which the test browser draws very slowly. With that scroll turned off, nothing moved in four of four runs. The whole path works by keyboard. With the lines instead of cards, the lowest text contrast on all screens is 6.6 at night and 5.4 by day; nothing runs off the side at phone width (375 px). Impeccable's only remark is the chat width the user picked.

## The colours

Picked by the user, 2026-12-27: Harbour, soft, at night, then "swap out the blue for a gray with a slighter blue tint". Before that, greys with one accent "gets boring really fast", and the first palettes were too colourful. So the window is grey, and each colour has one meaning:

| Colour | Means |
|---|---|
| Grey with a hint of blue | Everything that is not below: the sidebar, the coordinator, what is selected, the buttons |
| One for each area, soft: teal, rose, lime, sand, sky, clay | That area: its picture, name and progress. The coordinator names the areas; Core, Screens and Platform in the mock are examples (the mock still has three colours, the [style guide](gui-style-guide.md) has the six). It is grey until the area is switched on. The reviewer has no colour, because it belongs to no area |
| Orange | Waits for you, and nothing else |
| Green | Finished, and added lines |

Your own messages have no colour: they were soft violet until the user dropped the purple the same day.

Shapes and words say the same as each colour, so nothing depends on telling two colours apart. Code is coloured as in an editor.

## The defaults

Night; text size 15; the narrower reading width (half the window beside the sidebar, 720 px at most), which replaces the wide one; the sidebar shrinks to its icons while a page is open on a small screen; serif headings on the page. The mock holds only this; the other colour sets, strengths and widths are in git before this change. Night or day and the text size stay as settings.

## Impeccable's review, 2026-12-27

Its checker and alignment check, in Chrome, plus one design review by its scoring list (one pass, not its two separate reviewers).

- **Fixed:** everything had the same grey weight; builds were hidden behind a key; faint letters on the project pictures; text under 12 px; dots 3 px below their line; text too close to the edge on a phone.
- **Left:** chat lines of about 90 characters in the picked width (it wants under 80). Its warning about purple and teal went away with the picked colours.

## What it needs from the backend

- Reports and questions from areas must reach the coordinator without showing in the chat, and must not hold up its answer to the user.
- A build's progress, changes, notes and questions belong to the build, not to a chat.
- The same for research. A helper that finishes starts a turn of the coordinator today; writing the report must not show in the chat.
- What a helper is reading right now, for each question, while it runs.
- An extra question on a finished report adds to that report. Rounds stay inside, never on screen.
- The choice is kept with the report and its sources, and the plan made from it points back.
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
