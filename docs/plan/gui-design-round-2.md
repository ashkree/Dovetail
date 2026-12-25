# GUI design, round 2

**Status: open, the user is choosing.** Started 2026-12-25. The user sees the vision in the [first mock](../../mock/gui-next/index.html) but finds it not clean enough, and asked for new directions that are not held back by earlier choices. Until they choose, the first mock's look is no longer settled; React in a Tauri window, the vim keys and the memory limits still are.

Mock: [`mock/gui-directions/index.html`](../../mock/gui-directions/index.html).

## What the user cares about, as tests

| Their point | How it is tested |
|---|---|
| Easy to read and look at all day, consistent, clear at a glance | Contrast of every text colour in every palette; words on screen; the screen blurred, to see if what needs the user still stands out; one look for each idea |
| The UI supports what a feature is for | Steps needed to start a plan, answer a question, see an area's work, read something long |
| Feel that something happens, without overdoing it | What moves and why; how many things move at once; nothing moves when a screen opens |

## One system under every direction

**Colour says who. Shape says what is happening. Orange means it is the user's turn, and is used for nothing else.**

Six parts, used wherever their idea comes up: the mark (five shapes, also the only loader), the name (icon and colour of an area), the trace (plan, progress, report, steps and builds are the same list), the picker (questions, projects, finder), "your turn", and the field.

Movement: one moving mark per working area, the trace's line fills when a step is done, new things fade in within a quarter of a second, a pressed button gives way. Moving with the keys is instant.

## The directions

| | Glass | One line | Columns |
|---|---|---|---|
| Idea | See-through window, chat beside a page to read from | One column; areas branch off a line and join it again | Every chat beside the others, `h` and `l` move between them |
| Words on screen while a question waits | 151 | 78 | 222 |
| See an area's work | One press | One press | Already there |
| Read something long | Best: it has its own page | Scroll | Scroll |
| Weak spot | At night half the screen is bright, and draws the eye from the question | Older work scrolls away | Most to look at |

Lowest contrast in any palette: main text 7.1, faint text 4.9, names 4.6 (4.5 is the usual minimum). Counted at 1280 × 860 with sample work, so these compare the directions and say nothing about real chats.

## Palettes the user picked

| Palette | Dark | Pale |
|---|---|---|
| Slate and oat | `#40434E` | `#F8F4EF` |
| Gunmetal and mist | `#2A3439` | `#C7D5E4` |
| Oatmilk and orange | `#2D2926`, ours: theirs has no dark | `#EBEBDF`, with `#E9631A` |
| Coal and matcha | `#222222` | `#C2D8C4` |
| Graphite and lavender | `#303030` | `#EADFC8`, with `#92A9E1` for headings |

Each has a night and a day version; every grey is mixed from the pair. Atomic Orange became the "your turn" colour in all of them.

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

- Blur the background picture once and reuse it. Blurring live behind panels costs memory and power on every redraw. Not measured yet.
- Whether the real desktop can show through depends on the user's window manager.
