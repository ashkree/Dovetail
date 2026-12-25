# What a check costs, and how much can run at once

**Question (the user, 2026-12-25):** how many efforts and areas can run at the same time, and which checks should an area run itself: full type checks, or only simple lint rules with one final check at the end?

**Short answer:** it depends on what a check costs, not on what kind it is. Light checks run freely. Heavy ones run one at a time on the whole machine, under a memory limit, once per job instead of after every edit. Everything Dovetail runs also needs one shared limit, which is missing today.

**Dovetail is not a good example.** The user said so on 2026-12-25: its checks are light. The case to design for is their work PC (16 GB, Linux, little storage), where the type check and tests of a TypeScript backend use so much memory that the whole PC freezes. The home machine has 32 GB.

## What was measured, on Dovetail only

On the development machine (12 processor threads, 31 GB of memory), on Dovetail's code at `1afa57f` (about 140,000 lines of Rust). Each check ran after a real edit to a function in the core, in a code copy that had been built before. Memory is the highest amount held by the command and everything it started.

| Check | Time | Memory |
|---|---|---|
| Format | 1 s | 40 MB |
| Type check, one crate | 1 s | 360 MB |
| Lints including test code, one crate | 3 s | 900 MB |
| Unit tests, one crate (304 tests) | 2 s | 560 MB |
| One larger test file | 9 s | 650 MB |
| **All tests (1,487)** | **70 s** | **2.2 GB** |

| At the same time, in two code copies | Time | Result |
|---|---|---|
| All tests in both | 72 s each | All pass; 2.1 GB each |

- A copy with older code in it needs 19 s to build again before its first check.
- A full run mostly waits: its 74 test files run one after another and use about 1.5 processor threads on average. That is why two at once cost no extra time.

What stays in use while an area is on:

| | Amount |
|---|---|
| A Claude session | 130 to 290 MB of memory |
| A code copy's build output | 3.5 to 52 GB of disk; it grows until it is cleared |

## Why a PC can freeze today

Each session has a hard memory limit and no swap (`MemoryMax`, `MemorySwapMax=0`), which covers the checks it runs. Nothing limits all of them together.

| `[memory]` and `max_slices` | Coordinator | Workers | Allowed in total |
|---|---|---|---|
| Defaults | 4 GB | 3 of 3 GB | 13 GB |
| As set on the home machine | 8 GB | 3 of 12 GB | 44 GB, on a 31 GB machine |

On a 16 GB PC the defaults already leave only 3 GB for the system, browser and editor. The settings on the work PC are not known, and neither is whether the checks that froze it ran inside Dovetail.

**A shared limit works.** In a throwaway test, two boxes in one systemd slice with `MemoryMax=300M` each wanted 200 MB. Together they peaked at 300 MB, one was stopped, and the other finished.

## Recommendation

**Light or heavy, by cost.** A project's recipe lists its heavy commands. A check that needs more than about 1 GB or 10 seconds is heavy. Lint rules that use type information load the type checker, so in TypeScript they count as heavy too.

| Check | Who | When |
|---|---|---|
| Light: format, simple lint rules, tests of the changed file | Area | Whenever it likes |
| Heavy: full type check | Area, through the heavy queue | Once, when its job is done |
| Heavy: all tests | Coordinator, or the pull request's own checks | Once, before the work lands |

- **The heavy queue** lets one heavy check run at a time on the machine, whatever project or area asked for it. The others wait.
- Type checks run per job, not only at the end of the effort, because a type mistake in job 1 spreads into jobs 2 and 3.
- Where a pull request runs the tests on a server, the PC need not run them all. **The user's work repo does this** (type check and tests, 2026-12-25), so there the work PC skips the full test run.

**Limits, set per machine**

| | Home (32 GB) | Work PC (16 GB) |
|---|---|---|
| Builds at once | 2 | 1 |
| Areas on at once | 3 | 2 |
| Areas writing at once (code copies) | 2 | 1 |
| Heavy checks at once | 1 | 1 |
| One heavy check may use | 12 GB | 8 GB |
| Everything Dovetail runs, together | 20 GB | 9 GB |

A check that passes its limit is stopped and reported, and the PC stays usable. If the work project's type check needs more than 8 GB, it has to be split up; a queue cannot fix that.

**A build that waits for the user** keeps its place, and nothing is swapped out for it. Other builds use only slots that are free. A finished build holds no slot while it waits to be tried.

## What this does not show

- The work PC's numbers are a guess until its checks are measured. On that PC, in the project's folder, with the project's own command at the end:

```bash
systemd-run --user --wait --pipe --same-dir -E PATH="$PATH" -p MemoryMax=8G -p MemorySwapMax=0 npm run typecheck
```

  It prints the time and the memory peak, and cannot take more than 8 GB. "oom-kill" means that 8 GB was not enough.
- Two builds and three areas are a judgement. One coordinator reviews everything, and every finished build is something for the user to try. The [usage record](../plan/logging-and-usage.md) will show what more areas cost.
- The GUI does not exist yet, so its checks could not be measured.

## If the user agrees

- The shared limit is small and helps on the work PC at once, so it can be a build of its own before the area system. The heavy queue comes with the area system.
- [ADR 0038](../adr/0038-areas.md) gets the queue of builds and these limits.
- `AGENTS.md` and the landing skills together make every worker run the full check, against the user's rule of 2026-12-02. They should name the light checks for workers and the full one for the coordinator.
