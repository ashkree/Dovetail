# Plan: the home screen (an alpha-nvim-style start buffer)

## Context

Dovetail started outside a project shows the coordinator of an unregistered folder, with a status-bar
warning ("not a Dovetail project yet: :project add keeps it"). There is no place that says what you
can do next. The user asked for a start buffer like alpha-nvim: a header, a few one-key actions and
the recent projects.

Settled with the user (2026-11-30):
- **When:** it shows on launch outside a project (the unregistered-folder case). Inside a project
  Dovetail opens on the coordinator as today.
- **What:** Dovetail header art, quick actions, recent projects. No per-project status.
- **Keys:** `<leader>h` and `:home` open it from anywhere (toggle, like `<leader>e`).

## The buffer

A new `BufferKind::Home` (`crates/dovetail-tui/src/layout/region.rs`), shown in the main region,
full width, like `BufferKind::Efforts`. State and drawing live in a new
`crates/dovetail-tui/src/buffers/home.rs`. It only reads the `Snapshot`; it sends nothing to the
core on its own.

Layout, centred both ways in the main region:

```
        ┌─ header art: a dovetail-joint motif with "dovetail", theme accent ─┐
                       v0.x · <date>

   Recent projects
     1  ◇ ssgit                ~/Documents/ssgit
     2  · Dovetail             ~/Documents/Dovetail
     …  (up to 9, the switcher's order: last opened first; Tangents left out)

   Actions
     a  Add this folder as a project      (only when the folder is unregistered)
     n  New research project              (opens  :project new  )
     p  All projects                      (the project switcher, <leader>pp)
     c  Chat with the coordinator         (closes home)
     ?  Keys
     q  Quit
```

- **Header:** a fixed multi-line `&'static str` in `home.rs`. When the region is narrower or shorter
  than the art, a one-line `dovetail` replaces it. No new dependency (no figlet crate).
- **Rows:** project rows reuse `switcher::project_items` for the label, glyph (◇ / ·) and folder
  detail, so they read the same as the switcher. Paths under `$HOME` show as `~/…`.
- **Selection:** `j`/`k` move a cursor over all rows, `Enter` runs the row. Digits `1`–`9` open a
  project directly; letters run actions. Opening a project goes through the existing
  `pick_project`, so its confirm ("This folder is not a project yet, so its chat is lost. Open …?")
  is unchanged.
- **Colour:** theme tokens only (accent for the header and keys, muted for paths).

## Keys and actions

All through the one keymap table (`keymap/table.rs`, `keymap/action.rs`, `keymap/command.rs`):
- `Action::ShowHome`: `bind(N, G, "<leader>h", Action::ShowHome)` and `("home", Action::ShowHome)`.
  Handled as `self.toggle_main(BufferKind::Home)`.
- Buffer-local scope `Scope::Buffer(BufferKind::Home)`: `j`/`k`/`Enter`, `1`–`9`
  (`Action::HomeOpenProject(u8)`), `a` → the existing `:project add` action, `n` → open the command
  line with `project new ` typed, `p` → the existing project picker action, `c` → the existing
  "focus coordinator" action, `?` → the existing keys help, `q` → the existing quit action. Where an
  action already exists the buffer binds that action, not a copy.
- `:keys` and the which-key popup list `<leader>h` under Views.

## When it shows at launch

In `App` (`crates/dovetail-tui/src/app/mod.rs`), on the first snapshot after `Hello`: if the
snapshot carries the `UNREGISTERED_WARNING`, show `BufferKind::Home` in the main region. Nothing
changes in the core: the coordinator of the unregistered folder starts as today, and `c` (or `i`
after leaving home) reaches it. After `:project add` succeeds, home stays until the user leaves it.

## Tests

- `crates/dovetail-tui/tests/` (MockCore): launch with an unregistered snapshot shows home;
  launch inside a project does not; `<leader>h` and `:home` toggle it; `2` on home asks to open the
  second recent project; `a` sends the same command as `:project add`; `a` is hidden for a
  registered folder.
- insta snapshots: home at 120×40 and at a narrow width (one-line header); the keys-picker snapshot
  count changes by one.
- `scripts/check.sh` passes.

## Docs

- `docs/ui-session-brief.md`: a short "Home" section (when it shows, layout, keys).
- `README.md` interaction table: `<leader>h`.
- `GLOSSARY.md`: **Home** (the start screen shown outside a project; _Avoid_: dashboard, greeter,
  splash).

## As built (2026-11-30)

- `1`–`9` are nine unit actions, `Action::HomeProject1`–`HomeProject9` (the action registry is a
  table of plain variants), so `:keys` lists them under Projects.
- The one-key actions are one table, `keymap::HOME_ACTIONS`; the buffer draws its rows from it.
- `Action::NewProject` from a key (or `:keys`) now opens the command line with `project new `
  typed; `:project new` with no name still prints its usage.
- `a` stays bound in a registered folder, where it sends `:project add` as before; it is only
  left off the screen there.

## Risks and open questions

- The coordinator of an unregistered folder still starts behind home and costs a session; leaving
  it lazy (start on `c`) would be a core change and is not part of this plan.
- Header art: a dovetail-joint motif (interlocking tails and pins) beside or above the word
  "dovetail" (user's choice, 2026-11-30). Its exact drawing is the builder's call.
- Number keys `1`–`9` are buffer-local on home only, so they don't clash with counts elsewhere.
