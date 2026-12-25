# Dovetail runs natively on macOS, through `dovetail-platform`

**Status: Accepted.** Grilled and agreed with the user on 2026-12-25. Plan: `docs/plan/native-platform.md`, whose decisions P1–P13 this records.

Refines the "Linux primary" constraint in `AGENTS.md`: macOS is a second supported system. Linux stays the main one and its behaviour does not change.

Why: the user travels with a Mac and needs Dovetail on it. Without `/proc`, a Mac makes every process look dead, so Dovetail would release a session that native `claude` still holds. The clipboard and links have no working tool there either.

## Decision

- **One leaf crate for what differs (P1).** `dovetail-platform` depends on no workspace crate and holds three modules, each one public API with a file per system behind it: `dirs`, `proc` and `desktop`. A module is added only when a system needs it. `unsafe` stays forbidden (P8).
- **Process facts (P2)** come from `/proc` on Linux and from `sysinfo` on macOS. "Could not read" is an error, never "not running": `sysinfo` reports a missing fact as zero or as a missing process, so the crate asks the kernel with `kill(pid, 0)` before it calls a process gone.
- **Clipboard and links (P3).** macOS uses `arboard` for text and images (turned into PNG) and `open` for links. The Linux code, which runs `wl-clipboard` or `xclip`, stays in the core: moving it would change nothing for the user and risk what works.
- **Folders (P4, P9).** The Mac uses the same XDG-style folders as Linux. Only sockets differ: they live in `run/` inside the state folder, mode 0700, and `$XDG_RUNTIME_DIR` is ignored there. `DOVETAIL_*_DIR` wins on both.
- **File watching (P5)** uses `notify`'s FSEvents backend, with its own case in the event filter.
- **Terminal (P6):** kitty, on the Mac too.
- **CI (P7).** GitHub Actions checks formatting, lints, build and tests on Linux and macOS for every push. It is the only macOS build during development.
- **Install (P10, P11).** Built from source with `scripts/install.sh`, and `:upgrade` works the same way. The Mac starts with empty data: the user copies `config.toml` over and adds projects again.
- **Memory caps (P12).** The same `[memory]` settings. macOS has no cgroups, so the sampler that sums a session's process tree kills the largest process in it once the sum passes the cap, and the session itself only when it is the largest.
- **Out of scope (P13):** `agy` and slice previews on the Mac. Windows is parked; the plan keeps what was learned.

## Consequences

- macOS code is written without a Mac at hand: CI shows that it compiles and that its tests pass. Pasting, opening links and take-over need a trial on a real Mac.
- The macOS cap is sampled, so a fast spike can pass it briefly. On Linux the kernel enforces it.
- Three macOS-only dependencies: `sysinfo`, `arboard` and `png`. None is built on Linux.

## Alternatives rejected

- **`~/Library/Application Support`** (the choice of 2026-12-11). The same paths on both systems are easier to remember, document and copy between machines.
- **`$TMPDIR` for sockets.** macOS cleans it, and its length leaves little of the 104 bytes a socket path may have.
- **`pbpaste` and `pbcopy`.** They cannot read images.
- **`cfg` at each call site.** It spreads system code through the core, where neither system's tests see the other's half.
