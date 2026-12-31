//! Ideas (ADR 0040, milestone 5): a chat that does not see the code, its page, and sending that to
//! the coordinator.

mod common;

use common::areas::open_sessions;
use common::*;

use std::path::{Path, PathBuf};

use dovetail_api::agent::{AgentKind, AgentStatus};
use dovetail_api::area::{JobSize, JobState, Stage};
use dovetail_api::idea::{IdeaCommand, IdeaId, idea_agent};
use dovetail_api::{Command, Snapshot};
use dovetail_core::paths::Paths;
use dovetail_core::projects::Project;
use dovetail_driver::{PermissionMode as CliMode, SessionSpec};

const FIRST: IdeaId = IdeaId(1);

/// Project `p`, whose folder is its repo.
fn project(folder: Option<PathBuf>, repo: &Path) -> Project {
    let mut project = Project::with_repo("p", "work", repo.into(), repo.join(".git"));
    project.working_dir = folder;
    project
}

/// It, open, with the coordinator's session running.
fn world() -> (tempfile::TempDir, Harness) {
    let (dir, repo, paths) = repo_with_slices(&[]);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let h = open(&paths, project(Some(repo.clone()), &repo));
    (dir, h)
}

fn open(paths: &Paths, project: Project) -> Harness {
    let h = Harness::start_project(open_sessions(), paths.clone(), project);
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);
    h
}

fn idea(command: IdeaCommand) -> Command {
    Command::Idea(command)
}

/// Starts an idea and waits for its session, the `n`th.
fn start(h: &mut Harness, text: &str, n: usize) -> SessionSpec {
    let before = h.snap.ideas.len();
    h.send(idea(IdeaCommand::Start { text: text.into() }));
    h.wait_for("the idea", |s| s.ideas.len() > before);
    wait_specs(&h.fake, n);
    h.fake.started_specs()[n - 1].clone()
}

fn file(s: &Snapshot) -> PathBuf {
    s.ideas[0].file.clone()
}

fn write(h: &mut Harness, page: &str) {
    std::fs::write(file(&h.snap), page).unwrap();
    h.send(idea(IdeaCommand::Look { idea: FIRST }));
    let page = page.to_owned();
    h.wait_for("the page", move |s| s.ideas[0].page == page);
}

fn rules(spec: &SessionSpec, list: &str) -> Vec<String> {
    let path = spec.claude.settings_path.as_ref().unwrap();
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let rules = settings["permissions"][list].as_array().unwrap();
    rules.iter().map(|r| r.as_str().unwrap().into()).collect()
}

fn role_prompt(spec: &SessionSpec) -> String {
    std::fs::read_to_string(spec.append_system_prompt_file.as_ref().unwrap()).unwrap()
}

#[test]
fn an_idea_runs_away_from_the_code_with_only_the_notes_open() {
    let (_dir, mut h) = world();
    let spec = start(&mut h, "Undo for tasks, please\nI lost one.", 2);

    assert_eq!(h.snap.ideas[0].title, "Undo for tasks, please");
    let notes = h.repo.join(".dovetail");
    assert_eq!(file(&h.snap), notes.join("ideas/undo-for-tasks-please.md"));
    let agent = h.snap.agents.iter().find(|a| a.id == idea_agent(FIRST));
    assert_eq!(agent.unwrap().kind, AgentKind::Ideate);
    h.wait_for_note("I lost one.");

    assert_eq!(spec.cwd, h.paths.project_dir("p").join("ideate"));
    assert!(spec.add_dirs.is_empty());
    assert_eq!(spec.permission_mode, CliMode::DontAsk);
    let flags = spec.claude.extra_args.join(" ");
    assert!(
        flags.contains("--tools Read,Grep,Glob,Write,Edit,WebSearch,WebFetch --strict-mcp-config"),
        "{flags}"
    );
    assert!(!spec.claude.allowed_tools.iter().any(|t| t.contains("Bash")));
    let at = |tool: &str, path: PathBuf, all: &str| format!("{tool}(/{}{all})", path.display());
    let (allow, deny) = (rules(&spec, "allow"), rules(&spec, "deny"));
    assert!(
        allow.contains(&at("Edit", notes.join("ideas"), "/**")),
        "{allow:?}"
    );
    assert!(
        allow.contains(&at("Read", notes.join("product.md"), "")),
        "{allow:?}"
    );
    assert!(
        !allow.contains(&at("Read", h.repo.clone(), "/**")),
        "{allow:?}"
    );
    assert!(
        deny.contains(&at("Read", h.repo.join("src"), "/**")),
        "{deny:?}"
    );
    let told = role_prompt(&spec);
    assert!(told.contains("# Working out an idea"), "{told}");
    assert!(told.contains("undo-for-tasks-please.md"), "{told}");
    let excluded = std::fs::read_to_string(h.repo.join(".git/info/exclude")).unwrap();
    assert!(excluded.contains(".dovetail/"));
}

#[test]
fn the_page_is_sent_when_the_user_says_so_and_again_after_a_change() {
    let (_dir, mut h) = world();
    start(&mut h, "Undo", 2);
    let send = || idea(IdeaCommand::Send { idea: FIRST });
    h.send(send());
    h.wait_until("the refusal", |h| {
        h.failures.iter().any(|f| f.contains("not written yet"))
    });
    assert!(h.snap.ideas[0].sent_ms.is_none());

    write(&mut h, "one");
    h.send(send());
    h.wait_for("it is sent", |s| s.ideas[0].sent_ms.is_some());
    let told = h.wait_for_note("the user sent you an idea");
    assert!(
        told.contains(&file(&h.snap).display().to_string()),
        "{told}"
    );
    assert!(!h.snap.ideas[0].changed);

    write(&mut h, "two");
    assert!(h.snap.ideas[0].changed);
    h.send(send());
    h.wait_for("the new page is sent", |s| !s.ideas[0].changed);
    h.wait_for_note("sent it again");
}

#[test]
fn a_restart_keeps_an_idea_and_closing_it_keeps_the_page() {
    let (_dir, mut h) = world();
    start(&mut h, "Undo", 2);
    write(&mut h, "one");
    h.send(idea(IdeaCommand::Send { idea: FIRST }));
    h.wait_for("it is sent", |s| s.ideas[0].sent_ms.is_some());
    let (paths, repo, page) = (h.paths.clone(), h.repo.clone(), file(&h.snap));
    let _dir2 = h.quit();
    std::fs::write(&page, "two").unwrap();

    let mut h = Harness::start_project(open_sessions(), paths, project(Some(repo.clone()), &repo));
    assert_eq!(h.snap.ideas[0].page, "two");
    assert!(h.snap.ideas[0].changed && h.snap.ideas[0].sent_ms.is_some());
    // Its chat goes on when the user says something.
    h.send(Command::Conversation(
        dovetail_api::conversation::ConversationCommand::Prompt {
            agent: idea_agent(FIRST),
            text: "and what about goals?".into(),
            attachments: Vec::new(),
            effort: None,
        },
    ));
    h.wait_for_note("what about goals");
    assert_eq!(
        h.fake.started_specs().last().unwrap().cwd,
        h.paths.project_dir("p").join("ideate")
    );

    h.send(idea(IdeaCommand::Close { idea: FIRST }));
    poll_until(
        "its session to be stopped",
        std::time::Duration::from_secs(5),
        || common::areas::shutdowns(&h) > 0,
    );
    common::areas::end_latest(&h);
    h.wait_for("it is closed", |s| {
        s.ideas.is_empty() && !s.agents.iter().any(|a| a.kind == AgentKind::Ideate)
    });
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "two");
    // Its name is not used again: that would write over the page.
    h.send(idea(IdeaCommand::Start {
        text: "Undo".into(),
    }));
    h.wait_for("the next idea", |s| !s.ideas.is_empty());
    assert!(file(&h.snap).ends_with("undo-2.md"));
    assert!(h.snap.ideas[0].id > FIRST);
}

#[test]
fn the_coordinator_is_asked_for_the_product_page_once_and_may_write_it() {
    let (_dir, mut h) = world();
    let coordinator = h.fake.started_specs()[0].clone();
    let product = h.repo.join(".dovetail/product.md");
    let may = format!("Edit(/{})", product.display());
    assert!(rules(&coordinator, "allow").contains(&may));
    assert!(role_prompt(&coordinator).contains("before they send it to you"));

    start(&mut h, "Undo", 2);
    h.wait_for_note("there is none. Write");
    start(&mut h, "Redo", 3);
    h.drain(std::time::Duration::from_millis(200));
    let asked = |h: &Harness| {
        let told = sent_users(&h.fake);
        told.iter().filter(|t| t.contains("there is none")).count()
    };
    assert_eq!(asked(&h), 1);
}

#[test]
fn landed_work_reminds_of_the_product_page_when_there_is_one() {
    use common::areas::*;
    let (_dir, mut h) = common::areas::start(open_sessions());
    let page = h.paths.project_dir("p").join("product.md");
    std::fs::write(&page, "It keeps tasks.").unwrap();
    create(&h, "core", "");
    start_job(&mut h, "core", JobSize::SMALL);
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "a");
    let area = area_id(&h, "core");
    let pass = dovetail_api::area::StageResult::Pass;
    let (text, failed) = finish(&h, &area, pass, "built", "");
    assert!(!failed, "{text}");
    h.wait_for("landing", |s| {
        at(s, 1, JobState::Running, Some(Stage::Land))
    });
    let (text, failed) = finish(&h, &area, pass, "landed", "notes");
    assert!(!failed, "{text}");
    let told = h.wait_for_note("is finished");
    assert!(told.contains("product.md"), "{told}");
}

#[test]
fn a_project_without_a_folder_keeps_its_ideas_with_dovetail() {
    let (_dir, repo, paths) = repo_with_slices(&[]);
    let mut h = open(&paths, project(None, &repo));
    let spec = start(&mut h, "Undo", 2);
    let ideas = h.paths.project_dir("p").join("ideas");
    assert_eq!(file(&h.snap), ideas.join("undo.md"));
    let deny = rules(&spec, "deny");
    assert!(
        deny.contains(&format!("Read(/{}/**)", repo.display())),
        "{deny:?}"
    );
    assert!(!repo.join(".dovetail").exists());
}

#[test]
fn an_idea_stays_away_from_the_code_and_from_a_terminal() {
    let (_dir, mut h) = world();
    start(&mut h, "Undo", 2);
    h.wait_for("its first turn", |s| {
        s.agents
            .iter()
            .any(|a| a.id == idea_agent(FIRST) && a.status == AgentStatus::Working)
    });
    h.send(Command::Agent(
        dovetail_api::agent::AgentCommand::SetPermissionMode {
            agent: idea_agent(FIRST),
            mode: dovetail_api::agent::PermissionMode::Auto,
        },
    ));
    h.wait_until("the refusal", |h| {
        h.failures
            .iter()
            .any(|f| f.contains("mode does not change"))
    });
    h.send(Command::App(dovetail_api::app::AppCommand::TakeOver {
        agent: idea_agent(FIRST),
    }));
    h.wait_until("no terminal", |h| {
        h.failures
            .iter()
            .chain(h.returned.iter().flatten())
            .any(|f| f.contains("stays headless"))
    });
}
