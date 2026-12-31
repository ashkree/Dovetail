//! `dovetail project merge` and `dovetail project rename-id` (ADR 0033 points 4–6, plan M5) on
//! a scratch setup shaped like the user's ssgit: project `alpha` whose repo is an outer git repo
//! with no commits, and project `beta` whose repo is a committed repo inside it, with a slice
//! worktree in `.worktrees/` and a legacy one under the data folder. The real sequence is merge
//! `alpha` into `beta` with `--drop-repos`, then rename `beta` to `alpha`.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use common::{git, read, real_tempdir, test_paths};
use dovetail_api::task::TaskId;
use dovetail_core::db::Db;
use dovetail_core::merge_project;
use dovetail_core::paths::Paths;
use dovetail_core::project_ops::OpenElsewhere;
use dovetail_core::project_ops::ProjectOpError;
use dovetail_core::rename_id;
use dovetail_core::session::launch::claude_project_folder;
use rusqlite::Connection;

struct Setup {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: Paths,
    /// The fake Claude home every agent ran under.
    claude: PathBuf,
    inner: PathBuf,
    /// beta's slice worktree in `.worktrees/`.
    wt: PathBuf,
    /// beta's legacy worktree under its data folder.
    legacy: PathBuf,
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    fs::write(path, text).expect("write");
}

fn sql(paths: &Paths, project: &str, batch: &str) {
    drop(Db::open(paths, Some(project)).expect("state.db"));
    Connection::open(paths.state_db(project))
        .expect("open")
        .execute_batch(batch)
        .expect("seed");
}

fn setup() -> Setup {
    let dir = real_tempdir();
    let root = dir.path().to_path_buf();
    let paths = test_paths(&root);
    let claude = root.join("claude");

    // The outer repo: no commits. The inner one is committed and has a slice worktree.
    let outer = root.join("ssgit");
    fs::create_dir_all(&outer).unwrap();
    git(&outer, &["init", "-q"]);
    let inner = outer.join("projects/landing-page");
    fs::create_dir_all(&inner).unwrap();
    git(&inner, &["init", "-q"]);
    write(&inner.join("README.md"), "landing");
    git(&inner, &["add", "."]);
    git(&inner, &["commit", "-q", "-m", "init"]);
    let wt = inner.join(".worktrees/s1");
    git(
        &inner,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "dovetail/s1",
            wt.to_str().unwrap(),
        ],
    );

    let registry = Db::open(&paths, None).expect("registry");
    let alpha = registry
        .create_project(
            "alpha".into(),
            "Alpha".into(),
            None,
            None,
            Some(dovetail_core::projects::repo_at(&outer, None).expect("outer")),
        )
        .wait()
        .expect("alpha");
    let beta = registry
        .create_project(
            "beta".into(),
            "Beta".into(),
            None,
            None,
            Some(dovetail_core::projects::repo_at(&inner, None).expect("inner")),
        )
        .wait()
        .expect("beta");
    drop(registry);
    let legacy = paths.worktrees("beta").join("s2");
    git(
        &inner,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "dovetail/s2",
            legacy.to_str().unwrap(),
        ],
    );

    let home = claude.display();
    let alpha_home = paths.project_home("alpha");
    let beta_home = paths.project_home("beta");
    let alpha_t = claude_project_folder(&claude, &alpha_home).join("a.jsonl");
    let beta_t = claude_project_folder(&claude, &beta_home).join("b.jsonl");
    let s2_t = claude_project_folder(&claude, &legacy).join("s2.jsonl");
    for t in [&alpha_t, &beta_t, &s2_t] {
        write(t, "{}\n");
    }
    fs::create_dir_all(&alpha_home).unwrap();
    fs::create_dir_all(&beta_home).unwrap();
    let repo_a = alpha.repos[0].id.0;
    sql(
        &paths,
        "alpha",
        &format!(
            "INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (1, 'a-1', 'todo', 0, 1);
             INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (2, 'a-2', 'todo', 1, 1);
             INSERT INTO agents (id, kind, name, status, permission_mode, task_list_id, claude_home,
                                 transcript_path, repo_id, created_ms)
               VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto',
                       'dovetail-alpha-coordinator', '{home}', '{}', {repo_a}, 1);
             INSERT INTO agents (id, kind, name, status, permission_mode, task_id, task_list_id,
                                 claude_home, repo_id, created_ms)
               VALUES ('slice-x', 'slice', 'x', 'idle', 'auto', 2, 'dovetail-alpha-task-2',
                       '{home}', {repo_a}, 2);
             INSERT INTO todo_items VALUES ('dovetail-alpha-task-2', '1', 'slice-x');",
            alpha_t.display()
        ),
    );
    let repo_b = beta.repos[0].id.0;
    sql(
        &paths,
        "beta",
        &format!(
            "INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (1, 'b-1', 'todo', 0, 1);
             INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (2, 'b-2', 'todo', 1, 1);
             INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (3, 'b-3', 'todo', 2, 1);
             INSERT INTO agents (id, kind, name, status, permission_mode, task_list_id, claude_home,
                                 transcript_path, created_ms)
               VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto',
                       'dovetail-beta-coordinator', '{home}', '{}', 1);
             INSERT INTO agents (id, kind, name, status, permission_mode, task_id, task_list_id,
                                 claude_home, worktree_path, branch, repo_id, created_ms)
               VALUES ('slice-s1', 'slice', 's1', 'idle', 'auto', 1, 'dovetail-beta-task-1',
                       '{home}', '{}', 'dovetail/s1', {repo_b}, 2);
             INSERT INTO agents (id, kind, name, status, permission_mode, task_id, task_list_id,
                                 claude_home, worktree_path, branch, transcript_path, repo_id, created_ms)
               VALUES ('slice-s2', 'slice', 's2', 'idle', 'auto', 3, 'dovetail-beta-task-3',
                       '{home}', '{}', 'dovetail/s2', '{}', {repo_b}, 3);
             INSERT INTO todo_items VALUES ('dovetail-beta-task-1', '1', 'slice-s1');",
            beta_t.display(),
            wt.display(),
            legacy.display(),
            s2_t.display()
        ),
    );
    for list in [
        "dovetail-alpha-coordinator",
        "dovetail-alpha-task-2",
        "dovetail-beta-coordinator",
        "dovetail-beta-task-1",
    ] {
        write(&claude.join("tasks").join(list).join("1.json"), list);
    }
    write(&paths.recipe("alpha"), "name = \"Alpha\"\n");
    write(
        &paths.recipe("beta"),
        &format!(
            "# beta's recipe\nname = \"Beta\"\n[env]\nCACHE = \"{}/cache\"\n",
            paths.project_dir("beta").display()
        ),
    );
    write(&paths.setup_state("alpha", "x").join("state.json"), "{}");
    write(&paths.setup_state("beta", "s2").join("links"), "");
    Setup {
        _dir: dir,
        root,
        paths,
        claude,
        inner,
        wt,
        legacy,
    }
}

/// Every file, folder and symlink under `root`, with its contents; SQLite's `-wal` and `-shm`
/// only with `side_files`.
fn tree(root: &Path, side_files: bool) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            // SQLite's side files come and go with any connection; the database file is compared.
            let name = rel.to_string_lossy();
            if !side_files && (name.ends_with("-wal") || name.ends_with("-shm")) {
                continue;
            }
            if meta.file_type().is_symlink() {
                out.insert(
                    rel,
                    fs::read_link(&path).unwrap().into_os_string().into_vec(),
                );
            } else if meta.is_dir() {
                out.insert(rel, Vec::new());
                todo.push(path);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    out
}

use std::os::unix::ffi::OsStringExt;

fn query<T: rusqlite::types::FromSql>(db: &Path, sql: &str) -> Vec<T> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn registered(paths: &Paths) -> Vec<String> {
    let db = Db::open(paths, None).unwrap();
    let mut ids: Vec<String> = db
        .list_projects()
        .wait()
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    ids.sort();
    ids
}

fn git_ok(dir: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn merge_with_dropped_repos_then_rename_id_keeps_everything_usable() {
    let s = setup();
    let p = &s.paths;

    // Dry run: every step printed, nothing changed.
    Db::open(p, None).unwrap().open_usage().wait().unwrap();
    let turn = |project: &str| {
        format!(
            "INSERT INTO turns (at_ms, project, agent, role, driver, model, account, \
             input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, ended) \
             VALUES (1, '{project}', 'a', 'slice', 'claude', 'm', 'default', 1, 1, 1, 1, 'ok');"
        )
    };
    Connection::open(p.usage_db())
        .unwrap()
        .execute_batch(&["alpha", "beta", "other"].map(turn).concat())
        .unwrap();
    // Both used the same feature on the same day.
    Connection::open(p.usage_db())
        .unwrap()
        .execute_batch(
            "INSERT INTO features VALUES ('d', 'alpha', 'tool', 'x', 2), ('d', 'beta', 'tool', 'x', 3);
             INSERT INTO problems (at_ms, project, kind) VALUES (1, 'alpha', 'crashed');",
        )
        .unwrap();
    let used = || {
        let sql =
            "SELECT project || ' ' || count FROM features UNION ALL SELECT project FROM problems";
        query::<String>(&p.usage_db(), sql)
    };
    let usage = || query::<String>(&p.usage_db(), "SELECT project FROM turns ORDER BY id");
    // Ideas in Dovetail's own folders, which goes for alpha.
    let (from, into) = (p.project_dir("alpha"), p.project_dir("beta"));
    write(&from.join("ideas/undo.md"), "alpha's undo");
    write(&from.join("product.md"), "alpha's product");
    write(&into.join("ideas/undo.md"), "beta's undo");
    write(&into.join("product.md"), "beta's product");
    sql(
        p,
        "alpha",
        &format!(
            "INSERT INTO ideas (title, words, file, created_ms) VALUES ('Undo', 'undo', '{}', 1);",
            from.join("ideas/undo.md").display()
        ),
    );
    let before = tree(&s.root, true);
    let plan = merge_project::plan_merge(p, "alpha", "beta", true).unwrap();
    let text = plan.describe().join("\n");
    assert!(text.contains("tasks: 2 imported"), "{text}");
    assert!(text.contains("#1 -> #4, #2 -> #5"), "{text}");
    assert!(text.contains("detach repo ssgit"), "{text}");
    assert!(text.contains(&format!("delete {}", p.project_dir("alpha").display())));
    assert!(
        text.contains("dovetail-beta-merged-alpha-coordinator"),
        "{text}"
    );
    assert_eq!(tree(&s.root, true), before, "a merge plan changes nothing");

    let done = merge_project::apply_merge(p, &plan).unwrap();
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert_eq!(
        done.report.tasks,
        vec![(TaskId(1), TaskId(4)), (TaskId(2), TaskId(5))]
    );
    let tasks = done
        .report
        .tables
        .iter()
        .find(|t| t.table == "tasks")
        .unwrap();
    assert_eq!((tasks.source, tasks.imported), (2, 2));
    let kept = into.join("ideas/alpha/undo.md");
    for (file, says) in [
        (kept.clone(), "alpha's undo"),
        (into.join("product-alpha.md"), "alpha's product"),
        (into.join("ideas/undo.md"), "beta's undo"),
        (into.join("product.md"), "beta's product"),
    ] {
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            says,
            "{}",
            file.display()
        );
    }
    let stored = query::<String>(&p.state_db("beta"), "SELECT file FROM ideas");
    assert_eq!(stored, [kept.display().to_string()]);
    // alpha is gone: registry row, recipe, data folder, setup state.
    assert_eq!(registered(p), vec!["beta"]);
    assert_eq!(done.project.repos.len(), 1, "alpha's repo is detached");
    assert_eq!(usage(), ["beta", "beta", "other"], "alpha's usage came too");
    assert_eq!(used(), ["beta 5", "beta"]);
    for gone in [
        p.recipe("alpha"),
        p.project_dir("alpha"),
        p.setup_root("alpha"),
    ] {
        assert!(!gone.exists(), "{} still there", gone.display());
    }
    assert!(
        s.root.join("ssgit/.git").exists(),
        "the outer repo's folder is untouched"
    );
    let db = p.state_db("beta");
    assert_eq!(
        query::<String>(&db, "SELECT title FROM tasks ORDER BY id").len(),
        5
    );
    assert_eq!(
        query::<Option<i64>>(&db, "SELECT repo_id FROM agents WHERE id LIKE 'alpha.%'"),
        vec![None, None],
        "no imported agent points at a dropped repo"
    );
    assert_eq!(
        query::<String>(
            &db,
            "SELECT task_list_id FROM agents WHERE id LIKE 'alpha.%' ORDER BY id"
        ),
        vec![
            "dovetail-beta-merged-alpha-coordinator",
            "dovetail-beta-task-5"
        ]
    );
    let tasks_dir = s.claude.join("tasks");
    assert!(!tasks_dir.join("dovetail-alpha-coordinator").exists());
    assert_eq!(
        fs::read_to_string(tasks_dir.join("dovetail-beta-task-5/1.json")).unwrap(),
        "dovetail-alpha-task-2"
    );
    assert!(
        query::<String>(&db, "SELECT text FROM activity")
            .iter()
            .any(|t| t.contains("merged project alpha") && t.contains("#2 -> #5"))
    );

    // Rename beta to alpha. Dry run first.
    let before = tree(&s.root, true);
    let plan = rename_id::plan_rename(p, "beta", "alpha", Some("ssgit")).unwrap();
    let text = plan.describe().join("\n");
    assert!(text.contains("git worktree repair"), "{text}");
    assert!(text.contains("env.CACHE"), "{text}");
    assert_eq!(tree(&s.root, true), before, "a rename plan changes nothing");

    let done = rename_id::apply_rename(p, &plan).unwrap();
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert_eq!(registered(p), vec!["alpha"]);
    assert_eq!(done.project.name, "ssgit");
    assert_eq!(done.project.repos[0].path, s.inner);
    assert_eq!(usage(), ["alpha", "alpha", "other"]);
    assert_eq!(used(), ["alpha 5", "alpha"]);
    assert!(!p.project_dir("beta").exists() && p.state_db("alpha").is_file());
    assert!(!p.recipe("beta").exists());
    let recipe = fs::read_to_string(p.recipe("alpha")).unwrap();
    assert!(
        recipe.starts_with("# beta's recipe\nname = \"ssgit\"\n"),
        "{recipe}"
    );
    assert!(recipe.contains(&format!("{}/cache", p.project_dir("alpha").display())));
    assert!(p.setup_state("alpha", "s2").exists());

    // Both worktrees work.
    let legacy = p.worktrees("alpha").join("s2");
    assert!(
        git_ok(&s.wt) && git_ok(&legacy),
        "worktrees usable after the rename"
    );
    assert!(!s.legacy.exists());
    let db = p.state_db("alpha");
    assert_eq!(
        query::<String>(
            &db,
            "SELECT worktree_path FROM agents WHERE id = 'slice-s2'"
        ),
        vec![legacy.display().to_string()]
    );
    // Claude Code state followed: the coordinator's home and the legacy worktree.
    let coord = claude_project_folder(&s.claude, &p.project_home("alpha"));
    assert!(coord.join("b.jsonl").is_file());
    assert_eq!(
        query::<String>(
            &db,
            "SELECT transcript_path FROM agents WHERE id IN ('coordinator', 'slice-s2') ORDER BY id"
        ),
        vec![
            coord.join("b.jsonl").display().to_string(),
            claude_project_folder(&s.claude, &legacy)
                .join("s2.jsonl")
                .display()
                .to_string()
        ]
    );
    // Task lists renamed in state.db and on disk.
    let lists = query::<String>(
        &db,
        "SELECT task_list_id FROM agents UNION ALL SELECT list_id FROM todo_items",
    );
    assert!(
        lists.iter().all(|l| l.starts_with("dovetail-alpha-")),
        "{lists:?}"
    );
    assert!(lists.contains(&"dovetail-alpha-merged-alpha-coordinator".to_owned()));
    for list in [
        "dovetail-alpha-coordinator",
        "dovetail-alpha-task-1",
        "dovetail-alpha-task-5",
    ] {
        assert!(tasks_dir.join(list).is_dir(), "{list}");
    }
    assert!(!tasks_dir.join("dovetail-beta-task-1").exists());
}

#[test]
fn a_failed_state_merge_leaves_both_projects_as_they_were() {
    let s = setup();
    let p = &s.paths;
    let plan = merge_project::plan_merge(p, "alpha", "beta", true).unwrap();
    Connection::open(p.state_db("beta"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_merge BEFORE INSERT ON tasks \
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    let before = tree(&s.root, false);
    let err = merge_project::apply_merge(p, &plan).unwrap_err();
    assert!(matches!(err, ProjectOpError::Merge(_)), "{err}");
    assert_eq!(tree(&s.root, false), before, "nothing changed");
    assert_eq!(registered(p), vec!["alpha", "beta"]);
}

#[test]
fn repos_move_with_the_merge_unless_their_names_clash() {
    let s = setup();
    let p = &s.paths;
    let plan = merge_project::plan_merge(p, "alpha", "beta", false).unwrap();
    assert!(plan.describe().join("\n").contains("move repo ssgit"));
    let done = merge_project::apply_merge(p, &plan).unwrap();
    let names: Vec<&str> = done.project.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        query::<Option<i64>>(
            &p.state_db("beta"),
            "SELECT repo_id FROM agents WHERE id LIKE 'alpha.%'"
        )
        .iter()
        .all(Option::is_some),
        "imported agents keep the ids of the repos that came along"
    );
}

#[test]
fn merge_and_rename_refuse_what_they_cannot_do() {
    let s = setup();
    let p = &s.paths;
    let err = |r: Result<rename_id::RenamePlan, ProjectOpError>| r.unwrap_err();
    assert!(matches!(
        err(rename_id::plan_rename(p, "beta", "alpha", None)),
        ProjectOpError::Taken(_)
    ));
    assert!(matches!(
        err(rename_id::plan_rename(p, "beta", "tangents", None)),
        ProjectOpError::Taken(_)
    ));
    assert!(matches!(
        err(rename_id::plan_rename(p, "beta", "Not An Id", None)),
        ProjectOpError::InvalidId(_)
    ));
    assert!(matches!(
        merge_project::plan_merge(p, "beta", "beta", true).unwrap_err(),
        ProjectOpError::SameProject(_)
    ));
    // beta has a worktree under its data folder, which a merge would delete.
    assert!(matches!(
        merge_project::plan_merge(p, "beta", "alpha", true).unwrap_err(),
        ProjectOpError::LegacyWorktrees { .. }
    ));
    // An app open on either project.
    fs::create_dir_all(&p.runtime).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(p.socket("alpha")).unwrap();
    assert!(matches!(
        merge_project::plan_merge(p, "alpha", "beta", true).unwrap_err(),
        ProjectOpError::Open(OpenElsewhere(id)) if id == "alpha"
    ));
    assert!(matches!(
        err(rename_id::plan_rename(p, "alpha", "gamma", None)),
        ProjectOpError::Open(_)
    ));
}

#[test]
fn a_project_is_not_merged_twice() {
    let s = setup();
    let p = &s.paths;
    // Put alpha back after a merge: same id, so its agents would be imported a second time.
    let plan = merge_project::plan_merge(p, "alpha", "beta", true).unwrap();
    merge_project::apply_merge(p, &plan).unwrap();
    let registry = Db::open(p, None).unwrap();
    registry
        .create_project("alpha".into(), "Alpha".into(), None, None, None)
        .wait()
        .unwrap();
    drop(registry);
    assert!(matches!(
        merge_project::plan_merge(p, "alpha", "beta", true).unwrap_err(),
        ProjectOpError::AlreadyMerged { .. }
    ));
}

#[test]
fn set_dir_and_rename_repo_refuse_what_they_cannot_do() {
    use dovetail_core::{rename_repo, working_dir};
    let s = setup();
    let p = &s.paths;
    let taken = s.root.join("company");
    let plan = working_dir::plan_working_dir(p, "alpha", Some(&taken)).unwrap();
    assert!(plan.create, "a missing folder is created");
    assert!(!taken.exists(), "not by the plan");
    working_dir::apply_working_dir(p, &plan).unwrap();
    assert!(taken.is_dir());
    // One working directory per project.
    assert!(matches!(
        working_dir::plan_working_dir(p, "beta", Some(&taken)).unwrap_err(),
        ProjectOpError::Db(_)
    ));
    // Cleared, the coordinator goes back to the data folder.
    let plan = working_dir::plan_working_dir(p, "alpha", None).unwrap();
    assert_eq!(plan.home.new, p.project_home("alpha"));
    let done = working_dir::apply_working_dir(p, &plan).unwrap();
    assert_eq!(done.project.working_dir, None);

    // beta's repo is called `landing-page` (its folder); alpha's `ssgit`.
    assert!(matches!(
        rename_repo::plan_rename_repo(p, "beta", "nope", "x").unwrap_err(),
        ProjectOpError::Db(_)
    ));
    assert!(matches!(
        rename_repo::plan_rename_repo(p, "beta", "landing-page", "--").unwrap_err(),
        ProjectOpError::Project(_)
    ));
    let plan = rename_repo::plan_rename_repo(p, "beta", "landing-page", "Site").unwrap();
    assert_eq!(plan.new, "site", "names are kebab case");
    fs::create_dir_all(&p.runtime).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(p.socket("beta")).unwrap();
    assert!(matches!(
        rename_repo::plan_rename_repo(p, "beta", "landing-page", "site").unwrap_err(),
        ProjectOpError::Open(_)
    ));
    assert!(matches!(
        working_dir::plan_working_dir(p, "beta", Some(&taken)).unwrap_err(),
        ProjectOpError::Open(_)
    ));
}

/// beta's coordinator has Claude Code memory in its data folder; the working directory is set to
/// a new folder whose memory is empty, or already has its own `MEMORY.md` (`clash`).
fn set_dir_with_memory(
    clash: bool,
) -> (Setup, PathBuf, dovetail_core::working_dir::WorkingDirDone) {
    use dovetail_core::working_dir;
    let s = setup();
    let p = &s.paths;
    let old_memory = claude_project_folder(&s.claude, &p.project_home("beta")).join("memory");
    write(&old_memory.join("MEMORY.md"), "old index");
    write(&old_memory.join("hosting.md"), "Cloudflare");
    let company = s.root.join("company-b");
    fs::create_dir_all(&company).unwrap();
    let company = company.canonicalize().unwrap();
    let new_memory = claude_project_folder(&s.claude, &company).join("memory");
    if clash {
        write(&new_memory.join("MEMORY.md"), "new index");
    }
    let plan = working_dir::plan_working_dir(p, "beta", Some(&company)).unwrap();
    let line = format!(
        "4. copy coordinator memory: 2 note(s) from {} to {}",
        old_memory.display(),
        new_memory.display()
    );
    assert!(
        plan.describe().iter().any(|l| l.starts_with(&line)),
        "{:?}",
        plan.describe()
    );
    assert!(!new_memory.join("hosting.md").exists(), "not by the plan");
    let done = working_dir::apply_working_dir(p, &plan).unwrap();
    // The old memory stays with the old session.
    assert_eq!(read(&old_memory.join("hosting.md")), "Cloudflare");
    assert_eq!(read(&new_memory.join("hosting.md")), "Cloudflare");
    (s, new_memory, done)
}

#[test]
fn set_dir_copies_the_coordinators_memory_to_its_new_folder() {
    let (_s, new_memory, done) = set_dir_with_memory(false);
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert_eq!(done.memory_copied, 2);
    assert_eq!(read(&new_memory.join("MEMORY.md")), "old index");
}

#[test]
fn set_dir_keeps_a_memory_file_the_new_folder_has_and_names_it() {
    let (_s, new_memory, done) = set_dir_with_memory(true);
    assert_eq!(done.memory_copied, 1);
    assert_eq!(read(&new_memory.join("MEMORY.md")), "new index");
    assert_eq!(done.problems.len(), 1, "{:?}", done.problems);
    assert!(
        done.problems[0].contains("MEMORY.md"),
        "{:?}",
        done.problems
    );
}
