# gui-tauri: React in a Tauri window stays well under 500 MB

**Status:** run 2026-12-25 on the development machine (Linux, NVIDIA, WebKitGTK 2.54). **Passes.** The user chose React with Tauri and set the memory limit at **500 MB soft, 600 MB hard**.

**Recommendation:** build the GUI on React and Tauri with the three rules below. They took the peak from about 680 MB or more to **277 MB** with 2,000 messages, scrolled from end to end.

## The three rules

1. **The page holds only what is near the screen.** Rust keeps the chat and hands out pages of it. The test keeps 16 messages in the page, of which about 5 are visible; the rest are spare, so scrolling shows no gaps.
2. **Rust formats the messages** (`pulldown-cmark`, already a dependency). Formatting in the page left garbage behind for every message scrolled past, and the page's script was larger.
3. **On Linux, load no graphics driver.** WebKitGTK loads the driver once in the window and again in the page. Without it the processor draws the page, which was enough for 60 frames a second here.

## Results

Memory is PSS summed over the app and the web engine's processes, the method behind the old GUI's 510 MB. One run each, except the recommended setup, which was run twice (peaks 275 and 277 MB).

| Setup | Messages | At rest | After scrolling | Peak |
|---|---|---|---|---|
| Empty window | none | 348–355 MB | | |
| Empty window, no driver | none | 197 MB | | |
| First version: 40 messages in the page, formatted there | 2,000 | 446 MB | 677 MB | not recorded |
| The same, no driver | 2,000 | 236 MB | 452 MB | not recorded |
| Rules 1 and 2 | 2,000 | 365 MB | 404 MB | 414 MB |
| **Rules 1, 2 and 3 (recommended)** | 2,000 | **214 MB** | **252 MB** | **277 MB** |
| As the old GUI did it: every message in the page, plus seven more chats | 300 | 461 MB | 459 MB | 469 MB |

With the recommended setup:

- **Start:** the chat was on screen 0.2 s after launch.
- **Scrolling** through all 2,000 messages: 60 frames a second, about a fifth of one processor core.
- **A reply arriving** at 30 pieces a second: no frame took longer than 18 ms.
- **The growth is garbage, not loaded messages.** In the first version without the driver, 18 s of rest brought it from about 450 MB down to 263 MB.

## Not measured

- **A real screen.** Every run used a virtual display of 1440×900; the monitors were asleep. Rule 3 needs a check on a real screen, above all a large or high-density one, where the processor has more to draw. Keep it a setting, with the driver as the fallback: rules 1 and 2 alone already stay under 500 MB.
- **The real core.** Rust held sample messages only. The old GUI's window process, core included, was 123–141 MB; the empty one here is 132–143 MB with the driver, so the core looks small, but it has to be measured.
- **macOS.** It uses its own web engine, so none of these numbers apply there.
- Canvases, images and long code blocks.

## For the real build

- HTML inside a message must be shown as text, and unsafe links dropped. The spike does the first and has no test for either.
- The driver is switched off with environment variables set before the window opens; see `LIGHT` in `measure.py`.

## Run it

```bash
cd spikes/gui-tauri/ui && npm ci && npx vite build && cd .. && cargo build --release
python3 measure.py light-2000
```

`measure.py --help` lists the options, and `CASES` in it the setups. `paged-2000-js` and `light-2000-js` format in the page; the first version also kept 40 messages (`SIZE` in `ui/src/main.tsx`).
