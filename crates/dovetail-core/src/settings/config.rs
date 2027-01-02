//! Global settings from `~/.config/dovetail/config.toml` (plan B10).
//!
//! ```toml
//! reading_width = 120        # columns of the conversation reading column
//! claude = "/usr/bin/claude" # default: `claude` on PATH
//! default_model = "opus"     # default: whatever Claude Code picks
//! side_chat_model = "sonnet" # model of side chats (ADR 0011); default: sonnet
//! extra_models = ["claude-sonnet-5"] # offered by the model selector after the built-in ones
//! max_efforts = 4            # soft limit on running efforts; shows, never blocks (design v2)
//! to_try_limit = 5           # builds waiting to be tried before a new one's go asks "anyway?"
//! max_builds = 2             # builds worked on at once; this and the next three follow the
//!                            # machine's memory when left out (1 under 24 GB)
//! max_areas_on = 3           # areas and helpers with a job under way at once (2 under 24 GB)
//! code_copies = 2            # code copies in use at once in a project (1 under 24 GB)
//! [memory]
//! total_gb = 20              # everything Dovetail runs, together (9 under 24 GB); Linux only
//! coordinator_gb = 4         # memory cap for the coordinator session
//! slice_gb = 3               # memory cap for each worker's session
//! heavy_gb = 12              # memory cap for a heavy check (8 under 24 GB); Linux only
//! default_profile = "maveron" # profile of projects (and Home) with none of their own; must be
//!                            # listed under [profiles]; default: the default Claude home
//! [profiles]                 # Claude Code accounts, by name (ADR 0009, `profile`)
//! walid = "~/.claude"
//! maveron = "~/.local/share/dovetail/profiles/maveron"
//! [suites]                   # tool suites per role (ADR 0016); a role left out keeps its default
//! coordinator = ["core", "tasks", "project", "coordination", "research", "canvas", "design"]
//! slice = ["core", "coordination", "design"]
//! side_chat = ["core"]       # ignored: side chats and Ask always get the core suite
//! default_mcps = ["context7"] # portable MCP servers enabled by default (task #41)
//! default_skills = ["code-review"] # shared skills from <config>/skills/ enabled by default
//! [mcp.context7]             # reusable MCP server definitions (stdio, http, or sse)
//! command = "npx"
//! args = ["-y", "@upstash/context7-mcp"]
//! ```
//!
//! Every field is optional.
//!
//! The file is read again whenever it changes (task #59, `settings::live`); agents propose
//! changes with `config_propose`, written through `settings::edit` once the user approves.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dovetail_api::agents::model::{DriverKind, ReasoningEffort};
use dovetail_tools::{Role, Suite};
use serde::Deserialize;

use crate::paths::Paths;

/// The settings an agent could use to run its own code, pick the account that is billed or
/// widen what sessions may do: `claude`, `[mcp.*]`, `[profiles]`, `default_profile`,
/// `home.driver`, `home.profile`, `default_mcps`, `default_skills` and `[suites]`. A hand edit of
/// the file that changes one waits for the user's `y` before it applies live (task #59); the
/// rest applies at once. Keep in step with [`Config::with_sensitive_from`].
pub const SENSITIVE_SETTINGS: &[&str] = &[
    "claude",
    "mcp",
    "profiles",
    "default_profile",
    "home.driver",
    "home.profile",
    "default_mcps",
    "default_skills",
    "suites",
];

/// Dovetail's global settings, with defaults for anything left out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Width of the reading column, in terminal columns.
    pub reading_width: u16,
    /// Path of the `claude` binary; `None` means find `claude` on `PATH`.
    pub claude: Option<PathBuf>,
    /// Model passed to new sessions; `None` leaves the choice to Claude Code.
    pub default_model: Option<String>,
    /// Model passed to side chats, faster than the coordinator's (ADR 0011).
    pub side_chat_model: Option<String>,
    /// Models the model selector offers after [`dovetail_api::agents::model::BUILTIN_MODELS`] (task #39):
    /// Claude Code aliases or full model names.
    pub extra_models: Vec<String>,
    /// Was the most slices at once. Read only to say that it does nothing any more.
    pub max_slices: Option<toml::Value>,
    /// The soft limit on running efforts (efforts with an open slice): the bottom bar warns
    /// above it and nothing is blocked (design v2 "Running efforts").
    pub max_efforts: u32,
    /// How many builds may wait to be tried before the go for a new one warns; nothing is
    /// blocked (ADR 0040).
    pub to_try_limit: u32,
    /// Most builds worked on at once. `None`, here and in the next two: what fits the machine
    /// ([`Config::limits`]).
    #[serde(deserialize_with = "at_least_one")]
    pub max_builds: Option<u32>,
    /// Most areas and helpers that are on at once.
    #[serde(deserialize_with = "at_least_one")]
    pub max_areas_on: Option<u32>,
    /// Most code copies in use at once in a project.
    #[serde(deserialize_with = "at_least_one")]
    pub code_copies: Option<u32>,
    /// Memory caps.
    pub memory: MemoryCaps,
    /// Claude Code config directories by profile name; a project picks one in its recipe.
    pub profiles: BTreeMap<String, String>,
    /// The profile projects without one in their recipe use; `None` is the default Claude home.
    pub default_profile: Option<String>,
    /// The tool suites each role gets.
    pub suites: RoleSuites,
    /// Portable MCP servers (from `[mcp.<name>]`) enabled by default for every project (task #41).
    pub default_mcps: Vec<String>,
    /// Shared skills (from `<config>/skills/<name>`) enabled by default for every project (task #41);
    /// shipped ones still go only to their roles ([`super::builtin_skills`]).
    pub default_skills: Vec<String>,
    /// Reusable MCP server definitions (`[mcp.<name>]`, task #41).
    pub mcp: BTreeMap<String, crate::portable::McpServerConfig>,
    /// Settings for the Home greeter session (`[home]`, task #47).
    pub home: HomeConfig,
}

/// The `[home]` table: driver, model, reasoning effort and profile for the Home greeter session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HomeConfig {
    /// Driver the Home session runs on (`claude` or `agy`); `None` uses the default driver.
    pub driver: Option<DriverKind>,
    /// Model passed to the Home session; `None` falls back to [`Config::default_model`].
    pub model: Option<String>,
    /// Reasoning effort for the Home session; `None` leaves the choice to the driver.
    pub effort: Option<ReasoningEffort>,
    /// Profile name from `[profiles]` for the Home session; `None` uses the default Claude home.
    pub profile: Option<String>,
}

/// The `[suites]` table: the tool suites each role gets (ADR 0016). `--allowedTools`, the
/// bridge's tool list and the core's check on each call all follow it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct RoleSuites {
    /// The coordinator's suites.
    pub coordinator: Vec<Suite>,
    /// Each slice's suites.
    pub slice: Vec<Suite>,
    /// Each side chat's suites. Read, then ignored: a side chat gets the core suite whatever
    /// this says ([`RoleSuites::side_chat_override`]).
    pub side_chat: Vec<Suite>,
}

impl Default for RoleSuites {
    fn default() -> Self {
        Self {
            coordinator: Role::Coordinator.default_suites().to_vec(),
            slice: Role::Slice.default_suites().to_vec(),
            side_chat: Role::SideChat.default_suites().to_vec(),
        }
    }
}

impl RoleSuites {
    /// The suites of a session with `role`.
    pub fn for_role(&self, role: Role) -> &[Suite] {
        match role {
            Role::Coordinator => &self.coordinator,
            Role::Slice => &self.slice,
            // Side chats, Ask and Home keep their defaults whatever `[suites]` says (ADR 0011,
            // 0018, task #48). So do areas and reviewers: without Coordination no stage ends.
            Role::SideChat
            | Role::Ask
            | Role::Home
            | Role::Area
            | Role::Reviewer
            | Role::Ideate => role.default_suites(),
        }
    }

    /// The `side_chat` list when `config.toml` gave one other than the default: it is ignored,
    /// and the app warns.
    pub fn side_chat_override(&self) -> Option<&[Suite]> {
        (self.side_chat != Role::SideChat.default_suites()).then_some(&self.side_chat)
    }
}

/// The `[memory]` table: caps for sessions, in gigabytes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct MemoryCaps {
    /// Cap for the coordinator session, at least 1.
    #[serde(deserialize_with = "at_least_one_gb")]
    pub coordinator_gb: u32,
    /// Cap for each slice session, at least 1.
    #[serde(deserialize_with = "at_least_one_gb")]
    pub slice_gb: u32,
    /// Cap for everything Dovetail runs together, on Linux; `None`: what fits the machine.
    #[serde(deserialize_with = "at_least_one")]
    pub total_gb: Option<u32>,
    /// Cap for a heavy check, on Linux; `None`: what fits the machine.
    #[serde(deserialize_with = "at_least_one")]
    pub heavy_gb: Option<u32>,
}

/// How much runs at once on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Builds worked on.
    pub builds: usize,
    /// Areas and helpers with a job under way.
    pub areas_on: usize,
    /// Code copies in use in a project.
    pub copies: usize,
    /// Memory of everything together, in gigabytes.
    pub total_gb: u32,
    /// Memory of one heavy check, in gigabytes.
    pub heavy_gb: u32,
}

/// A machine with less memory than this gets the smaller limits.
const SMALL_MACHINE_GB: u64 = 24;

impl Limits {
    /// What fits a machine with `gb` of memory (`docs/research/checks-and-limits.md`). One whose
    /// memory cannot be read counts as small.
    fn of_machine(gb: Option<u64>) -> Self {
        if gb.is_some_and(|gb| gb >= SMALL_MACHINE_GB) {
            Self {
                builds: 2,
                areas_on: 3,
                copies: 2,
                total_gb: 20,
                heavy_gb: 12,
            }
        } else {
            Self {
                builds: 1,
                areas_on: 2,
                copies: 1,
                total_gb: 9,
                heavy_gb: 8,
            }
        }
    }
}

/// A limit of 0 would let nothing run.
fn at_least_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    match Option::<u32>::deserialize(d)? {
        Some(0) => Err(serde::de::Error::custom(
            "this limit is at least 1; remove the key for what fits the machine",
        )),
        n => Ok(n),
    }
}

/// A memory cap of 0 GB would kill every session at once, so it is not a config.
fn at_least_one_gb<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let gb = u32::deserialize(d)?;
    if gb == 0 {
        return Err(serde::de::Error::custom(
            "a memory cap is at least 1 (GB); remove the key for the default",
        ));
    }
    Ok(gb)
}

impl Default for Config {
    fn default() -> Self {
        Self {
            reading_width: 120,
            claude: None,
            default_model: None,
            side_chat_model: Some("sonnet".into()),
            extra_models: Vec::new(),
            max_slices: None,
            max_efforts: 4,
            to_try_limit: 5,
            max_builds: None,
            max_areas_on: None,
            code_copies: None,
            memory: MemoryCaps::default(),
            profiles: BTreeMap::new(),
            default_profile: None,
            suites: RoleSuites::default(),
            default_mcps: Vec::new(),
            default_skills: Vec::new(),
            mcp: BTreeMap::new(),
            home: HomeConfig::default(),
        }
    }
}

impl Config {
    /// How much may run at once: what the file says, and what fits the machine for the rest.
    pub fn limits(&self) -> Limits {
        self.limits_on(dovetail_platform::proc::total_memory_gb())
    }

    fn limits_on(&self, machine_gb: Option<u64>) -> Limits {
        let fits = Limits::of_machine(machine_gb);
        let set = |n: Option<u32>, fits: usize| n.map_or(fits, |n| n as usize);
        Limits {
            builds: set(self.max_builds, fits.builds),
            areas_on: set(self.max_areas_on, fits.areas_on),
            copies: set(self.code_copies, fits.copies),
            total_gb: self.memory.total_gb.unwrap_or(fits.total_gb),
            heavy_gb: self.memory.heavy_gb.unwrap_or(fits.heavy_gb),
        }
    }

    /// This config with every sensitive setting taken from `other` ([`SENSITIVE_SETTINGS`]).
    #[must_use]
    pub fn with_sensitive_from(mut self, other: &Config) -> Config {
        self.claude = other.claude.clone();
        self.profiles = other.profiles.clone();
        self.default_profile = other.default_profile.clone();
        self.suites = other.suites.clone();
        self.default_mcps = other.default_mcps.clone();
        self.default_skills = other.default_skills.clone();
        self.mcp = other.mcp.clone();
        self.home.driver = other.home.driver;
        self.home.profile = other.home.profile.clone();
        self
    }

    /// Whether any sensitive setting differs between the two.
    pub fn sensitive_differs(&self, other: &Config) -> bool {
        self.clone().with_sensitive_from(other) != *self
    }

    /// The model the Home greeter session uses: `[home].model`, falling back to `default_model`.
    pub fn home_model(&self) -> Option<&str> {
        self.home.model.as_deref().or(self.default_model.as_deref())
    }
    /// The models the selector offers, in order: the built-in aliases, then `extra_models`
    /// without repeats.
    pub fn model_names(&self) -> Vec<String> {
        let mut names: Vec<String> = dovetail_api::agents::model::BUILTIN_MODELS
            .iter()
            .map(|m| (*m).to_owned())
            .collect();
        for extra in &self.extra_models {
            let extra = extra.trim();
            if !extra.is_empty() && !names.iter().any(|n| n == extra) {
                names.push(extra.to_owned());
            }
        }
        names
    }
}

impl Default for MemoryCaps {
    fn default() -> Self {
        Self {
            coordinator_gb: 4,
            slice_gb: 3,
            total_gb: None,
            heavy_gb: None,
        }
    }
}

/// Errors reading `config.toml`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file exists but could not be read.
    #[error("reading {path}: {source}")]
    Io {
        /// The config file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The file is not valid config.
    #[error("parsing {path}: {source}")]
    Parse {
        /// The config file.
        path: PathBuf,
        /// The cause.
        source: toml::de::Error,
    },
}

impl Config {
    /// Parses config text.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Reads `config.toml` under the config directory; a missing file gives the defaults.
    pub fn load(paths: &Paths) -> Result<Self, ConfigError> {
        Self::load_from(&paths.config.join("config.toml"))
    }

    /// The Claude home for a project whose recipe picks `profile` (`None`: the default home).
    pub fn claude_home(
        &self,
        profile: Option<&str>,
    ) -> Result<crate::profile::ClaudeHome, crate::profile::ProfileError> {
        use crate::profile::ProfileError;
        match (profile, self.default_profile.as_deref()) {
            (None, Some(name)) => {
                crate::profile::resolve(&self.profiles, Some(name)).map_err(|e| match e {
                    ProfileError::Unknown(n) => ProfileError::UnknownDefault(n),
                    other => other,
                })
            }
            _ => crate::profile::resolve(&self.profiles, profile),
        }
    }

    /// Reads a config file; a missing file gives the defaults.
    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|source| ConfigError::Parse {
                path: path.to_owned(),
                source,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Io {
                path: path.to_owned(),
                source,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_much_runs_follows_the_machine_until_it_is_set() {
        let config = Config::parse("").unwrap();
        let small = config.limits_on(Some(16));
        assert_eq!((small.builds, small.areas_on, small.copies), (1, 2, 1));
        assert_eq!(
            (small.heavy_gb, Limits::of_machine(Some(32)).heavy_gb),
            (8, 12)
        );
        assert_eq!(small.total_gb, 9);
        assert_eq!(config.limits_on(None), small);
        let big = config.limits_on(Some(32));
        assert_eq!((big.builds, big.areas_on, big.copies), (2, 3, 2));
        assert_eq!(big.total_gb, 20);

        let config = Config::parse("code_copies = 3\n[memory]\ntotal_gb = 12\n").unwrap();
        let set = config.limits_on(Some(16));
        assert_eq!((set.builds, set.copies, set.total_gb), (1, 3, 12));
        assert!(Config::parse("max_builds = 0").is_err());
    }

    #[test]
    fn profiles_parse_by_name() {
        let config = Config::parse(
            "max_efforts = 2\n[profiles]\nwalid = \"~/.claude\"\nmaveron = \"/p/maveron\"\n",
        )
        .unwrap();
        assert_eq!(config.profiles["maveron"], "/p/maveron");
        assert_eq!(config.profiles["walid"], "~/.claude");
        let home = config.claude_home(Some("maveron")).unwrap();
        assert_eq!(home.dir, PathBuf::from("/p/maveron"));
        assert!(config.claude_home(Some("missing")).is_err());
        assert!(Config::parse("").unwrap().profiles.is_empty());
    }

    #[test]
    fn default_profile_serves_projects_without_one() {
        let config = Config::parse(
            "default_profile = \"maveron\"\n[profiles]\nmaveron = \"/p/maveron\"\nwalid = \"/p/walid\"\n",
        )
        .unwrap();
        let home = config.claude_home(None).unwrap();
        assert_eq!(home.name.as_deref(), Some("maveron"));
        assert!(home.explicit, "CLAUDE_CONFIG_DIR is set as for any profile");
        // A recipe's own profile still wins.
        assert_eq!(
            config.claude_home(Some("walid")).unwrap().dir,
            PathBuf::from("/p/walid")
        );
        // An unknown name is an error, as for a recipe.
        let bad = Config::parse("default_profile = \"nope\"").unwrap();
        assert_eq!(
            bad.claude_home(None),
            Err(crate::profile::ProfileError::UnknownDefault("nope".into()))
        );
    }

    #[test]
    fn suites_default_per_role_and_parse_per_key() {
        let defaults = Config::parse("").unwrap().suites;
        assert_eq!(
            defaults.for_role(Role::Coordinator),
            Role::Coordinator.default_suites()
        );
        assert!(!defaults.for_role(Role::Coordinator).contains(&Suite::Home));
        assert_eq!(
            defaults.for_role(Role::Slice),
            [Suite::Core, Suite::Coordination, Suite::Design]
        );
        assert_eq!(defaults.for_role(Role::SideChat), [Suite::Core]);
        assert_eq!(
            defaults.for_role(Role::Home),
            [Suite::Core, Suite::Home, Suite::Config]
        );
        let partial = Config::parse("[suites]\nslice = [\"core\"]\n")
            .unwrap()
            .suites;
        assert_eq!(partial.for_role(Role::Slice), [Suite::Core]);
        assert_eq!(
            partial.for_role(Role::Coordinator),
            Role::Coordinator.default_suites()
        );
        assert!(Config::parse("[suites]\nslice = [\"everything\"]\n").is_err());
    }

    #[test]
    fn side_chats_hold_to_the_core_suite_whatever_the_config_says() {
        let config = Config::parse("[suites]\nside_chat = [\"core\", \"tasks\", \"project\"]\n")
            .unwrap()
            .suites;
        assert_eq!(config.for_role(Role::SideChat), [Suite::Core]);
        assert_eq!(config.for_role(Role::Ask), []);
        assert_eq!(
            config.side_chat_override(),
            Some(&[Suite::Core, Suite::Tasks, Suite::Project][..])
        );
        assert_eq!(RoleSuites::default().side_chat_override(), None);
        let less = Config::parse("[suites]\nside_chat = []\n").unwrap().suites;
        assert_eq!(less.for_role(Role::SideChat), [Suite::Core]);
        assert!(less.side_chat_override().is_some());
    }

    #[test]
    fn the_selector_offers_the_builtin_models_then_the_extra_ones_once() {
        assert_eq!(
            Config::parse("").unwrap().model_names(),
            ["opus", "sonnet", "haiku", "fable"]
        );
        let config =
            Config::parse("extra_models = [\"fable\", \"opus\", \" \", \"claude-sonnet-5\"]\n")
                .unwrap();
        assert_eq!(
            config.model_names(),
            ["opus", "sonnet", "haiku", "fable", "claude-sonnet-5"]
        );
    }

    #[test]
    fn memory_caps_default_to_b8_and_parse_per_key() {
        let defaults = Config::parse("").unwrap().memory;
        assert_eq!((defaults.coordinator_gb, defaults.slice_gb), (4, 3));
        let partial = Config::parse("[memory]\nslice_gb = 2\n").unwrap().memory;
        assert_eq!((partial.coordinator_gb, partial.slice_gb), (4, 2));
        let both = Config::parse("[memory]\ncoordinator_gb = 6\nslice_gb = 5\n")
            .unwrap()
            .memory;
        assert_eq!((both.coordinator_gb, both.slice_gb), (6, 5));
        assert!(Config::parse("[memory]\nslice_gb = \"3G\"\n").is_err());
        for zero in ["coordinator_gb", "slice_gb"] {
            let err = Config::parse(&format!("[memory]\n{zero} = 0\n")).unwrap_err();
            assert!(err.message().contains("at least 1"), "{err}");
        }
        assert!(Config::parse("[memory]\nslice_gb = 1\n").is_ok());
    }

    #[test]
    fn sensitive_settings_are_copied_as_a_set() {
        let running = Config::default();
        let file = Config::parse(
            "max_efforts = 9\nclaude = \"/c\"\ndefault_mcps = [\"a\"]\n[home]\ndriver = \"agy\"\nmodel = \"m\"\n[mcp.a]\ncommand = \"x\"\n",
        )
        .unwrap();
        assert!(file.sensitive_differs(&running));
        let safe = file.clone().with_sensitive_from(&running);
        assert!(!safe.sensitive_differs(&running));
        assert_eq!(
            (safe.max_efforts, safe.home.model.as_deref()),
            (9, Some("m"))
        );
        assert!(safe.claude.is_none() && safe.mcp.is_empty() && safe.home.driver.is_none());
        assert!(
            !Config::parse("max_efforts = 9\n")
                .unwrap()
                .sensitive_differs(&running)
        );
    }

    #[test]
    fn portable_mcps_and_skills_default_empty_and_parse() {
        let empty = Config::parse("").unwrap();
        assert!(empty.default_mcps.is_empty());
        assert!(empty.default_skills.is_empty());
        assert!(empty.mcp.is_empty());

        let config = Config::parse(
            "default_mcps = [\"context7\"]\n\
             default_skills = [\"code-review\"]\n\
             [mcp.context7]\n\
             command = \"npx\"\n\
             args = [\"-y\", \"@upstash/context7-mcp\"]\n",
        )
        .unwrap();
        assert_eq!(config.default_mcps, ["context7"]);
        assert_eq!(config.default_skills, ["code-review"]);
        assert!(config.mcp.contains_key("context7"));
    }

    #[test]
    fn home_config_defaults_and_falls_back_to_default_model() {
        let empty = Config::parse("").unwrap();
        assert_eq!(empty.home, HomeConfig::default());
        assert_eq!(empty.home_model(), None);

        let fallback = Config::parse("default_model = \"opus\"\n").unwrap();
        assert_eq!(fallback.home_model(), Some("opus"));

        let explicit = Config::parse(
            "default_model = \"opus\"\n\
             [home]\n\
             driver = \"agy\"\n\
             model = \"sonnet\"\n\
             effort = \"high\"\n\
             profile = \"work\"\n",
        )
        .unwrap();
        assert_eq!(explicit.home.driver, Some(DriverKind::Agy));
        assert_eq!(explicit.home.model.as_deref(), Some("sonnet"));
        assert_eq!(explicit.home.effort, Some(ReasoningEffort::High));
        assert_eq!(explicit.home.profile.as_deref(), Some("work"));
        assert_eq!(explicit.home_model(), Some("sonnet"));

        assert!(Config::parse("[home]\ndriver = \"unknown\"\n").is_err());
        assert!(Config::parse("[home]\neffort = \"turbo\"\n").is_err());
    }
}
