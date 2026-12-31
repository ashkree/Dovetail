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
use dovetail_driver::{DriverEvent, PermissionMode as CliMode, SessionSpec, TurnResult};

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
        allow.contains(&at("Read", notes.clone(), "/**")),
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
    assert!(
        flags.contains("mcp__dovetail__core_log_decision"),
        "{flags}"
    );
    let told = role_prompt(&spec);
    assert!(told.contains("I lost one."), "{told}");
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
    h.send(prompt_idea("and what about goals?"));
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

#[test]
fn a_folder_without_repos_is_all_notes() {
    let (dir, _repo, paths) = repo_with_slices(&[]);
    let folder = dir.path().canonicalize().unwrap().join("company");
    std::fs::create_dir_all(folder.join("customers")).unwrap();
    let mut project = project(Some(folder.clone()), &folder);
    project.repos.clear();
    let mut h = open(&paths, project);
    let spec = start(&mut h, "Undo", 2);
    let read = |path: &Path| format!("Read(/{}/**)", path.display());
    assert!(rules(&spec, "allow").contains(&read(&folder)));
    let deny = rules(&spec, "deny");
    assert!(!deny.iter().any(|r| r.starts_with("Read(")), "{deny:?}");
}

#[test]
fn a_page_follows_a_move_and_its_chat_starts_again_with_new_rules() {
    let (dir, repo, paths) = repo_with_slices(&[]);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let registry = dovetail_core::db::Db::open(&paths, None).unwrap();
    let at = dovetail_core::projects::repo_at(&repo, None).unwrap();
    let made = registry.create_project("p".into(), "work".into(), None, None, Some(at));
    made.wait().unwrap();
    let folder = registry.set_working_dir("p".into(), Some(repo));
    let project = folder.wait().unwrap();
    drop(registry);
    let mut h = open(&paths, project);
    std::fs::create_dir_all(h.repo.join(".dovetail")).unwrap();
    std::fs::write(h.repo.join(".dovetail/product.md"), "It keeps tasks.").unwrap();
    start(&mut h, "Undo", 2);
    write(&mut h, "one");
    // Its turn is over, and so is the coordinator's.
    for n in [0, 1] {
        h.fake.send_event_to(n, turn_over());
    }
    h.wait_for("both to be idle", |s| {
        s.agents.iter().all(|a| a.status == AgentStatus::Idle)
    });

    let to = dir.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&h.repo, &to).unwrap();
    h.send(Command::Project(
        dovetail_api::project::ProjectCommand::MoveRepo {
            project: dovetail_api::project::ProjectId("p".into()),
            repo: None,
            to: to.clone(),
            force: true,
        },
    ));
    poll_until(
        "the coordinator to be stopped",
        std::time::Duration::from_secs(5),
        || common::areas::shutdowns(&h) > 0,
    );
    h.fake.send_event_to(0, common::areas::exited());
    let page = to.join(".dovetail/ideas/undo.md");
    let there = page.clone();
    h.wait_for("the page in its new place", move |s| {
        s.ideas[0].file == there
    });
    assert_eq!(h.snap.ideas[0].page, "one");
    poll_until(
        "the idea's session to be stopped",
        std::time::Duration::from_secs(5),
        || common::areas::shutdowns(&h) > 1,
    );
    // Written while it ends, a message waits for the next session.
    h.send(prompt_idea("go on"));
    h.drain(std::time::Duration::from_millis(100));
    assert!(!sent_users(&h.fake).iter().any(|t| t == "go on"));
    h.fake.send_event_to(1, common::areas::exited());
    h.wait_for_note("go on");
    let specs = h.fake.started_specs();
    let again = specs.iter().rfind(|s| s.cwd.ends_with("ideate")).unwrap();
    let edit = format!("Edit(/{}/**)", page.parent().unwrap().display());
    assert!(rules(again, "allow").contains(&edit));
    assert!(rules(again, "deny").contains(&format!("Read(/{}/**)", to.join("src").display())));
}

#[test]
fn a_chat_that_could_not_start_keeps_the_users_words() {
    let (_dir, mut h) = world();
    // A file is in the way of what its session is started with.
    let run = h.paths.run_dir("p", "idea-1");
    std::fs::create_dir_all(run.parent().unwrap()).unwrap();
    std::fs::write(&run, "").unwrap();
    h.send(idea(IdeaCommand::Start {
        text: "Undo\nand a long story".into(),
    }));
    h.wait_until("the failure", |h| !h.failures.is_empty());
    h.wait_for("the words", |s| {
        s.conversations
            .get(&idea_agent(FIRST))
            .is_some_and(|c| c.entries.iter().any(|e| e.text.contains("long story")))
    });
    std::fs::remove_file(&run).unwrap();
    h.send(prompt_idea("are you there?"));
    wait_specs(&h.fake, 2);
    assert!(role_prompt(&h.fake.started_specs()[1]).contains("and a long story"));
}

#[test]
fn a_merged_pull_request_of_small_work_reminds_of_the_product_page() {
    use common::areas::*;
    let dir = real_tempdir();
    let (state, gh) = (dir.path().join("pr"), dir.path().join("gh"));
    std::fs::write(&gh, format!("#!/bin/sh\ncat {}\n", state.display())).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&gh, mode).unwrap();
    let pr = |word: &str| {
        let text = format!(r#"[{{"number":7,"state":"{word}","url":"https://x/7"}}]"#);
        std::fs::write(&state, text).unwrap();
    };
    pr("OPEN");
    GH.with(|g| *g.borrow_mut() = Some(gh));
    let (_dir, mut h) = start_landing(open_sessions(), "open-pull-request", "");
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
    let (text, failed) = finish(&h, &area, pass, "opened", "notes");
    assert!(!failed, "{text}");
    end_latest(&h);
    let told = h.wait_for_note("is finished");
    assert!(!told.contains("product.md"), "{told}");
    pr("MERGED");
    h.send(Command::Worktree(
        dovetail_api::worktree::WorktreeCommand::Refresh,
    ));
    let told = h.wait_for_note("is merged");
    assert!(told.contains("product.md"), "{told}");
}

fn prompt_idea(text: &str) -> Command {
    Command::Conversation(dovetail_api::conversation::ConversationCommand::Prompt {
        agent: idea_agent(FIRST),
        text: text.into(),
        attachments: Vec::new(),
        effort: None,
    })
}

fn turn_over() -> DriverEvent {
    DriverEvent::TurnResult(TurnResult {
        subtype: "success".into(),
        is_error: false,
        result: Some("done".into()),
        result_index: Some(1),
        terminal_reason: None,
        stop_reason: Some("end_turn".into()),
        num_turns: None,
        duration_ms: None,
        total_cost_usd: None,
        model_usage: vec![],
        turn_usage: Some(vec![]),
        permission_denials: vec![],
        queued_turn_count: None,
        raw: serde_json::Value::Null,
    })
}
