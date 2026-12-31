//! The skills Dovetail ships (`config/skills/`, installed by `scripts/bootstrap.sh`): which roles
//! get each one, and whether a project has to ask for it.

use dovetail_tools::Role;

/// When a session of the right role gets a shipped skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// In every project, unless `disable_skills` names it.
    Always,
    /// Where `skills` or `default_skills` names it.
    PerProject,
}

/// One skill Dovetail ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinSkill {
    /// Its folder in `config/skills/` and in `<config>/skills/`.
    pub name: &'static str,
    /// The only roles that get it.
    pub roles: &'static [Role],
    /// When they get it.
    pub load: Load,
}

/// Every skill in `config/skills/`.
pub const BUILTIN_SKILLS: [BuiltinSkill; 6] = [
    BuiltinSkill {
        name: "land-on-main",
        roles: &[Role::Slice, Role::Area],
        load: Load::PerProject,
    },
    BuiltinSkill {
        name: "open-pull-request",
        roles: &[Role::Slice, Role::Area],
        load: Load::PerProject,
    },
    BuiltinSkill {
        name: "dovetail-mcp-skills",
        roles: &[Role::Coordinator, Role::Home],
        load: Load::Always,
    },
    BuiltinSkill {
        name: "plan-with-me",
        roles: &[Role::Coordinator],
        load: Load::Always,
    },
    BuiltinSkill {
        name: "review-before-done",
        roles: &[Role::Coordinator],
        load: Load::Always,
    },
    BuiltinSkill {
        name: "research-report",
        roles: &[Role::Coordinator],
        load: Load::Always,
    },
];

/// The shipped skill called `name`, or `None` for one of the user's own.
pub fn builtin(name: &str) -> Option<&'static BuiltinSkill> {
    BUILTIN_SKILLS.iter().find(|s| s.name == name)
}

/// The shipped skills `role` gets without asking.
pub fn always_for(role: Role) -> impl Iterator<Item = &'static str> {
    BUILTIN_SKILLS
        .iter()
        .filter(move |s| s.load == Load::Always && s.roles.contains(&role))
        .map(|s| s.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// A skill added to or removed from the repo needs its row here.
    #[test]
    fn the_table_lists_exactly_the_skills_in_the_repo() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/skills");
        let shipped: BTreeSet<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        let listed: BTreeSet<String> = BUILTIN_SKILLS.iter().map(|s| s.name.into()).collect();
        assert_eq!(listed, shipped);
    }
}
