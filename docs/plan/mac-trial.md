# Mac trial checklist

**Result, 2026-12-27: works on the user's MacBook, no issues reported.** They installed it, logged in to Claude Code and added a project. They did not say which steps below they ran, so the boxes are left open; the memory limit (part 3) is the one worth running before heavy work.

For the first run on a real Mac (step 4 of `native-platform.md`). CI passes on macOS, but these need a person, a screen or a real session. Use a throwaway git repo, not a real project. Allow about half an hour, plus the first build.

## 1. Install

- [ ] `xcode-select --install`
- [ ] Rust from https://rustup.rs
- [ ] kitty from https://sw.kovidgoyal.net/kitty/
- [ ] Claude Code: run `claude` once and log in. `claude --version` says 2.1.224 or later.
- [ ] In kitty:

```bash
git clone https://github.com/ashkree/Dovetail.git
cd Dovetail
scripts/bootstrap.sh
scripts/install.sh
dvtl
```

If `dvtl` is not found, follow the `PATH` step in the README's macOS section. To keep your settings, copy `~/.config/dovetail/config.toml` from the Linux machine before opening Dovetail.

## 2. Everyday use

- [ ] Dovetail opens on the Home chat and answers a message.
- [ ] Press `Esc`, then type `:project add ~/dovetail-test` (your throwaway repo). Dovetail says it was added, and `y` opens it. Send its coordinator a message.
- [ ] Start one slice on a tiny task. It finishes and shows up in the overview.
- [ ] Ask an agent for a three-item to-do list. The items tick off while it works.
- [ ] Copy text out of Dovetail, paste text in, and paste a screenshot.
- [ ] Open a link from a message. It opens in the browser.
- [ ] With the slice idle and selected, press `Space` `s` `t`. Claude Code opens in the same window with the same chat. Send it one short message, then leave with `/exit`. Dovetail comes back and shows that message.
- [ ] Press `Space` `s` `t` again, and this time close the whole kitty window. Open Dovetail again: the slice answers a new message. If Needs you asks about a take-over lock instead, note that down.
- [ ] Quit with `:q` and open Dovetail again. The conversation is still there.

## 3. Memory limits

- [ ] The memory shown for an agent is roughly what Activity Monitor shows for its `claude` process and the tools under it.
- [ ] In `~/.config/dovetail/config.toml`, note `slice_gb` under `[memory]` (no such line means the default, 3), then set `slice_gb = 1`, adding the `[memory]` heading if it is missing. With a slice open, ask it to run exactly this:

```bash
python3 -c "import os,time; x=[os.urandom(10**8) for _ in range(20)]; time.sleep(60)"
```

- [ ] Within about 10 seconds the command is killed, the slice keeps running, and Needs you says Dovetail stopped a process for memory.
- [ ] Put `slice_gb` back to what it was.

## 4. Upgrading

- [ ] With Dovetail open, run `scripts/install.sh --check` in another window. It says to close Dovetail first.
- [ ] Quit, run it again. It says Dovetail is not running.

## If something is wrong

Note the step, what you saw, and take a screenshot. The logs are under `~/.local/state/dovetail/`.

## Known limits on the Mac

- Preview servers, and agents you take over in their own terminal, run without a memory limit.
- `agy` sessions do not work yet.
- Projects and history do not move over from Linux.
