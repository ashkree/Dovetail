//! The pipeline file (ADR 0040, milestone 4): sizes and stages of the user's own, edits while work
//! is under way, mistakes, "try" placed by hand, and changes an agent proposes.

mod common;

use common::areas::*;
use common::*;

use std::path::PathBuf;

use dovetail_api::area::{JobId, JobSize, JobState, OwnStage, Stage, StageResult, StageWho};
use dovetail_api::effort::{BuildId, BuildStage, EffortCommand};
use dovetail_api::inbox::{CONFIG_CHANGE_PERMISSION, InboxCommand, InboxId, PermissionAnswer};
use dovetail_api::status::Warning;
use dovetail_api::task::{TaskCommand, TaskId};
use dovetail_api::{Command, Snapshot, inbox::InboxKind};
use dovetail_core::paths::Paths;
use dovetail_tools::Tool;
use dovetail_tools::area::{AreaTool, ListAreas};
use dovetail_tools::config::{ConfigChange, ConfigFile, ConfigTool, PromptFile, ProposeConfig};
use dovetail_tools::effort::{EffortTool, PlanJob, ProposePlan};
use serde_json::{Value, json};

/// A size with a stage of the user's own on each side of the review.
const DOCS: &str = "\
[pipeline]
docs = [\"build\", \"check-words\", \"polish\", \"land\"]

[stage.check-words]
who = \"reviewer\"
prompt = \"words.md\"

[stage.polish]
who = \"worker\"
prompt = \"polish.md\"
";

fn every(paths: &Paths) -> PathBuf {
    paths.config.join("pipeline.toml")
}

/// The file of the open project.
fn own(h: &Harness) -> PathBuf {
    let id = &h.snap.project.as_ref().unwrap().id.0;
    h.paths.config.join(format!("projects/{id}.pipeline.toml"))
}

fn write_prompts(paths: &Paths) {
    let stages = paths.config.join("stages");
    std::fs::create_dir_all(&stages).unwrap();
    std::fs::write(stages.join("words.md"), "Read every sentence aloud.").unwrap();
    std::fs::write(stages.join("polish.md"), "Shorten what is long.").unwrap();
}

/// A project that lands on its default branch, with area `core`.
fn world() -> (tempfile::TempDir, Harness) {
    let (dir, h) = start(open_sessions());
    write_prompts(&h.paths);
    create(&h, "core", "");
    (dir, h)
}

/// Writes a file and waits until the core has taken in what it says.
fn edit(h: &mut Harness, file: PathBuf, text: &str, taken: impl Fn(&Snapshot) -> bool) {
    std::fs::write(file, text).unwrap();
    h.wait_for("the edit", taken);
}

fn has_size(s: &Snapshot, size: &str) -> bool {
    s.sizes.iter().any(|z| z.size == JobSize::named(size))
}

fn mistake(s: &Snapshot) -> Option<&Warning> {
    s.warnings.iter().find(|w| w.is_pipeline())
}

fn stage(name: &str, who: StageWho, prompt: &str) -> Stage {
    Stage::Own(OwnStage {
        name: name.into(),
        who,
        prompt: prompt.into(),
    })
}

fn pass(h: &Harness, agent: &dovetail_api::agent::AgentId, page: &str, notes: &str) -> String {
    let (text, failed) = finish(h, agent, StageResult::Pass, page, notes);
    assert!(!failed, "{text}");
    text
}

/// Job 1 is with a reviewer, whose session is the `n`th.
fn wait_reviewer(h: &mut Harness, n: usize, stage: &Stage) -> dovetail_api::agent::AgentId {
    let wanted = stage.clone();
    h.wait_for("a reviewer", move |s| {
        reviewer(s).is_some() && at(s, 1, JobState::Running, Some(wanted.clone()))
    });
    wait_specs(&h.fake, n);
    reviewer(&h.snap).unwrap()
}

#[test]
fn work_goes_through_the_users_own_stages_and_keeps_them() {
    let (_dir, mut h) = world();
    let file = every(&h.paths);
    edit(&mut h, file.clone(), DOCS, |s| has_size(s, "docs"));
    let (list, _) = h.call(Tool::Area(AreaTool::List(ListAreas {})));
    assert!(
        list.contains(r#"["build","check-words","polish","land"]"#),
        "{list}"
    );
    let (text, failed) = ask_for_job(&h, "core", JobSize::named("dox"));
    assert!(
        failed && text.contains("small, medium, large, docs"),
        "{text}"
    );

    start_job(&mut h, "core", JobSize::named("docs"));
    wait_building(&mut h, 2);
    let words = stage("check-words", StageWho::Reviewer, "words.md");
    let polish = stage("polish", StageWho::Worker, "polish.md");
    let stages = [Stage::Build, words.clone(), polish.clone(), Stage::Land];
    assert_eq!(job(&h.snap, 1).unwrap().stages, stages);

    // The file changes under it: only new work follows.
    edit(&mut h, file, "", |s| !has_size(s, "docs"));
    let core = area_id(&h, "core");
    commit(&copy_of(&h), "page");
    pass(&h, &core, "", "");
    end_latest(&h);
    let first = wait_reviewer(&mut h, 3, &words);
    let told = h.wait_for_note("Read every sentence aloud.");
    assert!(told.contains("Your stage: check-words"), "{told}");
    assert!(
        told.contains("`back` when something must be fixed"),
        "{told}"
    );

    // Sent back, it goes through the stage again.
    let (text, failed) = finish(&h, &first, StageResult::Back, "Too many words.", "");
    assert!(!failed, "{text}");
    end_latest(&h);
    h.wait_for_note("Too many words.");
    wait_specs(&h.fake, 4);
    h.wait_for("the fix", |s| reviewer(s).is_none());
    commit(&copy_of(&h), "page2");
    pass(&h, &core, "", "");
    end_latest(&h);
    let second = wait_reviewer(&mut h, 5, &words);
    pass(&h, &second, "One comma is left.", "");
    end_latest(&h);

    // The area goes on with its own stage, then lands in the same chat.
    let told = h.wait_for_note("Shorten what is long.");
    assert!(told.contains("The stage `check-words` passed"), "{told}");
    assert!(told.contains("One comma is left."), "{told}");
    wait_specs(&h.fake, 6);
    let wanted = polish.clone();
    h.wait_for("the polish", move |s| {
        at(s, 1, JobState::Running, Some(wanted.clone()))
    });
    std::fs::write(copy_of(&h).join("page3"), "x").unwrap();
    let (text, failed) = finish(&h, &core, StageResult::Pass, "", "");
    assert!(failed && text.contains("page3"), "{text}");
    commit(&copy_of(&h), "page3");
    let told = pass(&h, &core, "", "");
    assert!(told.contains("Your stage: land"), "{told}");
    pass(&h, &core, "", "Pages live in page.");
    h.wait_for("the end", |s| at(s, 1, JobState::Done, None));

    // What passed is read back by the names it had.
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let passed: Vec<_> = job(&h.snap, 1).unwrap().passed.clone();
    let _dir2 = h.quit();
    let h = Harness::start_in(open_sessions(), paths, Some(repo));
    assert_eq!(job(&h.snap, 1).unwrap().passed, passed);
    assert_eq!(passed[3].stage, words);
}

#[test]
fn a_mistake_leaves_the_last_good_stages_in_use() {
    let (_dir, mut h) = world();
    let file = every(&h.paths);
    edit(&mut h, file.clone(), DOCS, |s| has_size(s, "docs"));
    let wrong = format!("{DOCS}\n[stage.more]\nwho = \"everyone\"\nprompt = \"words.md\"\n");
    edit(&mut h, file.clone(), &wrong, |s| mistake(s).is_some());
    let said = &mistake(&h.snap).unwrap().text;
    assert!(said.contains("pipeline.toml, line 13: "), "{said}");
    assert!(has_size(&h.snap, "docs"));

    // Also over a restart: a stage of the user's is not left out because of a typo.
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();
    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    h.wait_for("the mistake", |s| mistake(s).is_some());
    assert!(has_size(&h.snap, "docs"));
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);

    // A prompt that is missing is a mistake too, and mended by writing it.
    let more = wrong.replace("everyone", "worker").replace(
        "who = \"worker\"\nprompt = \"words.md\"\n",
        "who = \"worker\"\nprompt = \"more.md\"\n",
    );
    edit(&mut h, file, &more, |s| {
        mistake(s).is_some_and(|w| w.text.contains("there is no `more.md`"))
    });
    let prompt = h.paths.config.join("stages/more.md");
    edit(&mut h, prompt, "More.", |s| mistake(s).is_none());
}

#[test]
fn try_stays_where_the_projects_file_puts_it() {
    let (_dir, mut h) = world();
    // The file for every project leaves it to the landing method.
    let text = "[pipeline]\nmedium = [\"shape\", \"build\", \"try\", \"land\"]\n";
    let file = every(&h.paths);
    edit(&mut h, file, text, |s| s.sizes[1].stages.len() == 2);
    let (said, failed) = propose(&mut h, "core");
    assert!(!failed, "{said}");
    h.wait_for("the plan", |s| {
        effort_named(s, "greeting").unwrap().build.is_some()
    });
    assert!(!build(&h.snap).try_first);
    assert_eq!(build(&h.snap).reviews(), 0);

    let file = own(&h);
    edit(&mut h, file, text, |s| s.sizes[1].try_first == Some(true));
    assert!(
        !build(&h.snap).try_first,
        "a plan keeps the stages it was shown with"
    );
    let (text, failed) = propose(&mut h, "core");
    assert!(!failed, "{text}");
    h.wait_for("the new plan", |s| build(s).try_first);
    answer_plan(&mut h, PermissionAnswer::Allow);
    h.wait_for("the go", |s| build(s).stage == BuildStage::Build);
    let (text, failed) = ask_for_job(&h, "core", JobSize::MEDIUM);
    assert!(!failed, "{text}");
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "page");
    pass(&h, &area_id(&h, "core"), "", "");
    // It lands on the default branch, and still only after their "good".
    h.wait_for("the try", |s| build(s).stage == BuildStage::Try);
    assert_eq!(job(&h.snap, 1).unwrap().stages, [Stage::Build]);
    end_latest(&h);
    h.send(Command::Effort(EffortCommand::Good { build: BuildId(1) }));
    h.wait_for("the landing", |s| {
        at(s, 2, JobState::Running, Some(Stage::Land))
    });
}

#[test]
fn a_plan_can_have_any_size_of_one_job() {
    let (_dir, mut h) = world();
    let text = format!("{DOCS}\n").replace(
        "[pipeline]\n",
        "[pipeline]\ncareful = [\"shape\", \"build\", \"check-words\", \"review\", \"land\", \"try\"]\n",
    );
    let file = every(&h.paths);
    edit(&mut h, file, &text, |s| has_size(s, "careful"));
    let careful = JobSize::named("careful");
    // It has a plan, so it cannot start without one.
    let (text, failed) = ask_for_job(&h, "core", careful.clone());
    assert!(
        failed && text.contains("careful work needs a plan"),
        "{text}"
    );
    let (text, failed) = propose_sized(&mut h, "core", Some(JobSize::LARGE));
    assert!(failed && text.contains("always large"), "{text}");
    let (text, failed) = propose_sized(&mut h, "core", Some(careful.clone()));
    assert!(!failed, "{text}");
    h.wait_for("the plan", |s| {
        effort_named(s, "greeting").unwrap().build.is_some()
    });
    assert_eq!(build(&h.snap).reviews(), 2);
    // The user picks another before the go.
    h.send(Command::Effort(EffortCommand::SetBuildSize {
        build: BuildId(1),
        size: JobSize::named("docs"),
    }));
    h.wait_for("the size", |s| build(s).size == JobSize::named("docs"));
    assert!(!build(&h.snap).tried);
    // A new plan keeps their choice.
    let (text, failed) = propose(&mut h, "core");
    assert!(!failed, "{text}");
    assert_eq!(build(&h.snap).size, JobSize::named("docs"));
    answer_plan(&mut h, PermissionAnswer::Allow);
    h.wait_for_note("as docs work: build, check-words, polish, land");
}

fn change(key: &str, value: Value) -> ConfigChange {
    ConfigChange {
        key: key.into(),
        value,
    }
}

fn propose_change(h: &Harness, changes: Vec<ConfigChange>, prompt: &str) -> (String, bool) {
    h.call(Tool::Config(ConfigTool::Propose(ProposeConfig {
        file: ConfigFile::ProjectPipeline,
        changes,
        prompts: vec![PromptFile {
            name: "safe.md".into(),
            text: prompt.into(),
        }],
        why: "You asked for a safety check".into(),
        title: Some("Add a safety check?".into()),
    })))
}

fn question(s: &Snapshot) -> Option<(InboxId, Value)> {
    s.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Permission { tool, input, .. } if tool == CONFIG_CHANGE_PERMISSION => {
            Some((i.id, input.clone()))
        }
        _ => None,
    })
}

fn answer(h: &mut Harness, answer: PermissionAnswer) {
    h.wait_for("the question", |s| question(s).is_some());
    let (item, _) = question(&h.snap).unwrap();
    h.send(Command::Inbox(InboxCommand::AnswerPermission {
        item,
        answer,
    }));
    h.wait_for("the answer", |s| question(s).is_none());
}

#[test]
fn an_agent_proposes_a_stage_and_the_user_decides() {
    let (_dir, mut h) = world();
    let stages = json!(["shape", "build", "safe", "review", "land", "try"]);
    let changes = || {
        vec![
            change("pipeline.medium", stages.clone()),
            change(
                "stage.safe",
                json!({"who": "reviewer", "prompt": "safe.md"}),
            ),
        ]
    };
    let file = own(&h);
    let prompt = h.paths.config.join("stages/safe.md");

    // What would be a mistake is refused at once.
    let (text, failed) = propose_change(&h, vec![change("pipeline.medium", stages.clone())], "x");
    assert!(failed && text.contains("add [stage.safe]"), "{text}");
    let (text, failed) = propose_change(&h, vec![change("max_areas_on", json!(3))], "x");
    assert!(failed, "{text}");

    let (text, failed) = propose_change(&h, changes(), "Look for harm.");
    assert!(!failed, "{text}");
    h.wait_for("the question", |s| question(s).is_some());
    let (_, input) = question(&h.snap).unwrap();
    let diff = input["diff"].as_str().unwrap();
    assert!(diff.contains("stages/safe.md\n+ Look for harm."), "{diff}");
    answer(&mut h, PermissionAnswer::Deny { message: None });
    h.wait_for_note("the user declined");
    assert!(!file.exists() && !prompt.exists());

    let (text, failed) = propose_change(&h, changes(), "Look for harm.");
    assert!(!failed, "{text}");
    answer(&mut h, PermissionAnswer::Allow);
    h.wait_for_note("the user approved, and");
    assert_eq!(std::fs::read_to_string(&prompt).unwrap(), "Look for harm.");
    let safe = stage("safe", StageWho::Reviewer, "safe.md");
    h.wait_for("the stages", |s| s.sizes[1].stages.contains(&safe));
    assert!(job(&h.snap, JobId(1).0).is_none());
}

#[test]
fn a_lost_reviewer_of_an_own_stage_and_a_lost_prompt_stop_nothing_in_silence() {
    let (_dir, mut h) = world();
    let text = format!("{DOCS}\n[stage.land]\nprompt = \"mine.md\"\n");
    let mine = h.paths.config.join("stages/mine.md");
    std::fs::write(&mine, "Land it my way.").unwrap();
    let file = every(&h.paths);
    edit(&mut h, file, &text, |s| has_size(s, "docs"));
    start_job(&mut h, "core", JobSize::named("docs"));
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "page");
    let core = area_id(&h, "core");
    pass(&h, &core, "", "");
    end_latest(&h);
    let words = stage("check-words", StageWho::Reviewer, "words.md");
    wait_reviewer(&mut h, 3, &words);
    // Its process dies: the job stops, and somebody is told.
    end_latest(&h);
    h.wait_for("the stop", |s| {
        job(s, 1).is_some_and(|j| j.state == JobState::Waiting)
    });
    h.wait_for_note("its session ended unexpectedly");

    // The user's own way to land is gone: never the shipped one in its place.
    std::fs::remove_file(&mine).unwrap();
    h.wait_for("the mistake", |s| mistake(s).is_some());
    make_task_named(&mut h, "next");
    create(&h, "other", "");
    let (text, failed) = ask_for_job_on(&h, "other", 2, JobSize::SMALL);
    assert!(!failed, "{text}");
    h.wait_for("the second job", |s| {
        at(s, 2, JobState::Running, Some(Stage::Build))
    });
    wait_specs(&h.fake, 4);
    let other = area_id(&h, "other");
    let mut agents = h.snap.agents.iter();
    let copy = agents.find(|a| a.id == other).unwrap().worktree.clone();
    commit(&copy.unwrap().path, "other");
    let told = pass(&h, &other, "", "");
    assert!(
        told.contains("mine.md") && told.contains("blocked"),
        "{told}"
    );
}

#[test]
fn work_that_a_pull_request_lands_first_is_tried_once_merged() {
    let dir = real_tempdir();
    let (state, gh) = (dir.path().join("pr"), dir.path().join("gh"));
    let script = format!("#!/bin/sh\ncat {}\n", state.display());
    std::fs::write(&gh, script).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&gh, mode).unwrap();
    let pr = |word: &str| {
        let text = format!(r#"[{{"number":7,"state":"{word}","url":"https://x/7"}}]"#);
        std::fs::write(&state, text).unwrap();
    };
    pr("OPEN");
    GH.with(|g| *g.borrow_mut() = Some(gh));
    let (_dir, mut h) = start_landing(open_sessions(), "open-pull-request", "");
    create(&h, "core", "");
    let file = own(&h);
    let text = "[pipeline]\nmedium = [\"shape\", \"build\", \"land\", \"try\"]\n";
    edit(&mut h, file, text, |s| s.sizes[1].try_first == Some(false));
    start_job(&mut h, "core", JobSize::MEDIUM);
    wait_building(&mut h, 2);
    commit(&copy_of(&h), "page");
    let core = area_id(&h, "core");
    pass(&h, &core, "", "");
    pass(&h, &core, "", "Notes.");
    end_latest(&h);
    h.wait_for("the merge to be waited for", |s| {
        build(s).stage == BuildStage::Land && at(s, 1, JobState::Done, None)
    });
    pr("MERGED");
    h.send(Command::Worktree(
        dovetail_api::worktree::WorktreeCommand::Refresh,
    ));
    h.wait_for("the try", |s| build(s).stage == BuildStage::Try);
    // It is there already: "good" starts nothing more.
    h.send(Command::Effort(EffortCommand::Good { build: BuildId(1) }));
    h.wait_for("the end", |s| {
        effort_named(s, "greeting")
            .and_then(|e| e.build.as_ref())
            .is_none_or(|b| b.stage == BuildStage::Done)
    });
    assert!(job(&h.snap, 2).is_none());
}

/// A project never opened before has nothing kept, and a proposal shows what it replaces.
#[test]
fn a_mistake_in_one_file_leaves_the_other_in_use() {
    let (_dir, mut h) = world();
    let file = every(&h.paths);
    edit(&mut h, file, DOCS, |s| has_size(s, "docs"));
    let file = own(&h);
    edit(&mut h, file.clone(), "[pipeline]\nsmall = 3\n", |s| {
        mistake(s).is_some()
    });
    let kept = h
        .paths
        .last_pipeline(Some(&h.snap.project.as_ref().unwrap().id.0));
    let (paths, repo) = (h.paths.clone(), h.repo.clone());
    let _dir2 = h.quit();
    let _ = std::fs::remove_file(kept);
    let mut h = Harness::start_in(open_sessions(), paths, Some(repo));
    h.wait_for("the mistake", |s| mistake(s).is_some());
    assert!(has_size(&h.snap, "docs"));
    prompt(&h, "hi");
    wait_specs(&h.fake, 1);

    edit(&mut h, file, "", |s| mistake(s).is_none());
    std::fs::write(h.paths.config.join("stages/safe.md"), [0xff, 0xfe]).unwrap();
    let (text, failed) = propose_change(&h, Vec::new(), "Look for harm.");
    assert!(
        failed && text.contains("safe.md could not be read"),
        "{text}"
    );
}

#[test]
fn a_large_plan_keeps_its_jobs_together_and_can_shrink() {
    let (_dir, mut h) = start_landing(open_sessions(), "open-pull-request", "");
    create(&h, "core", "");
    make_task_named(&mut h, "two");
    let effort = create_effort(&mut h, "big", "big");
    for id in [1, 2] {
        h.send(Command::Task(TaskCommand::Move {
            id: TaskId(id),
            effort,
            criterion: None,
        }));
    }
    h.wait_for("the moves", |s| {
        s.tasks.iter().filter(|t| t.effort == effort).count() == 2
    });
    let plan = |h: &Harness, tasks: &[i64]| {
        let jobs = tasks.iter().map(|task| PlanJob {
            task: TaskId(*task),
            area: "core".into(),
            after: Vec::new(),
        });
        h.call(Tool::Effort(EffortTool::ProposePlan(ProposePlan {
            effort,
            jobs: jobs.collect(),
            repo: None,
            size: None,
            plan: "Both.".into(),
        })))
    };
    let file = own(&h);
    let text = "[pipeline]\nlarge = [\"shape\", \"build\", \"review\", \"land\", \"try\"]\n";
    edit(&mut h, file.clone(), text, |s| {
        s.sizes[2].try_first == Some(false)
    });
    let (text, failed) = plan(&h, &[1, 2]);
    assert!(failed && text.contains("put `try` before `land`"), "{text}");
    edit(&mut h, file, "", |s| s.sizes[2].try_first.is_none());
    let (text, failed) = plan(&h, &[1, 2]);
    assert!(!failed, "{text}");
    let size = |s: &Snapshot| {
        let build = effort_named(s, "big").unwrap().build.clone();
        build.map(|b| (b.jobs.len(), b.size))
    };
    h.wait_for("the plan", |s| size(s) == Some((2, JobSize::LARGE)));
    h.send(Command::Task(TaskCommand::Archive { id: TaskId(2) }));
    h.wait_for("one job less", |s| size(s) == Some((1, JobSize::LARGE)));
    let (text, failed) = plan(&h, &[1]);
    assert!(!failed, "{text}");
    h.wait_for("the new plan", |s| size(s) == Some((1, JobSize::MEDIUM)));
}
