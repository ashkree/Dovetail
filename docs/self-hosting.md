# Building Dovetail inside Dovetail

From M10 on, the rest of the build runs inside Dovetail: the installed release drives the coordinator, the areas and the helpers, and each job is done in a code copy of its own. This page covers the daily flow, upgrading, recovering when something breaks, and dev builds inside a code copy.

## Once

1. `scripts/bootstrap.sh` creates Dovetail's directories, installs the role prompts, the skills and this repo's recipe (`~/.config/dovetail/projects/dovetail.toml`), and checks Claude Code, `git` and the memory caps. Run it again after any of them change in the repo: it updates installed files you never edited, and keeps an edited one with a warning (`--force` replaces that too).
2. `scripts/install.sh` installs the stable build to `~/.local/bin/dovetail`. Put `~/.local/bin` on your `PATH`.
3. In the repo, run `dovetail`, press `Esc` and type `:project add` (from anywhere else, `:project add <path>`, or `a` on Home). Dovetail says it was added; `y` opens it. This needs no agent and no login; asking Home in the chat works too. For Dovetail's own repo the recipe from step 1 is already there and is kept as it is. For any other project, Dovetail writes a starter recipe at `~/.config/dovetail/projects/<id>.toml`: the project's name, with `profile`, `skills`, `[worktree]` and `[env]` commented out, each with a one-line hint. An existing recipe is never overwritten. The coordinator's `project_add` tool writes the same starter and names its path in the reply.
4. Optional: pick the Claude account this project runs on (see "Claude profiles" below). Uncomment `profile = "<name>"` in the project's recipe.

## Daily flow

- Open `dovetail` in the repo. The coordinator's session resumes at once; a job that was cut off waits, and goes on at your next message to its worker.
- Plan with the coordinator. It files tasks (`tasks_create`) and gives jobs to areas, or to a helper for small work outside them (`areas_start_job`). Outside auto mode each start without a go on a plan asks you first, in Needs you.
- "Start a worker" in the window, and `:spawn` or `<leader>sn` in the TUI, start a helper yourself. It builds and lands, and is gone when it is done.
- **Slices from before helpers** finish as they are. Close one with `dd` on its row, or archive its task. Dovetail asks before removing a worktree with uncommitted or unpushed work.
- Quit with `:q`, or `Ctrl-C` twice. Either asks first if a turn is running. Every session ends with the app, and nothing runs in the background.
- **End of day (ADR 0012).** On the first quit of a day Dovetail asks "Close the day?". `y` asks the coordinator for its handoff and writes `~/.local/share/dovetail/projects/<id>/journal/YYYY-MM-DD.md` (its Handoff plus Dovetail's Facts), then quits; `n` quits now; `Esc` stays. `:eod` does the same without quitting. A handoff file the coordinator wrote there by hand works too.
- **Next morning** the coordinator starts as a new session, seeded with the newest journal file and your open tasks. Yesterday's transcript stays on disk; the coordinator's chat says where.

## How work lands

Each project picks a landing skill in its recipe, `~/.config/dovetail/projects/<id>.toml`. The line goes above the first `[table]`:

```toml
skills = ["land-on-main"]        # or: skills = ["open-pull-request"]
```

| The project has | Finished work |
|---|---|
| `land-on-main` | Rebases, runs the project's checks, and pushes to the default branch |
| `open-pull-request` | Rebases, runs the checks, pushes its own branch and opens a pull request with `gh`. You merge it |
| Both | Opens a pull request |
| Neither | Commits on its own branch and pushes nothing. The coordinator tells you which branch |

`[repos.<name>] skills = [...]` adds one for a single repo. **A project made before this needs the line once.** It applies to sessions started or resumed after the change; a session that is already running keeps what it started with.

## Trying finished work

Planned work comes back to you under "To try" in the window. "Try it" there runs one command in the code copy, on the work as it was built. Name it in the project's recipe, above the first `[table]`, or for one repo under `[repos.<name>]`:

```toml
try = "scripts/dev.sh --window"
```

`{worktree}` is the copy, and the recipe's `[env]` is set, as for `setup`. The command runs until it ends or you press "Stop trying", and jobs wait for the copy meanwhile. Without the line there is no such button; written while work waits, it shows a moment later. **A project made before this needs the line once**, Dovetail's own too if you edited its recipe.

How much runs at once follows the machine's memory, and can be set in `config.toml`:

| Setting | 24 GB and more | Less | What it limits |
|---|---|---|---|
| `max_builds` | 2 | 1 | Builds worked on |
| `max_areas_on` | 3 | 2 | Areas, helpers and old slices at work in a project. `max_slices` does nothing any more |
| `code_copies` | 2 | 1 | Code copies in use in a project |
| `[memory] total_gb` | 20 | 9 | Memory of all sessions together, on Linux |
| `[memory] heavy_gb` | 12 | 8 | One heavy check (below), on Linux |

Each code copy is a whole checkout with its own build output, so a second one needs that much disk again.

Once `to_try_limit` builds wait to be tried (5, in `config.toml`), a new plan says so and its button reads "Start anyway".

## Heavy checks take turns

A type check or a whole test run can need more memory than everything else together. List such commands in the project's recipe, and one runs at a time on the whole machine, whatever project it is for:

```toml
[checks]
heavy = ["npm run typecheck"]
```

Workers are told to run each once, when their work is done, as `dovetail heavy -- npm run typecheck`. It waits for its turn, says so, and may then use `[memory] heavy_gb` of its own. You can run it that way in a terminal too, and it takes its turn with theirs. `[repos.<name>] heavy = [...]` replaces the list for one repo.

This rests on what the worker is told: one that runs the command without `dovetail heavy` does not wait, and is held by its session's memory limit.

## Which sessions get which skills

Skills live in `~/.config/dovetail/skills/`: the ones Dovetail ships and your own.

| Skill | Sessions that get it |
|---|---|
| `land-on-main`, `open-pull-request` | Areas and helpers, in projects that name it in `skills` |
| `dovetail-mcp-skills` (changing MCP servers and skills) | The coordinator and Home, always |
| `review-before-done` (a fresh reviewer checks what an old slice did, or landed work you want checked) | The coordinator, always |
| `research-report` (findings with sources, then one recommendation) | The coordinator, always |
| Your own, named in `default_skills` or a project's `skills` | Every session of the project, but not Home |

`disable_skills` in a project's recipe turns any of them off there. When a shipped skill is not installed, the status bar says so at start; `scripts/bootstrap.sh` installs it.

## After a restart

Whatever was running when the app quit, was killed or crashed is reported on the next open:

- **A cut-off turn** raises "*agent*'s turn was cut off by a restart" in Needs you, with the last prompt. The agent is never continued for you. Message it to carry on.
- **A permission request** that was waiting is gone with its session. It shows in Activity as "*tool target*: request expired at restart". The agent asks again if it still needs to.
- **A `core_ask_user` question** stays in Needs you. Your answer reaches the agent as a message.
- **A slice whose worktree is gone** is archived, with a note in Activity.
- **A worktree no slice owns** raises one "Remove worktree" item. `y` removes it, and `d` keeps it for good. Nothing is deleted without your `y`.

## Upgrading

From inside the app (ADR 0014):

1. Type `:upgrade`. Dovetail fetches `origin/main` into a throwaway worktree and builds it in the background into `~/.local/share/dovetail/upgrade/`. It never builds over `~/.local/bin/dovetail`, and never in your checkout. `:upgrade --local` builds the checkout instead.
2. When the build is done, **Upgrade ready** appears in Needs you. A failed build is an Error item with the end of cargo's output; nothing is replaced.
3. `y` restarts once every agent is idle (no turn is cut off; the item lists the agents it waits for). `d` leaves the build staged: it is installed when you next quit with `:q`.
4. The restart is the normal quit, then the staged binary is renamed over the installed one, then Dovetail starts again in the same terminal, folder and arguments. Sessions resume as after any restart.
5. If the item says role prompts, skills or the recipe differ, they are not overwritten; run `scripts/bootstrap.sh` to take the new ones. It keeps the ones you edited, unless you add `--force`.

`dovetail upgrade [--local]` does the same from the shell: with no app running it builds and installs at once; with an app running in the project's folder it hands the build to that app, which offers **Upgrade ready**. If another project's app runs, it refuses ("close Dovetail first"). Only the installed `dovetail` upgrades; a dev build refuses. Needs `cargo` and `git`.

The installed binary is only replaced while no app and no helper of it runs. If one still does at the swap (another project's app), the build stays staged and Dovetail says so after it shuts down.

The old way still works: quit Dovetail (`:q`), pull, run `scripts/install.sh` (it refuses while an app runs, "close Dovetail first"), run `scripts/bootstrap.sh` if the role prompts, skills or recipe changed, and open `dovetail` again.

Hook and MCP paths always come from the running binary, so the installed app never points at `target/`, and rebuilding `target/` cannot break running sessions.

## Recovery

Everything Dovetail does is ordinary git and ordinary Claude Code, so if Dovetail itself breaks:

- `claude` in the repo still works. To pick up a slice's conversation, run `claude --resume <session id>` in its worktree, `<repo>/.worktrees/<name>` (ADR 0034; `.worktrees/` is listed in the repo's `.git/info/exclude`, so `git status` does not show it). Worktrees made before that live under `~/.local/share/dovetail/projects/<id>/worktrees/<name>` until `dovetail worktrees migrate` moves them. The ids are in the project's database: `sqlite3 ~/.local/share/dovetail/projects/<id>/state.db "select name, session_id from agents"`.
- Slice branches are plain `dovetail/<name>` branches, and their worktrees show in `git worktree list`.
- Dovetail's own state is in `~/.local/share/dovetail/` (databases), `~/.config/dovetail/` (config, roles, recipes) and `~/.local/state/dovetail/` (logs, launch files, worktree setup state). In the repo it writes only branches, the untracked `.worktrees/` folder and its line in `.git/info/exclude`; no tracked file.
- Moving old worktrees: with Dovetail closed, `dovetail worktrees migrate --dry-run` prints every step, then `dovetail worktrees migrate [--project <id>]... [--skip <id>]...` does them: `git worktree move` into `<repo>/.worktrees/`, `git worktree repair`, the stored paths, and Claude's per-folder state (transcripts, trust). Uncommitted work moves with the worktree; a locked worktree is skipped with a note.
- Still broken after a restart? Install the last good commit with `scripts/install.sh`.

## Moving a repo

Move the folder yourself, then tell Dovetail where it went (ADR 0033): `:project move [<repo>] <path>` in the app, or with Dovetail closed `dovetail project move <id> [--repo <name>] <path>`. `--dry-run` prints every change and stops. Dovetail checks it is the same repo (a shared root commit or remote; an empty repo with no remote needs `--force`) and that the old path no longer holds it, then updates the registry, runs `git worktree repair` for every worktree (those in `<repo>/.worktrees/` came along; older ones under the data folder stay where they are), re-points recorded worktree symlinks, rewrites recipe values that name the old path (comments kept), and carries Claude Code's per-folder state for sessions whose folder changed. The project id and its history stay as they are; one Activity note records the move. A symlink left at the old path is offered for removal (`--remove-link` removes it without asking); a real folder there is never touched.

If you skip that and just run `dovetail` in the moved folder, Dovetail notices: the folder is not registered, but it shares a root commit or remote with a registered repo whose stored path no longer holds it (gone, a different repo, or a symlink to here). A clone never counts, because the original is still in place. The app shows "This looks like <project>, moved from <old path>. Update its location? (y/n)". `y` makes the same move as above and reopens in that project; `n` leaves the folder as "not a Dovetail project yet". If another Dovetail has the project open it refuses ("close Dovetail in <project> first"). If two projects match, there is no prompt: a warning names both, and you pick with `dovetail project move <id> <path>`. A repo with no commits and no remote is never detected.

## Merging two projects

With Dovetail closed on both, `dovetail project merge <from> <into> [--drop-repos] [--dry-run]` folds `<from>` into `<into>` (ADR 0033). `--dry-run` prints every step and changes nothing (it reads copies of the databases). `<into>` keeps its numbers; `<from>`'s rows come in with new ids, so its task numbers change (the output lists `#old -> #new`, and so does an Activity note; old text keeps the numbers it was written with). `<from>`'s agents come in archived, its coordinator named "`<coordinator>` (`<from name>`, before merge)". The steps, in order:

1. `<from>`'s `state.db` is imported into `<into>`'s in one transaction, with the row counts checked per table. A failure here changes nothing.
2. Claude Code's task-list folders (`<claude home>/tasks/dovetail-<from>-…`) are renamed to the new list ids, never overwriting a file.
3. An Activity note in `<into>` records the merge; missing research files are written into `<into>`'s research folder.
4. In one registry transaction, `<from>`'s repos move to `<into>` (refused up front if both have a repo of the same name or path), or with `--drop-repos` are detached (their folders are not touched); then `<from>` is deleted from the registry.
5. Only then `<from>`'s recipe, data folder and setup state are deleted.

If step 2 or 4 fails, nothing is deleted and `<from>` is still registered; the error lists what is left to do by hand. Do not run the merge again: it refuses anyway, since `<into>` already holds `<from>`'s agents. Worktrees of `<from>`'s agents in `<repo>/.worktrees/` are left as they are and listed; remove them with `git worktree remove <path>` once you no longer need them. A merge refuses while `<from>` still has worktrees under its data folder (run `dovetail worktrees migrate --project <from>` first).

## Renaming a project's id

With Dovetail closed on it, `dovetail project rename-id <id> <new-id> [--name <display name>] [--dry-run]` changes a project's id (ADR 0033). The new id must be free, not `tangents`, and a valid id (lower case letters, digits, single dashes). In order: the registry row is renamed (with its repos) in one transaction; the data folder `<data>/projects/<id>/` moves to `<new-id>/` (if that fails the registry is renamed back); the recipe moves to `<new-id>.toml` (with `name` set when `--name` is given, and values naming the old data folder re-pointed) and so does the setup state; worktrees still under the data folder are repaired with `git worktree repair` and their symlinks re-pointed; Claude Code's per-folder state follows every folder that named the old id (the coordinator's `home/`, those worktrees) and the stored paths are updated; task lists `dovetail-<id>-…` become `dovetail-<new-id>-…` in `state.db` and in Claude Code's `tasks/` folders. A step after the folder move that fails is listed with how to finish it by hand; the rest go on. One Activity note records the rename; history is not rewritten.

## Setting a working directory

`:project dir <path>` in the app, or with Dovetail closed `dovetail project set-dir <id> <path>` (`--clear` to unset, `--dry-run` to print the changes and stop). The folder is created when missing, must not be another project's working directory, and gets `.dovetail/` in its `.git/info/exclude` when it is in a git repo (ADR 0031). Research files are rebuilt into `<path>/.dovetail/research/` at once (unless the recipe sets `research_dir`); the files in the old place stay. The coordinator moves too: from the CLI it gets a new session and a held note with the handoff and the open tasks, so it starts fresh in the new folder the next time Dovetail opens the project; its old transcript stays where it was. One Activity note records the change.

## Renaming a repo

With Dovetail closed on the project, `dovetail project rename-repo <id> <old-name> <new-name> [--dry-run]` (CLI only). The name is made kebab case and must be free in the project. Slices keep their repo, which they store by id; what stores the name follows: the registry, queued slice starts (`slice_queue.repo`), and the recipe's `[repos.<name>]` tables (headers renamed, comments kept). The coordinator gets a held note with the new name, and one Activity note records it.

## Adding a repo to a project

With Dovetail closed on the project, `dovetail project add-repo <id> <path> [--name <name>] [--dry-run]` (CLI only) adds the git repo holding `<path>` (`~` allowed). The repo's own top level is registered, so a repo nested in a working directory, or inside another repo, is added by itself. It is refused when the folder is in no git repo, when another project has the repo (the refusal names it), or when the project already has a repo by that name; the name defaults to the folder's, made kebab case. The registry stores its path, git common dir and fingerprint. Nothing is written into the repo then: `.worktrees/` goes into its `.git/info/exclude` when the first slice worktree is made (ADR 0034). The coordinator gets it with `--add-dir` at its next start, unless the repo is inside the coordinator's folder, where it sees it already. A project that had no repos and ran its slices in its working directory now gives new slices a worktree in `<repo>/.worktrees/`; the dry run lists where each open worktree-less slice runs afterwards. The coordinator gets a held note, and one Activity note records it.

## Example: folding a project into its company folder

This is the sequence for ssgit, for you to run with Dovetail closed. Before it, `ssgit` is a project whose only repo is the outer `~/Documents/ssgit` (no commits), and `ssgit-landing-page` is the big project, registered at the symlink `~/Documents/ssgit-landing-page` that points at `~/Documents/ssgit/projects/landing-page`. After it, there is one project `ssgit`: working directory `~/Documents/ssgit`, one repo `landing-page` at its real path, every task of both (ssgit's renumbered after landing-page's). Run each command with `--dry-run` first and read what it prints; `scripts/try-project-move.sh` runs the whole sequence on scratch data and shows each dry run.

```sh
# 1. Fold ssgit into ssgit-landing-page; the outer repo stops being a repo of the project.
dovetail project merge ssgit ssgit-landing-page --drop-repos --dry-run
dovetail project merge ssgit ssgit-landing-page --drop-repos
# 2. The merged project takes the id and name ssgit.
dovetail project rename-id ssgit-landing-page ssgit --name ssgit --dry-run
dovetail project rename-id ssgit-landing-page ssgit --name ssgit
# 3. The company folder becomes its working directory (research goes to .dovetail/research).
dovetail project set-dir ssgit ~/Documents/ssgit --dry-run
dovetail project set-dir ssgit ~/Documents/ssgit
# 4. Re-point the repo from the symlink to the real folder, and remove the symlink.
dovetail project move ssgit ~/Documents/ssgit/projects/landing-page --remove-link --dry-run
dovetail project move ssgit ~/Documents/ssgit/projects/landing-page --remove-link
# 5. Name the repo after its folder.
dovetail project rename-repo ssgit ssgit-landing-page landing-page --dry-run
dovetail project rename-repo ssgit ssgit-landing-page landing-page
# 6. Open it.
cd ~/Documents/ssgit && dovetail
```

The coordinator starts fresh in `~/Documents/ssgit`, seeded with the handoff and the open tasks. Old ssgit's coordinator and subagents are in the merged project as archived agents. `~/Documents/ssgit/research/` is left as it was.

## Claude profiles

A profile is a Claude Code account, kept in its own config folder (ADR 0009). Each project picks one, and every session of the project runs under it. A project without one uses your default `~/.claude`, as before.

1. `dovetail login maveron` creates the profile (under `~/.local/share/dovetail/profiles/maveron`), adds it to `~/.config/dovetail/config.toml`, and opens Claude Code in it. Type `/login`, sign in with that account, then `/exit`.
2. Add `profile = "maveron"` to the project's recipe, `~/.config/dovetail/projects/<id>.toml`. A starter recipe has the line commented out: remove the `# `.
3. Restart Dovetail in that project. The header now starts with `maveron`, and the usage figures are that account's.

To name your existing login too, add it by hand under `[profiles]`, for example `walid = "~/.claude"`. `dovetail login --list` shows every profile, its folder, and whether it is logged in.

To make every project without a `profile` in its recipe use one named profile, set `default_profile = "maveron"` at the top of `config.toml` (the name must be listed under `[profiles]`). This moves **every** project without a recipe profile, including unregistered folders and Home (unless `[home].profile` is set), to that account; sessions recorded under the old one start fresh. An unlisted name is reported in Needs you as a `default_profile` error, and no session starts.

- When a project's profile changes, sessions recorded under the old one start fresh: one Needs-you item says how many. Tasks, decisions and worktrees are kept. A session never resumes under another account.
- An unknown profile name shows as an error in Needs you, and no session starts until you fix it. So does a recipe `[env]` that sets `CLAUDE_CONFIG_DIR`: use `profile = …` instead.
- `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN` or `CLAUDE_SECURESTORAGE_CONFIG_DIR` in your environment override every profile's login, so leave them unset.
- A new profile starts without your `~/.claude` settings, skills and plugins. Copy over what you want; Dovetail itself needs none of them.

## Changing config.toml while Dovetail runs

`~/.config/dovetail/config.toml` is read again whenever it changes; no restart is needed for most settings (task #59).

- **Edits to the file** apply when you save, except the sensitive settings: `claude`, `[mcp.*]`, `[profiles]`, `default_profile`, `[home]`'s `driver` and `profile`, `default_mcps`, `default_skills` and `[suites]`. Agents can write the file too, so a change to one of those is held: everything else in the edit applies, and Needs you asks "config.toml changed: apply these sensitive changes?" with the lines and warnings. `y` applies them; `d` leaves them for the next restart and does not ask again until they change. If the file does not parse, the running settings stay and the status bar says what is wrong until you fix it. Sessions cannot edit or write anything under `~/.config/dovetail/` (a `--disallowedTools` rule on every Claude Code launch; agy has no per-path rule, and Bash is not covered).
- **Agents** (the coordinator and Home) call `config_propose`. The change waits in Needs you with the exact lines it changes and how each one takes effect; Warnings mark what runs a program (`[mcp.*]`, `claude`, `[home].driver`, `default_mcps`), widens what sessions get (`[suites]`, `default_skills`) or changes the billed account. `y` writes the file, keeping your comments, and reloads it, but only if the file still gives the lines you saw: if it changed meanwhile, nothing is written and you are asked again with the new lines. `d` leaves it alone. Slices and side chats cannot propose changes. If you set `[suites]` lists yourself, add `"config"` to a role to give it the tool.
- **Applies now:** `max_areas_on`, `max_builds`, `code_copies`, `max_efforts`, `to_try_limit`, `reading_width`, `extra_models`, and `[memory]`. New caps reach running sessions too (`systemctl --user set-property --runtime <scope> MemoryMax=…`), when memory caps are on.
- **New or resumed sessions:** `default_model`, `side_chat_model`, `[suites]`, `default_mcps`, `default_skills`, `[mcp.*]`, and `[home]`'s model, effort and profile.
- **Home and projects opened from now:** `[profiles]` and `default_profile`; this project's running sessions keep their account until a restart.
- **Needs a restart:** `claude` and `[home].driver`.

## Dev builds inside a code copy

A worker on Dovetail builds and runs its own `dovetail` from its code copy. That dev build must never touch your live state. The recipe's `[env]` gives every copy its own directories:

```toml
DOVETAIL_DATA_DIR = "{worktree}/target/dovetail-dev/data"
DOVETAIL_CONFIG_DIR = "{worktree}/target/dovetail-dev/config"
DOVETAIL_STATE_DIR = "{worktree}/target/dovetail-dev/state"
DOVETAIL_RUNTIME_DIR = "/tmp/dvt-{worktree_hash}"
```

- `{worktree}` is the code copy, and `{worktree_hash}` is eight hex digits from its path.
- The runtime directory holds unix sockets, whose paths are limited to about 108 bytes, so it stays short under `/tmp`.
- These are Dovetail's own variables, not `XDG_*`. The worker's Claude Code session inherits its environment, and moving its `XDG_*` would also move Claude Code's files and the messaging sockets that link it to the coordinator.
- The installed hook and MCP bridge are pinned to your live directories in their launch files, so the worker's dev variables never redirect them.

A dev build's state lives in the worktree's `target/`, which git ignores, and goes away with the worktree. Its socket directory under `/tmp` is cleared at reboot.
