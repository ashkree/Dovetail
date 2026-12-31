//! `dovetail usage [--days <n>] [--by role|agent|model] [--features]`: what used up the Claude
//! and Gemini limits on this computer, and what went wrong (`docs/plan/logging-and-usage.md`).
//!
//! It only reads `usage.db`, so it works while Dovetail runs. The text is for a phone or a narrow
//! terminal: plain words, no colour, lines of at most [`WIDTH`] columns.

use std::fmt::Write as _;
use std::io::{self, Write as _};

use anyhow::{Result, bail};
use dovetail_api::agents::{
    agent::{AgentId, AgentKind, HOME_AGENT},
    model::DriverKind,
};
use dovetail_core::settings::paths::Paths;
use dovetail_core::storage::{
    DbError, FeatureSource, FeatureUse, GroupBy, KEEP_PROBLEMS_DAYS, LimitSeen, Period,
    ProblemKind, ProblemSeen, Share, UsageReport, UsedBy, read_features, read_usage,
};
use jiff::Zoned;

/// The widest line.
const WIDTH: usize = 60;
/// The widest project name in a list.
const PROJECT_WIDTH: usize = 16;
/// How many shares of one account are listed; the rest are added up.
const MAX_SHARES: usize = 12;
/// How many problems of one kind are listed; the rest are counted.
const MAX_PROBLEMS: usize = 3;
/// A limit saved longer ago than this is shown with its time.
const OLD_LIMIT_MS: i64 = 60 * 60 * 1_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;
/// The account name of a login without a profile.
const DEFAULT_ACCOUNT: &str = "default";

const NOTHING_YET: &str = "Nothing recorded yet. Use Dovetail for a bit, then try again.\n";

#[derive(Debug, clap::Args)]
pub struct Args {
    /// How many days to look back, today included.
    #[arg(long, value_name = "N", default_value_t = 7, value_parser = clap::value_parser!(u32).range(1..=3650))]
    days: u32,
    /// What to group by.
    #[arg(long, value_enum, default_value_t = By::Role)]
    by: By,
    /// Show how often each command and tool was used instead.
    #[arg(long, conflicts_with = "by")]
    features: bool,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum By {
    /// Coordinator, workers, side chats and so on.
    Role,
    /// Each agent by name.
    Agent,
    /// Each model.
    Model,
}

/// Prints the report.
pub fn run(args: &Args) -> Result<()> {
    let text = match report(&Paths::from_env(), args, &Zoned::now()) {
        Ok(text) => text,
        Err(DbError::SchemaTooNew { .. }) => bail!(
            "the usage file was written by a newer Dovetail.\nInstall that version here too: dovetail upgrade"
        ),
        Err(DbError::SchemaTooOld { .. }) => bail!(
            "the usage file is from an older Dovetail.\nOpen Dovetail once to update it, then try again."
        ),
        Err(e) => bail!("the usage file could not be read.\n{e}"),
    };
    Ok(io::stdout().lock().write_all(text.as_bytes())?)
}

/// The whole output, as of `now` and in its time zone.
fn report(paths: &Paths, args: &Args, now: &Zoned) -> Result<String, DbError> {
    let period = Period::last_days(args.days, now);
    let title = match args.days {
        1 => "Today, this computer\n".to_owned(),
        n => format!("Last {n} days, this computer\n"),
    };
    if args.features {
        let features = read_features(paths, &period)?;
        return Ok(features.map_or_else(
            || NOTHING_YET.to_owned(),
            |features| title + &features_text(&features),
        ));
    }
    let by = match args.by {
        By::Role => GroupBy::Role,
        By::Agent => GroupBy::Agent,
        By::Model => GroupBy::Model,
    };
    let Some(report) = read_usage(paths, &period, by)? else {
        return Ok(NOTHING_YET.to_owned());
    };
    let Some(since) = report.recording_since_ms else {
        return Ok(NOTHING_YET.to_owned());
    };
    let mut out = title;
    if since > period.since_ms {
        let _ = writeln!(out, "Recording since {}", when(since, now));
    }
    out += &usage_text(&report, &period, now);
    out += &problems_text(&report.problems, args.days, now);
    Ok(out)
}

/// A section for each account that was used or whose limits were seen, then what the shares are.
fn usage_text(report: &UsageReport, period: &Period, now: &Zoned) -> String {
    let now_ms = now.timestamp().as_millisecond();
    // A window that was over before the period says nothing about it.
    let limits: Vec<&LimitSeen> = report
        .limits
        .iter()
        .filter(|l| l.at_ms >= period.since_ms || l.resets_at_ms.is_some_and(|at| at > now_ms))
        .collect();
    let mut out = String::new();
    for driver in DriverKind::ALL {
        let mut accounts: Vec<&str> = report
            .shares
            .iter()
            .filter(|s| s.driver == driver)
            .map(|s| s.account.as_str())
            .chain(
                limits
                    .iter()
                    .filter(|l| l.driver == driver)
                    .map(|l| l.account.as_str()),
            )
            .collect();
        accounts.sort_unstable();
        accounts.dedup();
        let named = accounts.iter().any(|a| *a != DEFAULT_ACCOUNT);
        for account in accounts {
            let name = driver_name(driver);
            let _ = match (named, account) {
                (false, _) => writeln!(out, "\n{name}"),
                (true, DEFAULT_ACCOUNT) => writeln!(out, "\n{name}, default account"),
                (true, account) => writeln!(out, "\n{name}, account {account}"),
            };
            out += &limits_text(
                limits
                    .iter()
                    .copied()
                    .filter(|l| l.driver == driver && l.account == account),
                now,
            );
            let shares: Vec<_> = report
                .shares
                .iter()
                .filter(|s| s.driver == driver && s.account == account)
                .collect();
            if shares.is_empty() {
                out += "  Not used through Dovetail in this time.\n";
            }
            out += &shares_text(shares);
        }
    }
    if out.is_empty() {
        out += "\nNothing used in this time.\n";
    } else if !report.shares.is_empty() {
        out += "\nThe shares are of what Dovetail used. It cannot see use\n\
                outside Dovetail, which counts towards the limits too.\n\
                Claude's go by estimated cost, Gemini's by tokens.\n";
    }
    out
}

fn limits_text<'a>(limits: impl Iterator<Item = &'a LimitSeen>, now: &Zoned) -> String {
    let now_ms = now.timestamp().as_millisecond();
    let mut limits: Vec<(String, &LimitSeen)> = limits.map(|l| (limit_name(&l.name), l)).collect();
    // The account's own limits before those of one model.
    limits.sort_by_key(|(name, _)| (name.contains(','), name.clone()));
    // A longer name than Claude's longest does not move the others.
    let names = limits.iter().map(|(n, _)| n.chars().count());
    let width = names.filter(|n| *n <= 13).max().unwrap_or(0);
    let mut out = String::new();
    for (name, limit) in limits {
        let used = limit.used_percent;
        let over = limit.resets_at_ms.is_some_and(|at| at <= now_ms);
        // An unused limit's reset moves on with the clock.
        let resets = limit.resets_at_ms.filter(|_| used > 0);
        let mut parts = match (over, resets) {
            (true, _) => vec!["has reset;".to_owned(), format!("was {used}% used")],
            (false, Some(at)) => vec![
                format!("{used}% used,"),
                format!("resets {}", when(at, now)),
            ],
            (false, None) => vec![format!("{used}% used")],
        };
        if over || now_ms - limit.at_ms > OLD_LIMIT_MS {
            parts.push(format!("(seen {})", when(limit.at_ms, now)));
        }
        let mut line = format!("  {name:<width$}  ");
        for part in parts {
            if line.chars().count() + 1 + part.chars().count() > WIDTH {
                let _ = writeln!(out, "{line}");
                line = " ".repeat(width + 4);
            }
            line.push(' ');
            line += &part;
        }
        let _ = writeln!(out, "{line}");
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// `5-hour`, `Weekly Opus`; a pool of Gemini's other than the usual one after it: `Weekly, Argon`.
fn limit_name(saved: &str) -> String {
    match saved.split_once(": ") {
        None => saved.to_owned(),
        Some(("Gemini Models", window)) => window.to_owned(),
        Some((pool, window)) => format!("{window}, {pool}"),
    }
}

/// One line for each share, the biggest first.
fn shares_text(mut shares: Vec<&Share>) -> String {
    let by_cost = shares.iter().any(|s| s.cost_usd > 0.0);
    let weight = |s: &Share| {
        if by_cost { s.cost_usd } else { s.tokens as f64 }
    };
    let total: f64 = shares.iter().map(|s| weight(s)).sum();
    shares.sort_by(|a, b| {
        weight(b)
            .total_cmp(&weight(a))
            .then(b.tokens.cmp(&a.tokens))
    });
    let line = |weight: f64, tokens: i64| {
        let percent = if total > 0.0 {
            weight / total * 100.0
        } else {
            0.0
        };
        let percent = if percent > 0.0 && percent < 0.5 {
            "<1%".to_owned()
        } else {
            format!("{percent:.0}%")
        };
        format!("  {percent:>4}  {:>6} tokens   ", short_count(tokens))
    };
    // One left over takes the line that would count it.
    let shown = if shares.len() > MAX_SHARES + 1 {
        MAX_SHARES
    } else {
        shares.len()
    };
    let (listed, rest) = shares.split_at(shown);
    let projects = project_width(listed.iter().map(|s| s.project.as_str()));
    let mut out = String::new();
    for share in listed {
        let who = match &share.by {
            UsedBy::Role(kind) => role_name(*kind).to_owned(),
            UsedBy::Agent(id) => agent_name(id),
            UsedBy::Model(name) => model_name(name),
        };
        let start = line(weight(share), share.tokens) + &project_column(&share.project, projects);
        out += &with_name(&start, &who);
    }
    if !rest.is_empty() {
        let weight = rest.iter().map(|s| weight(s)).sum();
        let tokens = rest.iter().map(|s| s.tokens).sum();
        let _ = writeln!(out, "{}{} others", line(weight, tokens), rest.len());
    }
    out
}

/// The problems by kind, the kind that happened last first.
fn problems_text(problems: &[ProblemSeen], days: u32, now: &Zoned) -> String {
    let mut out = match problems.len() {
        0 => "\nNo problems\n".to_owned(),
        n => format!("\nProblems ({n})\n"),
    };
    if days > KEEP_PROBLEMS_DAYS {
        let _ = writeln!(out, "Only the last {KEEP_PROBLEMS_DAYS} days are kept.");
    }
    let projects = project_width(problems.iter().map(|p| p.project.as_str()));
    let times = problems.iter().map(|p| when(p.at_ms, now).len()).max();
    let mut kinds: Vec<ProblemKind> = Vec::new();
    for p in problems {
        if !kinds.contains(&p.kind) {
            kinds.push(p.kind);
        }
    }
    for kind in kinds {
        let of_kind: Vec<_> = problems.iter().filter(|p| p.kind == kind).collect();
        let _ = writeln!(out, "  {} ({})", problem_name(kind), of_kind.len());
        let shown = if of_kind.len() > MAX_PROBLEMS + 1 {
            MAX_PROBLEMS
        } else {
            of_kind.len()
        };
        let (listed, rest) = of_kind.split_at(shown);
        for p in listed {
            let start = format!(
                "    {:<width$}   {}",
                when(p.at_ms, now),
                project_column(&p.project, projects),
                width = times.unwrap_or(0)
            );
            let who = p.agent.as_ref().map(agent_name).unwrap_or_default();
            out += &with_name(&start, &who);
        }
        if !rest.is_empty() {
            let _ = writeln!(out, "    and {} earlier", rest.len());
        }
    }
    out
}

fn features_text(features: &[FeatureUse]) -> String {
    let mut out = String::new();
    for (source, heading) in [
        (FeatureSource::Command, "What you used"),
        (FeatureSource::Tool, "What the agents used"),
    ] {
        let _ = writeln!(out, "\n{heading}");
        let mut any = false;
        for f in features.iter().filter(|f| f.source == source) {
            any = true;
            let _ = writeln!(out, "  {:>6}   {}", f.count, feature_name(&f.name));
        }
        if !any {
            out += "  nothing in this time\n";
        }
    }
    out
}

fn project_width<'a>(projects: impl Iterator<Item = &'a str>) -> usize {
    let widest = projects.map(|p| project_name(p).chars().count()).max();
    widest.unwrap_or(0).min(PROJECT_WIDTH)
}

fn project_column(project: &str, width: usize) -> String {
    format!("{:<width$}   ", cut(project_name(project), width))
}

fn project_name(id: &str) -> &str {
    if id == HOME_AGENT { "Home" } else { id }
}

/// The line `start` with `name` after it, cut to [`WIDTH`].
fn with_name(start: &str, name: &str) -> String {
    let left = WIDTH.saturating_sub(start.chars().count());
    format!("{}\n", format!("{start}{}", cut(name, left)).trim_end())
}

fn cut(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// `14:02` today, `Tue 14:02` within a week either way, else `18 Dec 14:02`.
fn when(ms: i64, now: &Zoned) -> String {
    let Ok(at) = jiff::Timestamp::from_millisecond(ms) else {
        return "?".to_owned();
    };
    let at = at.to_zoned(now.time_zone().clone());
    let format = if at.date() == now.date() {
        "%H:%M"
    } else if (at.timestamp().as_millisecond() - now.timestamp().as_millisecond()).abs()
        < 6 * DAY_MS
    {
        "%a %H:%M"
    } else {
        "%-d %b %H:%M"
    };
    at.strftime(format).to_string()
}

/// `950`, `12K`, `4.1M`.
fn short_count(n: i64) -> String {
    match n {
        ..1_000 => n.to_string(),
        1_000..999_500 => format!("{:.0}K", n as f64 / 1e3),
        999_500..999_950_000 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

fn driver_name(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Claude => "Claude",
        DriverKind::Agy => "Gemini",
    }
}

fn role_name(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Coordinator => "coordinator",
        AgentKind::EffortLead => "effort leads",
        AgentKind::Slice => "workers",
        AgentKind::Area => "areas",
        AgentKind::Reviewer => "reviewers",
        AgentKind::SideChat => "side chats",
        AgentKind::Ideate => "ideas",
        AgentKind::Ask => "questions on reports",
        AgentKind::Tangent => "tangents",
        AgentKind::Home => "assistant",
        AgentKind::Subagent { .. } => "helpers",
    }
}

/// An agent's name without the prefix its id has.
fn agent_name(id: &AgentId) -> String {
    let id = id.0.as_str();
    if id == HOME_AGENT {
        return role_name(AgentKind::Home).to_owned();
    }
    if let Some(name) = id.strip_prefix("slice-") {
        return name.to_owned();
    }
    for (prefix, what) in [("ask-", "question, task"), ("tangent-", "tangent")] {
        if let Some(n) = id.strip_prefix(prefix)
            && n.parse::<u64>().is_ok()
        {
            return format!("{what} {n}");
        }
    }
    id.to_owned()
}

/// `claude-opus-5-5` as `Opus 5.5`, `gemini-3.8-flash` as `Gemini 3.8 Flash`.
fn model_name(id: &str) -> String {
    let (id, long) = match id.strip_suffix("[1m]") {
        Some(id) => (id, " (1M)"),
        None => (id, ""),
    };
    let mut name = String::new();
    let mut after_number = false;
    for part in id.strip_prefix("claude-").unwrap_or(id).split('-') {
        let number = part.starts_with(|c: char| c.is_ascii_digit());
        // A release date.
        if number && part.len() == 8 {
            continue;
        }
        if !name.is_empty() {
            name.push(if number && after_number { '.' } else { ' ' });
        }
        let mut letters = part.chars();
        name.extend(letters.next().map(|c| c.to_ascii_uppercase()));
        name.push_str(letters.as_str());
        after_number = number;
    }
    name + long
}

fn problem_name(kind: ProblemKind) -> &'static str {
    match kind {
        ProblemKind::Crashed => "Stopped unexpectedly",
        ProblemKind::OutOfMemory => "Ran out of memory",
        ProblemKind::FailedToStart => "Could not start",
        ProblemKind::TurnFailed => "A turn failed",
        ProblemKind::LimitReached => "Hit the Claude limit",
        ProblemKind::ToolRefused => "Tool use not allowed",
        ProblemKind::UpgradeFailed => "Upgrading Dovetail failed",
    }
}

/// A command's or tool's name in words: `task.create` and `tasks_create` as `task: create`.
fn feature_name(saved: &str) -> String {
    let words = saved.replace("slice", "worker").replace('_', " ");
    let words = words.strip_prefix("core ").unwrap_or(&words);
    let Some((group, action)) = words.split_once(['.', ' ']) else {
        return words.to_owned();
    };
    if saved.starts_with("core_") {
        return words.to_owned();
    }
    let group = match group {
        "tasks" => "task",
        "efforts" => "effort",
        group => group,
    };
    format!("{group}: {action}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_core::storage::Db;

    #[test]
    fn a_week_of_two_projects_on_claude_and_gemini() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            data: dir.path().join("data"),
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            runtime: dir.path().join("run"),
        };
        Db::open(&paths, None).unwrap().open_usage().wait().unwrap();
        let now: Zoned = "2026-12-23T15:30[UTC]".parse().unwrap();
        let conn = rusqlite::Connection::open(paths.usage_db()).unwrap();
        // Days and hours before (or, for a reset, after) now.
        let at = |days: i64, hours: i64| {
            now.timestamp().as_millisecond() + (days * 24 + hours) * 3_600_000
        };
        for (at_ms, project, role, driver, tokens, cost) in [
            (
                at(-9, 0),
                "quire",
                "slice",
                "claude",
                90_000_000,
                Some(90.0),
            ),
            (
                at(-5, 0),
                "dovetail",
                "coordinator",
                "claude",
                4_100_000,
                Some(4.0),
            ),
            (
                at(-2, 0),
                "dovetail",
                "coordinator",
                "claude",
                100_000,
                Some(1.8),
            ),
            // More tokens than the coordinator, but cheaper ones.
            (
                at(-2, 0),
                "dovetail",
                "slice",
                "claude",
                6_000_000,
                Some(2.8),
            ),
            (at(-1, 0), "quire", "slice", "claude", 950_000, Some(1.4)),
            (at(-1, 0), "dovetail", "slice", "agy", 6_200_000, None),
            (at(0, -3), "home", "home", "agy", 700_000, None),
        ] {
            conn.execute(
                "INSERT INTO turns (at_ms, project, agent, role, driver, model, account, \
                 input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, cost_usd, \
                 ended) VALUES (?1, ?2, 'a', ?3, ?4, 'm', 'default', 1000, 0, ?5 - 1000, 0, ?6, 'ok')",
                (at_ms, project, role, driver, tokens, cost),
            )
            .unwrap();
        }
        for (at_ms, driver, name, percent, resets) in [
            (at(-1, 0), "claude", "5-hour", 88, at(-1, 4)),
            (at(-1, 0), "claude", "Weekly", 40, at(3, 0)),
            (at(0, -4), "claude", "Weekly", 63, at(3, 0)),
            (at(0, 0), "agy", "Gemini Models: 5-hour", 12, at(0, 2)),
            (at(0, 0), "agy", "Gemini Models: Weekly", 30, at(6, 0)),
        ] {
            conn.execute(
                "INSERT INTO limits (at_ms, driver, account, name, used_percent, resets_at_ms) \
                 VALUES (?1, ?2, 'default', ?3, ?4, ?5)",
                (at_ms, driver, name, percent, resets),
            )
            .unwrap();
        }

        let args = Args {
            days: 7,
            by: By::Role,
            features: false,
        };
        let expected = "\
Last 7 days, this computer

Claude
  5-hour   has reset; was 88% used (seen Tue 15:30)
  Weekly   63% used, resets Sat 15:30 (seen 11:30)

   58%    4.2M tokens   dovetail   coordinator
   28%    6.0M tokens   dovetail   workers
   14%    950K tokens   quire      workers

Gemini
  5-hour   12% used, resets 17:30
  Weekly   30% used, resets 29 Dec 15:30

   90%    6.2M tokens   dovetail   workers
   10%    700K tokens   Home       assistant

The shares are of what Dovetail used. It cannot see use
outside Dovetail, which counts towards the limits too.
Claude's go by estimated cost, Gemini's by tokens.

No problems
";
        assert_eq!(report(&paths, &args, &now).unwrap(), expected);
    }
}
