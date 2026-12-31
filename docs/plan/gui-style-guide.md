# The style guide and parts library

**Status: built on 2026-12-27, the user goes through it next.** Page: https://claude.ai/artifact/FPKDGwuNk8UwzDhncuuMD3 (private), source `mock/gui-style-guide/index.html`. Asked for on 2026-12-27: "a style guide and component library so I can look at all of the components myself, point out what needs changing so we can make everything consistent. We'll cover selection styles and icons as well."

It comes before [the first real version](gui-first-version.md): that build takes its colours, sizes and parts from here.

## What it is

One interactive page, night and day, published as its own private artifact. It is laid out like the user's examples: one large sheet in columns, thin lines between the sections, the real value under every sample, and each part shown in all its states side by side. No cards, as in the design.

Every part has a number, such as **B3**, so a change can be named in a few words. Beside each part the user can mark *Fine* or *Change* and add a note. The notes collect in one list and are saved with the page, in its `notes` collection, so an agent can read them there.

## Why it is needed

Measured in the mock on 2026-12-27, Hairline style, over 13 screens:

| | In use now | Proposed |
|---|---|---|
| Text sizes | 17, the smallest 11.3 px | 6: 13, 14, 15, 17, 21, 28 px |
| Heights of things you press | 16 | 3: small 32, one line 44, two lines 60 px, plus links inside a sentence. Rows with progress grow |
| Icon sizes | 8 | 2: 16 px beside text, 20 px on its own |
| Roundness of outlines | 5 | 1: 4 px. Only dots and the arrow to the end (`ToEnd`) are round |

The page shows the tidied version. Where that changes something, the old one stands beside it.

## What is on it

| Section | What you see |
|---|---|
| **1. Basics** | Colours by what they mean (surfaces, lines, text, waits for you, finished, one for each area), text, spacing, lines, the Depth pattern, the grain, movement |
| **2. Selection** | One table: every kind of thing you can select, in every state. You can move through it with `j` `k` and the mouse |
| **3. Icons** | The icons, the 5 state marks and the area pictures, at both sizes, each with its one meaning and where it is used |
| **4. Parts** | Every part, live, with its states, its name in the code and what you can set on it |
| **5. Family tree** | Which part is built from which. Press one: what it is built from and what uses it light up |
| **6. In place** | A small Dovetail screen made only of these parts. Point at anything and it tells you its number |

### The rules for selection

Already in the mock:

| State | Look |
|---|---|
| Your keys are here | Bright corners, no fill |
| Open or showing, keys elsewhere | The same corners, quieter |
| Typing | Bright corners round the box |
| Mouse over it | A faint grey behind it, no corners |
| Waits for you | Orange, still |
| The main thing to press | Filled. One at most on a screen |

Pressed (gives way a little) and not available (faint) are drawn in the guide. Tab shows the same bright corners as `j` and `k`.

## The family tree

React parts do not inherit from each other as classes do. A part is **built from** smaller parts, and its TypeScript type **extends** the type of the part under it. So "borrows from" reads like this: `OptionRow` is a `Row`, a `Row` is a `Pressable`, and `Pressable` is the only place that knows how selection looks. Change the corners there and every row, tab and link follows.

```
tokens.css                 colours, sizes, spacing, movement
│
├─ Base                    know nothing about Dovetail
│  ├─ Icon   Mark   Kbd   Box   Line   Heading
│  └─ Corners              the selection shape
│
├─ Shared                  how pressing and typing work
│  ├─ Pressable            uses Corners: mouse over, selected, open, pressed, off
│  │  ├─ Row               lead, title, note, right side
│  │  └─ TextLink          a link inside a sentence
│  └─ Field                uses Corners: anything you type in
│
├─ Parts
│  ├─ from Pressable
│  │  ├─ Button            main, second
│  │  ├─ IconButton        close, back, move up
│  │  └─ Tab
│  ├─ from TextLink
│  │  └─ FileLink   SourceNumber   Fold ("Looked at 3 things")
│  ├─ from Row
│  │  ├─ SideRow           a build, an area, the queue, finished
│  │  ├─ OptionRow         an answer, with its number
│  │  ├─ FinderRow
│  │  ├─ ChatRow           a build or a suggestion in the chat
│  │  └─ StepRow           a job, a step, a research question
│  ├─ from Field
│  │  └─ MessageBox   OwnAnswer   FinderField
│  └─ from Icon and Mark
│     └─ AreaPicture   AreaTag   ProgressStrip   ProgressRing
│
├─ Groups
│  ├─ Question             Heading, Line, OptionRow, OwnAnswer, AskMore
│  ├─ Steps                StepRow on one line
│  ├─ Message              yours, the coordinator's
│  ├─ Thread               the one line of the chat; holds Mark, Message and ChatRow
│  ├─ CodeBlock   Table   SourceNote
│  ├─ SideSection   Tabs   ActionBar   KeyHints
│  ├─ Pictures         pasted pictures, small; in MessageBox and Message
│  ├─ ToEnd           a round IconButton over what goes on below
│  └─ Notice   Empty   Problem   Loading       new, see below
│
└─ Screens
   └─ Sidebar   Chat   Page   Finder   Home   FullPicture
```

Example, in code:

```ts
type PressableProps = { selected?: boolean; open?: boolean; off?: boolean; onPress(): void };
type RowProps       = PressableProps & { lead?: ReactNode; title: string; note?: string; right?: ReactNode };
type OptionRowProps = RowProps & { number: number; suggested?: boolean };
```

## New parts

The mock never needed these; the real app does:

| Part | For |
|---|---|
| Notice | Something happened by itself. "I couldn't tell that a new project was added" is this one |
| Empty | A list with nothing in it yet, and what to do about it |
| Problem | Something failed, in plain words, with the way out. Being logged out of Claude Code, for example |
| Loading | A page that is not there yet |
| ToEnd | There is more below, in the chat or on a page. A round arrow floats over it and goes to the end. It has its own icon, `down` |
| Pictures | Pasted pictures as thumbnails of 96 by 72 px, above the message box (each with a ✕) and in sent messages |
| FullPicture | One of them at its full size, over the window. Esc, the ✕ and a press outside close it |

## What changed while tidying

Shown in the guide as "Was", for the user to accept or refuse:

- The number of an answer and of an open source no longer fill up. Filled only means the main button.
- Code has one blue of its own. It used two of the area colours and that of "waits for you".
- **Six area colours** (the user, 2026-12-28: "there should be more area colors", and Core, Screens and Platform "should not be the names"): teal, rose, lime, sand, sky, clay, named by what they look like. A project has six areas at most. The coordinator names them; a new one takes the next free colour and keeps it. It also takes the picture that fits its work, or its first letter. The names in the guide are examples.
- Two greys for text instead of three, two for lines instead of four.
- The icons "page" and "keyboard" go: no screen uses them. "Move up in the queue" gets its own, it shared the send arrow.
- New state mark: "went wrong".

## Left out

Cards, switches, sliders, drop-down menus and charts, which are in the examples. No screen of Dovetail uses them. One is added when a screen needs it.

## How it is made

1. `mock/gui-style-guide/index.html`: one file, like the mock. It starts from the mock's Hairline and Depth styles.
2. The user goes through it and marks what to change.
3. The mock takes over the result. Once the user calls the style final, Soft and the other patterns go.
4. The names are the file names of the real app, in `crates/dovetail-gui/ui`, and the basics become its `tokens.css`.

**Checks:** text contrast at night and by day, nothing under 13 px, keyboard only, phone width, no movement when the system asks for less.

## Risks

- **Fewer sizes can make a screen denser or looser.** Section 6 shows the parts together, so this is seen before the mock changes.
- **Two copies of the styles** (guide and mock) until step 3. Changes go into the guide first.
