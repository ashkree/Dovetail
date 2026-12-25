# What a check costs, and how much can run at once

**Question (the user, 2026-12-25):** how many efforts and areas can run at the same time, and which checks should an area run itself: full type checks, or only simple lint rules with one final check at the end?

**Short answer:** let areas run type checks, lints and the tests of what they changed; together they take seconds. Keep the full check for the coordinator, once before each landing on `main`. Checks are not what limits the number of areas here. Disk space for code copies, Claude's usage limits and the user's attention are.

## What was measured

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

## Recommendation

**Checks**

| Who | When | What |
|---|---|---|
| Area | While working | Types and lints of the crates it changed |
| Area | Before it reports | The same, and the tests of what it changed |
| Coordinator | Before each landing on `main` | The full check, once |

Not only once at the end of an effort: with a queue, the next build starts from `main`, so a fault that lands with step 1 would be under everything after it.

**Limits, set per machine**

| | This machine (31 GB) | A 16 GB machine with little storage |
|---|---|---|
| Builds at once | 2: the current one, and the next in free slots | 1 |
| Areas on at once | 3 | 2 |
| Code copies, so areas writing at once | 2 | 1 |
| Full checks at once | 1 | 1 |

- Memory at the worst moment on the 16 GB machine: the coordinator and two areas, about 0.9 GB, plus one full check, 2.2 GB. The rest is for the system, Dovetail and the user's own programs.
- Two builds is a judgement, not a measurement. One coordinator reviews everything, and every finished build is something for the user to try.
- Three areas is at the low end of the three to five workers that agent-team documentation suggests ([area sessions](area-sessions.md)). More areas also use up the Claude limits faster; the [usage record](../plan/logging-and-usage.md) will show by how much.

## What this does not show

- Only one project was measured. A larger one, or one in another language, can have slow type checks. The limits are therefore settings.
- The 16 GB column is worked out, not measured there.
- The GUI does not exist yet, so its checks could not be measured.
- The two full runs at once were done one time.

## If the user agrees

- [ADR 0038](../adr/0038-areas.md) gets the queue and the limits.
- `AGENTS.md` says that work is done when `scripts/check.sh` passes, and the landing skills tell a worker to run the project's checks. Together they make every worker run the full check, against the user's rule of 2026-12-02. `AGENTS.md` should name the short checks for workers and the full one for the coordinator.
