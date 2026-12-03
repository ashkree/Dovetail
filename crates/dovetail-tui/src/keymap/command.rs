//! `:` commands. Each resolves to an [`Action`] plus whatever text followed it.

use dovetail_api::research::ResearchKind;
use dovetail_api::tracking::effort::{EffortKind, NewEffort};
use dovetail_api::tracking::task::TaskId;

use crate::keymap::action::Action;

/// What the user typed after `:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// The action the command names.
    pub action: Action,
    /// The rest of the line, trimmed.
    pub arg: String,
}

/// A command line that names no command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    /// Nothing after `:`.
    #[error("empty command")]
    Empty,
    /// No command has this name.
    #[error("unknown command :{0}")]
    Unknown(String),
}

/// Every `:` command name and the action it runs. `:keys` reads it to show the commands of an
/// action; [`parse`] reads it to resolve a name. `project add`, `project new`, `project dir` and
/// `project move` are two words but one command each.
pub const COMMANDS: &[(&str, Action)] = &[
    ("q", Action::Quit),
    ("quit", Action::Quit),
    ("q!", Action::ForceQuit),
    ("quit!", Action::ForceQuit),
    ("handoff", Action::Handoff),
    ("fresh", Action::FreshSession),
    ("upgrade", Action::Upgrade),
    ("round", Action::StartRound),
    ("research", Action::ListResearch),
    ("spawn", Action::NewSlice),
    ("ask", Action::NewSideChat),
    ("tangent", Action::NewTangent),
    ("tangents", Action::ShowTangents),
    ("interrupt", Action::Interrupt),
    ("decide", Action::TaskAddDecision),
    // Aliases: every action a key reaches can be named here too.
    ("focus", Action::ToggleFocusMode),
    ("read", Action::ToggleReadingMode),
    ("reading", Action::ToggleReadingMode),
    ("inbox", Action::FocusInbox),
    ("coordinator", Action::FocusCoordinator),
    ("alternate", Action::AlternateAgent),
    ("activity", Action::ShowActivity),
    ("messages", Action::ShowMessages),
    ("efforts", Action::ShowEfforts),
    ("effort new", Action::EffortNew),
    ("effort rename", Action::EffortRename),
    ("effort goal", Action::EffortGoal),
    ("effort close", Action::EffortClose),
    ("effort reopen", Action::EffortReopen),
    ("effort move", Action::EffortMoveTask),
    ("effort focus", Action::EffortFocus),
    ("effort strip", Action::ToggleEffortStrip),
    ("effort chat", Action::StartEffortLead),
    ("home", Action::ShowHome),
    ("worktree", Action::OpenSliceWorktree),
    ("worktree-path", Action::CopySliceWorktreePath),
    ("switch", Action::PickAgent),
    ("skills", Action::PickCommand),
    ("commands", Action::PickCommand),
    ("find", Action::PickAny),
    ("add", Action::QuickCapture),
    ("capture", Action::QuickCapture),
    ("mode", Action::CyclePermissionMode),
    ("perm", Action::CyclePermissionMode),
    ("model", Action::PickModel),
    ("mcp", Action::ShowMcp),
    ("usage", Action::ShowUsage),
    ("takeover", Action::TakeOver),
    ("keys", Action::ShowKeys),
    ("project", Action::SwitchProject),
    ("project add", Action::RegisterProject),
    ("project new", Action::NewProject),
    ("project dir", Action::SetWorkingDir),
    ("project move", Action::MoveRepo),
    ("register", Action::RegisterProject),
    #[cfg(debug_assertions)]
    ("panic", Action::DebugPanic),
];

/// Argument metadata for a `:` command: syntax hint, whether an argument is required, and the
/// 1-line prompt label shown when chosen from the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandArgs {
    /// Syntax shown in the palette preview (e.g. `<name> [--kind <kind>] [goal]`).
    pub syntax: &'static str,
    /// Prompt label shown when selected from the palette without arguments.
    /// `Some(label)` opens a labelled 1-line argument prompt (`InputTarget::CommandArg`).
    /// `None` means the command either runs immediately with no arguments or opens its own
    /// dedicated prompt flow (`spawn`, `ask`, `tangent`, `decide`).
    pub prompt: Option<&'static str>,
    /// Whether the command prompts for arguments when chosen without them.
    pub required: bool,
}

/// Argument metadata for `action`, or `None` when it takes no arguments.
pub const fn args_of(action: Action) -> Option<CommandArgs> {
    match action {
        Action::EffortNew => Some(CommandArgs {
            syntax: "<name> [--kind <kind>] [goal]",
            prompt: Some("New effort (<name> [--kind <kind>] [goal]) › "),
            required: true,
        }),
        Action::EffortRename => Some(CommandArgs {
            syntax: "<name>",
            prompt: Some("Rename effort › "),
            required: true,
        }),
        Action::EffortGoal => Some(CommandArgs {
            syntax: "<text>",
            prompt: Some("Effort goal › "),
            required: true,
        }),
        Action::NewProject => Some(CommandArgs {
            syntax: "<name> --research",
            prompt: Some("New project (<name> --research) › "),
            required: true,
        }),
        Action::MoveRepo => Some(CommandArgs {
            syntax: "[<repo>] <path>",
            prompt: Some("Move repo ([<repo>] <path>) › "),
            required: true,
        }),
        Action::StartRound => Some(CommandArgs {
            syntax: "<task> <brief> | close | drop <task> [n]",
            prompt: Some("Research round (<task> <brief> | close) › "),
            required: true,
        }),
        Action::NewSlice => Some(CommandArgs {
            syntax: "<name> [brief]",
            prompt: None,
            required: true,
        }),
        Action::NewSideChat => Some(CommandArgs {
            syntax: "<question>",
            prompt: None,
            required: true,
        }),
        Action::NewTangent => Some(CommandArgs {
            syntax: "<question>",
            prompt: None,
            required: true,
        }),
        Action::TaskAddDecision => Some(CommandArgs {
            syntax: "<decision>",
            prompt: None,
            required: true,
        }),
        Action::Upgrade => Some(CommandArgs {
            syntax: "[--local]",
            prompt: None,
            required: false,
        }),
        Action::ListResearch => Some(CommandArgs {
            syntax: "[kind <decision|question>]",
            prompt: None,
            required: false,
        }),
        Action::Interrupt => Some(CommandArgs {
            syntax: "[agent]",
            prompt: None,
            required: false,
        }),
        Action::EffortFocus => Some(CommandArgs {
            syntax: "[name]",
            prompt: None,
            required: false,
        }),
        Action::StartEffortLead => Some(CommandArgs {
            syntax: "[brief]",
            prompt: None,
            required: false,
        }),
        Action::PickModel => Some(CommandArgs {
            syntax: "[name]",
            prompt: None,
            required: false,
        }),
        Action::SetWorkingDir => Some(CommandArgs {
            syntax: "[<path> | --clear]",
            prompt: None,
            required: false,
        }),
        _ => None,
    }
}

/// One unique command derived from [`COMMANDS`]: its canonical name, any aliases, and its action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    /// Canonical command name (e.g. `"quit"`, `"effort new"`).
    pub name: &'static str,
    /// Other names in [`COMMANDS`] that resolve to the same action (e.g. `["q"]`).
    pub aliases: Vec<&'static str>,
    /// The action the command runs.
    pub action: Action,
}

/// Unique user-facing commands derived from [`COMMANDS`] (deduplicated by [`Action`], excluding
/// debug-only commands).
pub fn unique_commands() -> Vec<CommandEntry> {
    let mut entries: Vec<CommandEntry> = Vec::new();
    for &(name, action) in COMMANDS {
        #[cfg(debug_assertions)]
        if action == Action::DebugPanic {
            continue;
        }
        if let Some(entry) = entries.iter_mut().find(|e| e.action == action) {
            if entry.name.len() <= 2 && name.len() > 2 {
                let old = std::mem::replace(&mut entry.name, name);
                entry.aliases.push(old);
            } else {
                entry.aliases.push(name);
            }
        } else {
            entries.push(CommandEntry {
                name,
                aliases: Vec::new(),
                action,
            });
        }
    }
    entries
}

/// Parses a command line (without the leading `:`).
pub fn parse(line: &str) -> Result<Parsed, CommandError> {
    let line = line.trim();
    let (name, arg) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(n, a)| (n, a.trim()));
    // `:project new <name> --research`, `:project dir <path>` and `:project move [<repo>] <path>`:
    // the subcommand is part of the command's name.
    if name == "project" {
        for (sub, action) in [
            ("new", Action::NewProject),
            ("dir", Action::SetWorkingDir),
            ("move", Action::MoveRepo),
        ] {
            if let Some(rest) = arg.strip_prefix(sub)
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                return Ok(Parsed {
                    action,
                    arg: rest.trim().to_string(),
                });
            }
        }
    }
    if name == "effort" {
        for (sub, action) in [
            ("new", Action::EffortNew),
            ("rename", Action::EffortRename),
            ("goal", Action::EffortGoal),
            ("close", Action::EffortClose),
            ("reopen", Action::EffortReopen),
            ("move", Action::EffortMoveTask),
            ("focus", Action::EffortFocus),
            ("strip", Action::ToggleEffortStrip),
            ("chat", Action::StartEffortLead),
        ] {
            if let Some(rest) = arg.strip_prefix(sub)
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                return Ok(Parsed {
                    action,
                    arg: rest.trim().to_string(),
                });
            }
        }
    }
    if name.is_empty() {
        return Err(CommandError::Empty);
    }
    let lookup = if name == "project" && arg == "add" {
        "project add"
    } else {
        name
    };
    let action = COMMANDS
        .iter()
        .find(|(n, _)| *n == lookup)
        .map(|&(_, action)| action)
        .ok_or_else(|| CommandError::Unknown(name.to_owned()))?;
    Ok(Parsed {
        action,
        arg: arg.to_string(),
    })
}

/// Parsed arguments for `:round`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundArg {
    /// `:round <task> <brief>`
    Start {
        /// Target task id.
        task: TaskId,
        /// Research brief.
        brief: String,
    },
    /// `:round close`
    Close,
    /// `:round drop <task> [round]`
    Drop {
        /// Target task id.
        task: TaskId,
        /// Optional round number.
        round: Option<u32>,
    },
}

/// Parses `:round` arguments (`<task> <brief>`, `close`, or `drop <task> [round]`).
pub fn parse_round(arg: &str) -> Option<RoundArg> {
    if let Some(rest) = arg
        .strip_prefix("drop")
        .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
    {
        let mut words = rest.split_whitespace();
        let task = words
            .next()
            .and_then(|t| t.trim_start_matches('#').parse::<i64>().ok())?;
        let round = match words.next() {
            None => None,
            Some(s) => Some(s.parse::<u32>().ok()?),
        };
        return Some(RoundArg::Drop {
            task: TaskId(task),
            round,
        });
    }
    if arg == "close" {
        return Some(RoundArg::Close);
    }
    let (task, brief) = arg
        .split_once(char::is_whitespace)
        .map_or((arg, ""), |(t, b)| (t, b.trim()));
    let task = task.trim_start_matches('#').parse::<i64>().ok()?;
    if brief.is_empty() {
        return None;
    }
    Some(RoundArg::Start {
        task: TaskId(task),
        brief: brief.to_string(),
    })
}

/// Parses `:upgrade [--local]`; returns `Some(local)` or `None` for invalid arguments.
pub fn parse_upgrade(arg: &str) -> Option<bool> {
    match arg {
        "" => Some(false),
        "--local" => Some(true),
        _ => None,
    }
}

/// Splits `:spawn <name> [brief]` into `(name, brief)`.
pub fn parse_spawn(arg: &str) -> (&str, &str) {
    arg.split_once(char::is_whitespace)
        .map_or((arg, ""), |(n, b)| (n, b.trim()))
}

/// Parses `:research kind <decision|question>`. Returns `None` if `arg` is not a `kind`
/// subcommand, `Some(Some(kind))` if valid, or `Some(None)` on bad usage.
pub fn parse_research_kind(arg: &str) -> Option<Option<ResearchKind>> {
    if arg.split_whitespace().next() != Some("kind") {
        return None;
    }
    Some(arg.split_whitespace().nth(1).and_then(ResearchKind::parse))
}

/// What `:project dir` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectDir<'a> {
    /// Bare `:project dir`: say what the folder is.
    Show,
    /// `:project dir --clear`: back to Dovetail's internal folder.
    Clear,
    /// `:project dir <path>`, as typed: the core expands `~` and creates the folder.
    Set(&'a str),
}

/// Parses the argument of `:project dir`.
pub fn parse_project_dir(arg: &str) -> ProjectDir<'_> {
    match arg.trim() {
        "" => ProjectDir::Show,
        "--clear" => ProjectDir::Clear,
        path => ProjectDir::Set(path),
    }
}

/// What `:project move [<repo>] <path>` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMove<'a> {
    /// The repo, when the first word is one of `repos`.
    pub repo: Option<&'a str>,
    /// Where the repo is now, as typed.
    pub path: &'a str,
}

/// Parses the argument of `:project move`. The first word is the repo only when it is one of
/// `repos` (the open project's repo names) and a path follows, so a path with spaces still
/// works. `None` when no path is given.
pub fn parse_project_move<'a>(arg: &'a str, repos: &[&str]) -> Option<ProjectMove<'a>> {
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    if let Some((first, rest)) = arg.split_once(char::is_whitespace)
        && repos.contains(&first)
        && !rest.trim().is_empty()
    {
        return Some(ProjectMove {
            repo: Some(first),
            path: rest.trim(),
        });
    }
    Some(ProjectMove {
        repo: None,
        path: arg,
    })
}

/// Parses an effort kind word (`feature`, `fix`, `cleanup`, `research`, `experiment`).
pub fn parse_effort_kind(word: &str) -> Option<EffortKind> {
    match word.to_ascii_lowercase().as_str() {
        "feature" => Some(EffortKind::Feature),
        "fix" => Some(EffortKind::Fix),
        "cleanup" => Some(EffortKind::Cleanup),
        "research" => Some(EffortKind::Research),
        "experiment" => Some(EffortKind::Experiment),
        _ => None,
    }
}

/// Parses `:effort new <name> [--kind <kind>] [goal]`.
pub fn parse_effort_new(arg: &str) -> Result<NewEffort, &'static str> {
    let mut tokens = arg.split_whitespace();
    let mut name: Option<String> = None;
    let mut kind: Option<EffortKind> = None;
    let mut goal_words = Vec::new();
    while let Some(token) = tokens.next() {
        if token == "--kind" {
            let Some(val) = tokens.next() else {
                return Err(
                    "missing value for --kind (expected feature, fix, cleanup, research, or experiment)",
                );
            };
            kind = Some(parse_effort_kind(val).ok_or(
                "unknown effort kind (expected feature, fix, cleanup, research, or experiment)",
            )?);
        } else if let Some(val) = token.strip_prefix("--kind=") {
            kind = Some(parse_effort_kind(val).ok_or(
                "unknown effort kind (expected feature, fix, cleanup, research, or experiment)",
            )?);
        } else if name.is_none() {
            name = Some(token.to_string());
        } else {
            goal_words.push(token);
        }
    }
    let Some(name) = name else {
        return Err("usage: :effort new <name> [--kind <kind>] [goal]");
    };
    Ok(NewEffort {
        name,
        kind: kind.unwrap_or(EffortKind::Feature),
        question_or_goal: goal_words.join(" "),
    })
}

/// Parses `:project new <name> --research`; returns `Some(name)` when `--research` and a
/// non-empty name are present.
pub fn parse_new_research_project(arg: &str) -> Option<String> {
    let mut research = false;
    let mut words = Vec::new();
    for word in arg.split_whitespace() {
        if word == "--research" {
            research = true;
        } else {
            words.push(word);
        }
    }
    let name = words.join(" ");
    (research && !name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quit_and_its_aliases() {
        assert_eq!(parse("q").map(|p| p.action), Ok(Action::Quit));
        assert_eq!(parse(" quit ").map(|p| p.action), Ok(Action::Quit));
        assert_eq!(parse("q!").map(|p| p.action), Ok(Action::ForceQuit));
        assert!(parse("eod").is_err());
        assert_eq!(parse("handoff").map(|p| p.action), Ok(Action::Handoff));
        assert_eq!(parse("fresh").map(|p| p.action), Ok(Action::FreshSession));
    }

    #[test]
    fn upgrade_takes_local_as_its_argument() {
        let plain = parse("upgrade").unwrap();
        assert_eq!((plain.action, plain.arg.as_str()), (Action::Upgrade, ""));
        let local = parse("upgrade --local").unwrap();
        assert_eq!(
            (local.action, local.arg.as_str()),
            (Action::Upgrade, "--local")
        );
    }

    #[test]
    fn unknown_and_empty_commands_are_errors() {
        assert!(parse("frobnicate").is_err());
        assert!(parse("  ").is_err());
    }

    #[test]
    fn project_add_registers_the_open_folder() {
        assert_eq!(
            parse("project add").map(|p| p.action),
            Ok(Action::RegisterProject)
        );
        assert_eq!(
            parse("project").map(|p| p.action),
            Ok(Action::SwitchProject)
        );
    }

    #[test]
    fn project_new_takes_the_rest_as_its_argument() {
        let new = parse("project new Market sizing --research").unwrap();
        assert_eq!(
            (new.action, new.arg.as_str()),
            (Action::NewProject, "Market sizing --research")
        );
        assert_eq!(
            parse("project new").map(|p| p.action),
            Ok(Action::NewProject)
        );
        // A project switch named like the subcommand is not one.
        assert_eq!(
            parse("project directory").map(|p| p.action),
            Ok(Action::SwitchProject)
        );
        assert_eq!(
            parse("project newsletter").map(|p| p.action),
            Ok(Action::SwitchProject)
        );
    }

    #[test]
    fn project_dir_shows_sets_or_clears_the_folder() {
        let set = parse("project dir ~/Work/My notes").unwrap();
        assert_eq!(
            (set.action, set.arg.as_str()),
            (Action::SetWorkingDir, "~/Work/My notes")
        );
        assert_eq!(
            parse_project_dir(&set.arg),
            ProjectDir::Set("~/Work/My notes")
        );
        let bare = parse("project dir").unwrap();
        assert_eq!(bare.action, Action::SetWorkingDir);
        assert_eq!(parse_project_dir(&bare.arg), ProjectDir::Show);
        assert_eq!(parse_project_dir(" --clear "), ProjectDir::Clear);
    }

    #[test]
    fn project_move_takes_an_optional_repo_then_the_path() {
        let parsed = parse("project move web ~/Work/new web").unwrap();
        assert_eq!(parsed.action, Action::MoveRepo);
        assert_eq!(
            parse_project_move(&parsed.arg, &["api", "web"]),
            Some(ProjectMove {
                repo: Some("web"),
                path: "~/Work/new web"
            })
        );
        // A first word that is no repo is part of the path.
        assert_eq!(
            parse_project_move("~/My repo", &["api"]),
            Some(ProjectMove {
                repo: None,
                path: "~/My repo"
            })
        );
        // A repo name alone is a path.
        assert_eq!(
            parse_project_move("api", &["api"]),
            Some(ProjectMove {
                repo: None,
                path: "api"
            })
        );
        assert_eq!(parse_project_move("  ", &["api"]), None);
        let bare = parse("project move").unwrap();
        assert_eq!((bare.action, bare.arg.as_str()), (Action::MoveRepo, ""));
        assert_eq!(
            parse("project mover").map(|p| p.action),
            Ok(Action::SwitchProject)
        );
    }

    #[test]
    fn the_rest_of_the_line_is_the_argument() {
        assert_eq!(
            parse("q now please").map(|p| p.arg),
            Ok("now please".into())
        );
    }

    #[test]
    fn effort_subcommands_parse_their_arguments() {
        let new = parse("effort new auth --kind fix Fix login bug").unwrap();
        assert_eq!(new.action, Action::EffortNew);
        assert_eq!(
            parse_effort_new(&new.arg),
            Ok(NewEffort {
                name: "auth".into(),
                kind: EffortKind::Fix,
                question_or_goal: "Fix login bug".into(),
            })
        );
        assert_eq!(
            parse_effort_new("evals --kind=research Which key flow?"),
            Ok(NewEffort {
                name: "evals".into(),
                kind: EffortKind::Research,
                question_or_goal: "Which key flow?".into(),
            })
        );
        assert_eq!(
            parse_effort_new("plain-effort"),
            Ok(NewEffort {
                name: "plain-effort".into(),
                kind: EffortKind::Feature,
                question_or_goal: String::new(),
            })
        );
        assert!(parse_effort_new("").is_err());
        assert!(parse_effort_new("auth --kind bogus").is_err());
        assert_eq!(
            parse("effort rename new-name"),
            Ok(Parsed {
                action: Action::EffortRename,
                arg: "new-name".into(),
            })
        );
        assert_eq!(
            parse("effort goal Ship v2"),
            Ok(Parsed {
                action: Action::EffortGoal,
                arg: "Ship v2".into(),
            })
        );
        assert_eq!(
            parse("effort close").map(|p| p.action),
            Ok(Action::EffortClose)
        );
        assert_eq!(
            parse("effort reopen").map(|p| p.action),
            Ok(Action::EffortReopen)
        );
        assert_eq!(
            parse("effort move").map(|p| p.action),
            Ok(Action::EffortMoveTask)
        );
        assert_eq!(
            parse("effort focus auth"),
            Ok(Parsed {
                action: Action::EffortFocus,
                arg: "auth".into(),
            })
        );
        assert_eq!(
            parse("effort strip").map(|p| p.action),
            Ok(Action::ToggleEffortStrip)
        );
    }
}
