//! Obsidian-style fuzzy command palette opened by `:` in Normal mode (task #75).
//!
//! Reuses [`Picker`] over [`Action`] items derived directly from [`crate::keymap::command::COMMANDS`]
//! (single source of truth).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::fmt;
use crate::keymap::action::Action;
use crate::keymap::command::{self, CommandEntry};
use crate::keymap::mode::Mode;
use crate::keymap::{Keymap, Scope};
use crate::overlay::picker::{Picker, PickerItem, PickerOutcome};
use crate::theme::Theme;

/// What a key in the command palette produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteOutcome {
    /// Still open.
    Pending,
    /// Closed without running anything.
    Closed,
    /// Run a command that takes no required arguments (or opens its own prompt flow).
    Run(Action),
    /// Close the palette and open a labelled 1-line argument prompt for `action`.
    PromptArg {
        /// The command's action.
        action: Action,
        /// Prompt label shown on the 1-line input row.
        label: &'static str,
    },
    /// User typed a raw command + arguments directly; execute immediately via `run_with_arg`.
    Direct {
        /// The parsed action.
        action: Action,
        /// The parsed argument text.
        arg: String,
    },
    /// Query matched no palette item and failed `command::parse`.
    Unknown(String),
}

/// Fuzzy command palette wrapping [`Picker<Action>`].
pub struct CommandPalette {
    picker: Picker<Action>,
    /// Whether the user explicitly moved the selection with arrows / `Ctrl-j` / `Ctrl-k` since
    /// opening or since the last query edit.
    navigated: bool,
}

impl CommandPalette {
    /// Opens a fresh command palette populated from [`command::COMMANDS`].
    pub fn new(map: &Keymap, scopes: &[Scope], theme: &Theme) -> Self {
        let items = palette_items(map, scopes, theme);
        Self {
            picker: Picker::new("Commands", items).preview_from_top(),
            navigated: false,
        }
    }

    /// Underlying [`Picker`] for rendering.
    pub fn picker(&self) -> &Picker<Action> {
        &self.picker
    }

    /// Handles a key press in the command palette.
    pub fn key(&mut self, event: KeyEvent) -> PaletteOutcome {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        match event.code {
            KeyCode::Down | KeyCode::Char('j') if ctrl || event.code == KeyCode::Down => {
                self.navigated = true;
                self.picker.key(event);
                PaletteOutcome::Pending
            }
            KeyCode::Up | KeyCode::Char('k') if ctrl || event.code == KeyCode::Up => {
                self.navigated = true;
                self.picker.key(event);
                PaletteOutcome::Pending
            }
            KeyCode::Esc => PaletteOutcome::Closed,
            KeyCode::Enter => self.on_enter(),
            _ => {
                self.navigated = false;
                match self.picker.key(event) {
                    PickerOutcome::Closed => PaletteOutcome::Closed,
                    PickerOutcome::Pending | PickerOutcome::Chosen(_) => PaletteOutcome::Pending,
                }
            }
        }
    }

    /// Resolves `Enter`:
    /// - Empty query without navigation closes safely.
    /// - Direct `cmd arg` (non-empty arg) executes directly via `command::parse`.
    /// - Exact command name (when not navigated away) runs or prompts for that command.
    /// - Otherwise runs or prompts for the highlighted fuzzy match.
    /// - If nothing matches, reports the `command::parse` error.
    fn on_enter(&self) -> PaletteOutcome {
        let raw = self.picker.query().trim();
        if raw.is_empty() {
            if !self.navigated {
                return PaletteOutcome::Closed;
            }
            return self
                .picker
                .selected()
                .map_or(PaletteOutcome::Closed, |item| outcome_for_action(item.key));
        }

        if let Ok(parsed) = command::parse(raw) {
            if !parsed.arg.is_empty() {
                return PaletteOutcome::Direct {
                    action: parsed.action,
                    arg: parsed.arg,
                };
            }
            if !self.navigated {
                return outcome_for_action(parsed.action);
            }
        }

        if let Some(item) = self.picker.selected() {
            return outcome_for_action(item.key);
        }

        match command::parse(raw) {
            Ok(parsed) if !parsed.arg.is_empty() => PaletteOutcome::Direct {
                action: parsed.action,
                arg: parsed.arg,
            },
            Ok(parsed) => outcome_for_action(parsed.action),
            Err(err) => PaletteOutcome::Unknown(err.to_string()),
        }
    }

    /// Preview lines for the currently highlighted command: full syntax, description, keybinding
    /// hints, and whether it takes arguments.
    pub fn preview(
        &self,
        map: &Keymap,
        scopes: &[Scope],
        width: usize,
        theme: &Theme,
    ) -> Vec<Line<'static>> {
        let Some(selected) = self.picker.selected() else {
            let raw = self.picker.query().trim();
            if raw.is_empty() {
                return Vec::new();
            }
            if let Ok(parsed) = command::parse(raw) {
                return direct_preview(raw, parsed.action, width, theme);
            }
            return fmt::wrapped_lines(
                &format!("No matching command for \"{raw}\"."),
                width,
                theme.dim(),
            );
        };
        command_preview(map, scopes, selected.key, width, theme)
    }
}

fn outcome_for_action(action: Action) -> PaletteOutcome {
    match command::args_of(action) {
        Some(spec) if spec.required => match spec.prompt {
            Some(label) => PaletteOutcome::PromptArg { action, label },
            None => PaletteOutcome::Run(action),
        },
        _ => PaletteOutcome::Run(action),
    }
}

/// Builds the palette rows directly from [`command::unique_commands`], grouped by [`Action::group`].
pub fn palette_items(map: &Keymap, scopes: &[Scope], theme: &Theme) -> Vec<PickerItem<Action>> {
    let mut entries = command::unique_commands();
    // Keep sections contiguous so `Picker` renders each group heading once.
    entries.sort_by_key(|e| e.action.group());
    entries
        .into_iter()
        .map(|entry| entry_to_item(&entry, map, scopes, theme))
        .collect()
}

fn entry_to_item(
    entry: &CommandEntry,
    map: &Keymap,
    scopes: &[Scope],
    theme: &Theme,
) -> PickerItem<Action> {
    let action = entry.action;
    let hint = key_hint(map, scopes, action);
    let detail = match hint {
        Some(keys) => keys,
        None => action.describe().to_owned(),
    };
    let aliases = entry.aliases.join(" ");
    let haystack = if aliases.is_empty() {
        format!(
            "{} {} {}",
            entry.name,
            action.describe(),
            action.group().name()
        )
    } else {
        format!(
            "{} {aliases} {} {}",
            entry.name,
            action.describe(),
            action.group().name()
        )
    };
    let takes_required = command::args_of(action).is_some_and(|a| a.required);
    let (glyph, color) = if takes_required {
        ("›", theme.working)
    } else {
        (":", theme.focus)
    };
    PickerItem {
        key: action,
        label: entry.name.to_owned(),
        haystack,
        detail,
        glyph,
        color,
        depth: 0,
        section: action.group().name(),
    }
}

/// Shortest Normal-mode keybinding for `action` in `scopes`, falling back to any Normal-mode
/// binding in another view.
fn key_hint(map: &Keymap, scopes: &[Scope], action: Action) -> Option<String> {
    if let Some(here) = map.label_for(action, Mode::Normal, scopes) {
        return Some(here);
    }
    map.bindings_of(action)
        .into_iter()
        .find(|(mode, _, _)| *mode == Mode::Normal)
        .map(|(_, _, keys)| keys)
}

fn command_preview(
    map: &Keymap,
    scopes: &[Scope],
    action: Action,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let entries = command::unique_commands();
    let entry = entries.iter().find(|e| e.action == action);
    let name = entry.map_or("", |e| e.name);
    let args = command::args_of(action);

    let syntax = match args {
        Some(spec) => format!(":{name} {}", spec.syntax),
        None => format!(":{name}"),
    };
    let mut lines = vec![Line::from(Span::styled(
        syntax.clone(),
        theme.accent().add_modifier(Modifier::BOLD),
    ))];

    let mut meta = vec![action.group().name().to_owned()];
    if let Some(entry) = entry
        && !entry.aliases.is_empty()
    {
        let aliases: Vec<String> = entry.aliases.iter().map(|a| format!(":{a}")).collect();
        meta.push(format!("aliases: {}", aliases.join(", ")));
    }
    lines.push(Line::from(Span::styled(meta.join(" · "), theme.dim())));
    lines.push(Line::default());
    lines.extend(fmt::wrapped_lines(action.describe(), width, theme.body()));

    let bindings: Vec<String> = map
        .bindings_of(action)
        .into_iter()
        .filter(|(mode, _, _)| *mode == Mode::Normal)
        .map(|(_, scope, keys)| {
            if scopes.contains(&scope) {
                keys
            } else {
                match scope {
                    Scope::Buffer(kind) => format!("{keys} ({kind:?})"),
                    Scope::Confirm => format!("{keys} (Confirm)"),
                    Scope::Global => keys,
                }
            }
        })
        .collect();
    if !bindings.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled("Keybinding", theme.dim())));
        for b in bindings {
            lines.push(Line::from(Span::styled(format!("  {b}"), theme.accent())));
        }
    }

    lines.push(Line::default());
    let arg_note = match args {
        Some(spec) if spec.required => "Takes arguments — Enter opens a prompt",
        Some(_) => "Optional arguments — Enter runs immediately",
        None => "No arguments — Enter runs immediately",
    };
    lines.push(Line::from(Span::styled(arg_note, theme.dim())));
    if args.is_some() {
        lines.push(Line::from(Span::styled(
            format!("Or type directly: {syntax}"),
            theme.dim(),
        )));
    }
    lines
}

fn direct_preview(raw: &str, action: Action, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(Span::styled(
            format!(":{raw}"),
            theme.accent().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled("Direct command", theme.dim())),
        Line::default(),
    ];
    lines.extend(fmt::wrapped_lines(action.describe(), width, theme.body()));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "Enter executes directly",
        theme.dim(),
    )));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn enter() -> KeyEvent {
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
    }

    fn palette() -> CommandPalette {
        CommandPalette::new(&Keymap::default_map(), &[Scope::Global], &Theme::default())
    }

    #[test]
    fn lists_every_unique_command_from_commands_table() {
        let p = palette();
        let expected = command::unique_commands().len();
        assert_eq!(p.picker().shown().len(), expected);
    }

    #[test]
    fn empty_enter_without_navigation_closes() {
        let mut p = palette();
        assert_eq!(p.key(enter()), PaletteOutcome::Closed);
    }

    #[test]
    fn direct_command_with_args_executes_directly() {
        let mut p = palette();
        for c in "effort new Auth".chars() {
            p.key(key(c));
        }
        assert_eq!(
            p.key(enter()),
            PaletteOutcome::Direct {
                action: Action::EffortNew,
                arg: "Auth".into(),
            }
        );
    }

    #[test]
    fn selecting_arg_command_opens_labelled_prompt() {
        let mut p = palette();
        for c in "effort rename".chars() {
            p.key(key(c));
        }
        assert_eq!(
            p.key(enter()),
            PaletteOutcome::PromptArg {
                action: Action::EffortRename,
                label: "Rename effort › ",
            }
        );
    }

    #[test]
    fn selecting_no_arg_command_runs_immediately() {
        let mut p = palette();
        for c in "home".chars() {
            p.key(key(c));
        }
        assert_eq!(p.key(enter()), PaletteOutcome::Run(Action::ShowHome));
    }
}
