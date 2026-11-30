//! The user's ssgit sequence end to end (plan `project-move-and-merge.md` M6), on scratch data
//! only: a temp `$HOME` with `~/Documents/ssgit` (an outer git repo with no commits, project
//! `ssgit`) and `~/Documents/ssgit/projects/landing-page` (committed, with a remote and a slice
//! worktree in `.worktrees/`), registered as project `ssgit-landing-page` at the symlink
//! `~/Documents/ssgit-landing-page` it was moved away from. A fake Claude home holds the
//! sessions' folders and a `.claude.json`.
//!
//! The real `dovetail` binary runs each step with the `DOVETAIL_*` dirs, `HOME` and `TMPDIR`
//! pointed into the temp dir, first with `--dry-run` (the scratch tree must not change by a byte)
//! and then for real:
//! 1. `project merge ssgit ssgit-landing-page --drop-repos`
//! 2. `project rename-id ssgit-landing-page ssgit --name ssgit`
//! 3. `project set-dir ssgit ~/Documents/ssgit`
//! 4. `project move ssgit ~/Documents/ssgit/projects/landing-page --remove-link`
//! 5. `project rename-repo ssgit ssgit-landing-page landing-page`
//!
//! Step 6, opening `dovetail` in `~/Documents/ssgit`, is checked with `projects::locate`. Each dry
//! run's output is printed between `=== dry run:` markers (`scripts/try-project-move.sh`).

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use dovetail_core::db::Db;
use dovetail_core::paths::Paths;
use dovetail_core::projects::{self, Resolution};
use dovetail_core::session::launch::claude_project_folder;
use rusqlite::Connection;

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    paths: Paths,
    claude: PathBuf,
    /// `~/Documents/ssgit`, the outer repo and the company folder.
    outer: PathBuf,
    /// `~/Documents/ssgit/projects/landing-page`, where the repo is now.
    inner: PathBuf,
    /// `~/Documents/ssgit-landing-page`, the symlink at the registered path.
    link: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .status()
        .expect("git")
        .success();
    assert!(ok, "git {args:?}");
}

fn git_ok(dir: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain"])
        .output()
        .is_ok_and(|o| o.status.success())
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

fn query<T: rusqlite::types::FromSql>(db: &Path, sql: &str) -> Vec<T> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let docs = home.join("Documents");
    let paths = Paths {
        data: root.join("dovetail/data"),
        config: root.join("dovetail/config"),
        state: root.join("dovetail/state"),
        runtime: root.join("dovetail/run"),
    };
    fs::create_dir_all(root.join("tmp")).unwrap();
    let claude = home.join(".claude");

    // landing-page as it was registered, before the user moved it: ~/Documents/ssgit-landing-page.
    let link = docs.join("ssgit-landing-page");
    fs::create_dir_all(&link).unwrap();
    git(&link, &["init", "-q", "-b", "main"]);
    write(&link.join("README.md"), "landing page\n");
    git(&link, &["add", "."]);
    git(&link, &["commit", "-q", "-m", "init"]);
    git(
        &link,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:ssgit/landing-page.git",
        ],
    );
    let registry = Db::open(&paths, None).expect("registry");
    let landing = registry
        .create_project(
            "ssgit-landing-page".into(),
            "ssgit-landing-page".into(),
            None,
            None,
            Some(projects::repo_at(&link, None).expect("landing-page")),
        )
        .wait()
        .expect("ssgit-landing-page");
    let old_wt = link.join(".worktrees/hero");
    git(
        &link,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "dovetail/hero",
            old_wt.to_str().unwrap(),
        ],
    );
    // The worktree's recorded symlink (from the recipe), pointing into the main checkout.
    std::os::unix::fs::symlink(link.join("README.md"), old_wt.join("shared.md")).unwrap();
    write(
        &paths
            .setup_state("ssgit-landing-page", "hero")
            .join("links"),
        "shared.md\n",
    );

    // The user's move: into the company folder, a symlink left behind.
    let outer = docs.join("ssgit");
    fs::create_dir_all(outer.join("projects")).unwrap();
    git(&outer, &["init", "-q"]);
    write(
        &outer.join("research/notes.md"),
        "old research, left alone\n",
    );
    let inner = outer.join("projects/landing-page");
    fs::rename(&link, &inner).unwrap();
    std::os::unix::fs::symlink(&inner, &link).unwrap();
    let ssgit = registry
        .create_project(
            "ssgit".into(),
            "ssgit".into(),
            None,
            None,
            Some(projects::repo_at(&outer, None).expect("outer")),
        )
        .wait()
        .expect("ssgit");
    drop(registry);

    // Sessions: each coordinator ran in its data folder's home/, the slice in its worktree.
    let home_s = paths.project_home("ssgit");
    let home_l = paths.project_home("ssgit-landing-page");
    fs::create_dir_all(&home_s).unwrap();
    fs::create_dir_all(&home_l).unwrap();
    let t_s = claude_project_folder(&claude, &home_s).join("s-coord.jsonl");
    let t_l = claude_project_folder(&claude, &home_l).join("l-coord.jsonl");
    let t_hero = claude_project_folder(&claude, &old_wt).join("hero.jsonl");
    for t in [&t_s, &t_l, &t_hero] {
        write(t, "{}\n");
    }
    write(
        &claude_project_folder(&claude, &old_wt).join("memory/MEMORY.md"),
        "hero memory\n",
    );
    write(
        &home.join(".claude.json"),
        &format!(
            "{{\"projects\": {{\"{}\": {{\"hasTrustDialogAccepted\": true}}, \"{}\": {{\"allowedTools\": []}}}}}}\n",
            old_wt.display(),
            home_l.display()
        ),
    );
    let c = claude.display();
    let repo_s = ssgit.repos[0].id.0;
    sql(
        &paths,
        "ssgit",
        &format!(
            "INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (1, 'pick a name', 'todo', 0, 1);
             INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES (2, 'market scan', 'done', 1, 1);
             INSERT INTO decisions (id, task_id, at_ms, author, text) VALUES (1, 2, 1, 'user', 'scan three markets');
             INSERT INTO agents (id, kind, name, status, permission_mode, session_id, task_list_id,
                                 claude_home, transcript_path, repo_id, created_ms)
               VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto', 's-coord',
                       'dovetail-ssgit-coordinator', '{c}', '{}', {repo_s}, 1);
             INSERT INTO agents (id, kind, name, parent_id, status, permission_mode, tool_use_id, created_ms)
               VALUES ('coordinator:toolu_1', 'subagent', 'researcher', 'coordinator', 'idle', 'auto', 'toolu_1', 2);
             INSERT INTO conversation_entries (id, agent_id, at_ms, kind, text) VALUES (1, 'coordinator', 1, 'user', 'scan #2');
             INSERT INTO research_rounds (id, task_id, n, opened_ms, closed_ms, brief, dir) VALUES (1, 2, 1, 1, 2, 'markets', 'rounds/01');
             INSERT INTO findings (id, task_id, round_id, n, agent_id, label, path, body, body_from, created_ms)
               VALUES (1, 2, 1, 1, 'coordinator:toolu_1', 'eu', 'rounds/01/findings/01-eu.md', 'EU is big', 'result', 1);",
            t_s.display()
        ),
    );
    let repo_l = landing.repos[0].id.0;
    let mut batch = String::new();
    for id in 1..=6 {
        batch.push_str(&format!(
            "INSERT INTO tasks (id, title, status, sort_order, effort_id) VALUES ({id}, 'lp-{id}', 'todo', {id}, 1);\n"
        ));
    }
    batch.push_str(&format!(
        "INSERT INTO decisions (id, task_id, at_ms, author, text) VALUES (1, 1, 1, 'user', 'astro');
         INSERT INTO decisions (id, task_id, at_ms, author, text) VALUES (2, 3, 2, 'coordinator', 'hero first');
         INSERT INTO agents (id, kind, name, status, permission_mode, session_id, task_list_id,
                             claude_home, transcript_path, created_ms)
           VALUES ('coordinator', 'coordinator', 'coordinator', 'idle', 'auto', 'l-coord',
                   'dovetail-ssgit-landing-page-coordinator', '{c}', '{}', 1);
         INSERT INTO agents (id, kind, name, status, permission_mode, session_id, task_id, task_list_id,
                             claude_home, worktree_path, branch, transcript_path, repo_id, created_ms)
           VALUES ('slice-hero', 'slice', 'hero', 'idle', 'auto', 'hero', 3,
                   'dovetail-ssgit-landing-page-task-3', '{c}', '{}', 'dovetail/hero', '{}', {repo_l}, 2);
         INSERT INTO slice_queue (id, task_id, name, brief, created_ms, repo)
           VALUES (1, 4, 'footer', 'build the footer', 1, 'ssgit-landing-page');
         INSERT INTO research_rounds (id, task_id, n, opened_ms, brief, dir) VALUES (1, 1, 1, 1, 'frameworks', 'rounds/01');
         INSERT INTO findings (id, task_id, round_id, n, agent_id, label, path, body, body_from, created_ms)
           VALUES (1, 1, 1, 1, 'coordinator', 'astro', 'rounds/01/findings/01-astro.md', 'astro is fast', 'result', 1);",
        t_l.display(),
        old_wt.display(),
        t_hero.display()
    ));
    sql(&paths, "ssgit-landing-page", &batch);
    for list in [
        "dovetail-ssgit-coordinator",
        "dovetail-ssgit-landing-page-coordinator",
        "dovetail-ssgit-landing-page-task-3",
    ] {
        write(&claude.join("tasks").join(list).join("1.json"), list);
    }
    write(
        &paths.recipe("ssgit"),
        "name = \"ssgit\"\nresearch_dir = \"research\"\n",
    );
    write(
        &paths.recipe("ssgit-landing-page"),
        &format!(
            "# landing-page's recipe\nname = \"ssgit-landing-page\"\n\
             [repos.ssgit-landing-page] # the site\nsetup = [\"npm ci\"]\n\
             [repos.ssgit-landing-page.env]\nSITE = \"{}/dist\"\n",
            link.display()
        ),
    );
    write(
        &paths.handoff("ssgit-landing-page"),
        "## Handoff\n\nHero section is next.\n",
    );
    World {
        _dir: dir,
        root,
        home,
        paths,
        claude,
        outer,
        inner,
        link,
    }
}

/// Every file, folder and symlink under `root` with its contents, without SQLite's side files
/// (they come and go with any connection; the database file itself is compared).
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            let name = rel.to_string_lossy();
            if name.ends_with("-wal") || name.ends_with("-shm") {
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

/// The scratch tree a step may change: `$HOME` and Dovetail's dirs (not `TMPDIR`, where plans
/// copy the databases).
fn snapshot(w: &World) -> (BTreeMap<PathBuf, Vec<u8>>, BTreeMap<PathBuf, Vec<u8>>) {
    (tree(&w.home), tree(&w.root.join("dovetail")))
}

/// Runs `dovetail <args>` on the scratch world; its stdout, or a panic with both streams.
fn dovetail(w: &World, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_dovetail"))
        .args(args)
        .env("HOME", &w.home)
        .env("TMPDIR", w.root.join("tmp"))
        .env("DOVETAIL_DATA_DIR", &w.paths.data)
        .env("DOVETAIL_CONFIG_DIR", &w.paths.config)
        .env("DOVETAIL_STATE_DIR", &w.paths.state)
        .env("DOVETAIL_RUNTIME_DIR", &w.paths.runtime)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run dovetail");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "dovetail {args:?} failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    stdout
}

/// One step: the dry run (printed, and changing nothing), then the real run.
fn step(w: &World, n: usize, args: &[&str]) -> (String, String) {
    let before = snapshot(w);
    let mut dry: Vec<&str> = args.to_vec();
    dry.push("--dry-run");
    let shown = format!("dovetail {}", dry.join(" ")).replace(&w.home.display().to_string(), "~");
    let planned = dovetail(w, &dry);
    println!(
        "=== dry run: step {n}: {shown}\n{}=== end\n",
        planned.replace(&w.root.display().to_string(), "<scratch>")
    );
    assert!(
        planned.contains("dry run: nothing was changed"),
        "{planned}"
    );
    assert!(snapshot(w) == before, "step {n}'s dry run changed files");
    let done = dovetail(w, args);
    println!(
        "--- step {n} ran:\n{}",
        done.replace(&w.root.display().to_string(), "<scratch>")
    );
    (planned, done)
}

#[test]
fn the_ssgit_sequence_folds_landing_page_into_its_company_folder() {
    let w = world();
    let p = &w.paths;

    // 1. Merge the research-ish ssgit into the big project, dropping the outer repo.
    let (plan, _) = step(
        &w,
        1,
        &[
            "project",
            "merge",
            "ssgit",
            "ssgit-landing-page",
            "--drop-repos",
        ],
    );
    assert!(plan.contains("tasks: 2 imported"), "{plan}");
    assert!(plan.contains("#1 -> #7, #2 -> #8"), "{plan}");
    assert!(plan.contains("detach repo ssgit"), "{plan}");

    // 2. The merged project takes ssgit's id and name.
    let (plan, _) = step(
        &w,
        2,
        &[
            "project",
            "rename-id",
            "ssgit-landing-page",
            "ssgit",
            "--name",
            "ssgit",
        ],
    );
    assert!(
        plan.contains("project ssgit-landing-page becomes ssgit"),
        "{plan}"
    );

    // 3. The company folder becomes its working directory (`~` as typed in a form).
    let (plan, done) = step(&w, 3, &["project", "set-dir", "ssgit", "~/Documents/ssgit"]);
    assert!(plan.contains("starts fresh in"), "{plan}");
    assert!(done.contains("the coordinator starts fresh"), "{done}");

    // 4. The repo is re-pointed from the symlink to the real folder; the symlink goes.
    let (plan, done) = step(
        &w,
        4,
        &[
            "project",
            "move",
            "ssgit",
            "~/Documents/ssgit/projects/landing-page",
            "--remove-link",
        ],
    );
    assert!(plan.contains("repair worktree"), "{plan}");
    assert!(done.contains("removed the symlink"), "{done}");

    // 5. The repo gets its folder's name.
    let (plan, _) = step(
        &w,
        5,
        &[
            "project",
            "rename-repo",
            "ssgit",
            "ssgit-landing-page",
            "landing-page",
        ],
    );
    assert!(plan.contains("1 row(s)"), "{plan}");

    // 6. `dovetail` opened in ~/Documents/ssgit finds project ssgit.
    let registry = Db::open(p, None).unwrap();
    let Resolution::Registered(project) = projects::locate(&registry, &w.outer).unwrap() else {
        panic!("~/Documents/ssgit is not a registered project");
    };
    let ids: Vec<String> = registry
        .list_projects()
        .wait()
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    drop(registry);
    assert_eq!(ids, ["ssgit"], "one project is left");
    assert_eq!(
        (project.id.as_str(), project.name.as_str()),
        ("ssgit", "ssgit")
    );
    assert_eq!(project.working_dir.as_deref(), Some(w.outer.as_path()));
    let repos: Vec<(&str, &Path)> = project
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.path.as_path()))
        .collect();
    assert_eq!(repos, [("landing-page", w.inner.as_path())]);
    assert!(
        fs::symlink_metadata(&w.link).is_err(),
        "the old symlink is removed"
    );
    assert!(
        w.outer.join("research/notes.md").is_file(),
        "the old research folder is untouched"
    );

    // Every task, with ssgit's renumbered after landing-page's.
    let db = p.state_db("ssgit");
    assert_eq!(
        query::<String>(&db, "SELECT title FROM tasks ORDER BY id"),
        [
            "lp-1",
            "lp-2",
            "lp-3",
            "lp-4",
            "lp-5",
            "lp-6",
            "pick a name",
            "market scan"
        ]
    );
    assert_eq!(
        query::<i64>(&db, "SELECT task_id FROM decisions ORDER BY id"),
        [1, 3, 8]
    );
    assert_eq!(
        query::<String>(&db, "SELECT repo FROM slice_queue"),
        ["landing-page"]
    );

    // The worktree works from the real path, and the stored paths follow it.
    let wt = w.inner.join(".worktrees/hero");
    assert!(git_ok(&wt), "git status works in the worktree");
    assert_eq!(
        query::<String>(
            &db,
            "SELECT worktree_path FROM agents WHERE id = 'slice-hero'"
        ),
        [wt.display().to_string()]
    );
    assert_eq!(
        fs::read_link(wt.join("shared.md")).unwrap(),
        w.inner.join("README.md")
    );

    // Claude Code's folders were carried: the slice's to its real worktree path (memory too),
    // its .claude.json entry copied.
    let hero = claude_project_folder(&w.claude, &wt);
    assert!(hero.join("hero.jsonl").is_file() && hero.join("memory/MEMORY.md").is_file());
    assert_eq!(
        query::<String>(
            &db,
            "SELECT transcript_path FROM agents WHERE id = 'slice-hero'"
        ),
        [hero.join("hero.jsonl").display().to_string()]
    );
    let json = fs::read_to_string(w.home.join(".claude.json")).unwrap();
    assert!(json.contains(&format!("\"{}\"", wt.display())), "{json}");
    // The coordinator's folder followed the id rename; it then starts fresh in the company
    // folder, seeded with the handoff (held for its next start).
    assert!(
        claude_project_folder(&w.claude, &p.project_home("ssgit"))
            .join("l-coord.jsonl")
            .is_file()
    );
    assert_eq!(
        query::<Option<String>>(
            &db,
            "SELECT transcript_path FROM agents WHERE id = 'coordinator'"
        ),
        [None]
    );
    let notes = query::<String>(&db, "SELECT text FROM coordinator_notes ORDER BY id");
    assert!(
        notes
            .iter()
            .any(|n| n.contains(&format!("in `{}`", w.outer.display()))
                && n.contains("Hero section is next.")),
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("`landing-page`")),
        "{notes:?}"
    );
    // Old ssgit's coordinator is archived in the merged project.
    assert_eq!(
        query::<String>(
            &db,
            "SELECT id FROM agents WHERE id LIKE 'ssgit.%' ORDER BY id"
        ),
        ["ssgit.coordinator", "ssgit.coordinator:toolu_1"]
    );

    // Research is rebuilt into the company folder's .dovetail/, which git ignores.
    let research = w.outer.join(".dovetail/research");
    let files = tree(&research);
    assert!(
        files
            .keys()
            .any(|f| f.to_string_lossy().contains("01-astro"))
            && files.keys().any(|f| f.to_string_lossy().contains("01-eu")),
        "{:?}",
        files.keys().collect::<Vec<_>>()
    );
    let exclude = fs::read_to_string(w.outer.join(".git/info/exclude")).unwrap();
    assert!(
        exclude.lines().any(|l| l.trim() == ".dovetail/"),
        "{exclude}"
    );

    // The recipe followed: one file, the repo's tables renamed, its path rewritten.
    assert!(!p.recipe("ssgit-landing-page").exists());
    let recipe = fs::read_to_string(p.recipe("ssgit")).unwrap();
    assert!(
        recipe.starts_with(
            "# landing-page's recipe\nname = \"ssgit\"\n[repos.landing-page] # the site\n"
        ),
        "{recipe}"
    );
    assert!(recipe.contains("[repos.landing-page.env]"), "{recipe}");
    assert!(
        recipe.contains(&format!("SITE = \"{}/dist\"", w.inner.display())),
        "{recipe}"
    );
    // Task lists carry the new id.
    for list in ["dovetail-ssgit-coordinator", "dovetail-ssgit-task-3"] {
        assert!(w.claude.join("tasks").join(list).is_dir(), "{list}");
    }
}

/// `project move --dry-run` plans against copies of the databases (as merge and rename do): a
/// project whose `state.db` is missing, or there but not yet migrated (empty), is left byte for
/// byte as it was; neither is created nor migrated.
#[test]
fn a_move_dry_run_creates_and_migrates_nothing() {
    for state in [None, Some(Vec::<u8>::new())] {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let paths = Paths {
            data: root.join("dovetail/data"),
            config: root.join("dovetail/config"),
            state: root.join("dovetail/state"),
            runtime: root.join("dovetail/run"),
        };
        fs::create_dir_all(root.join("tmp")).unwrap();
        let old = home.join("old");
        fs::create_dir_all(&old).unwrap();
        git(&old, &["init", "-q", "-b", "main"]);
        write(&old.join("README.md"), "repo\n");
        git(&old, &["add", "."]);
        git(&old, &["commit", "-q", "-m", "init"]);
        let registry = Db::open(&paths, None).expect("registry");
        registry
            .create_project(
                "p".into(),
                "p".into(),
                None,
                None,
                Some(projects::repo_at(&old, None).expect("repo")),
            )
            .wait()
            .expect("project p");
        drop(registry);
        if let Some(bytes) = &state {
            fs::create_dir_all(paths.state_db("p").parent().unwrap()).unwrap();
            fs::write(paths.state_db("p"), bytes).unwrap();
        }
        let new = home.join("new");
        fs::rename(&old, &new).unwrap();
        let w = World {
            _dir: dir,
            root,
            claude: home.join(".claude"),
            home,
            paths,
            outer: new.clone(),
            inner: new,
            link: old,
        };
        let before = snapshot(&w);
        let planned = dovetail(&w, &["project", "move", "p", "~/new", "--dry-run"]);
        assert!(
            planned.contains("dry run: nothing was changed"),
            "{planned}"
        );
        assert!(
            snapshot(&w) == before,
            "the dry run changed files (state.db {state:?})"
        );
        assert_eq!(w.paths.state_db("p").exists(), state.is_some());
    }
}

/// helix's next step (after ssgit): its working directory `~/Documents/helix` is a plain folder,
/// and its repo `projects/helix-v2` sits inside it. `project add-repo` registers the inner repo by
/// itself; the dry run changes nothing.
#[test]
fn add_repo_registers_a_repo_nested_in_a_plain_working_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let paths = Paths {
        data: root.join("dovetail/data"),
        config: root.join("dovetail/config"),
        state: root.join("dovetail/state"),
        runtime: root.join("dovetail/run"),
    };
    fs::create_dir_all(root.join("tmp")).unwrap();
    let company = home.join("Documents/helix");
    let repo = company.join("projects/helix-v2");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo.join("README.md"), "helix\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example/helix.git",
        ],
    );
    let registry = Db::open(&paths, None).expect("registry");
    registry
        .create_project(
            "helix".into(),
            "helix".into(),
            None,
            Some(company.clone()),
            None,
        )
        .wait()
        .expect("helix");
    drop(registry);
    let w = World {
        _dir: dir,
        root,
        claude: home.join(".claude"),
        home,
        paths,
        outer: company.clone(),
        inner: repo.clone(),
        link: company.join("gone"),
    };
    let (planned, done) = step(
        &w,
        1,
        &[
            "project",
            "add-repo",
            "helix",
            "~/Documents/helix/projects/helix-v2",
        ],
    );
    assert!(
        planned.contains("add repo helix-v2 to project helix"),
        "{planned}"
    );
    assert!(
        planned.contains("1 root commit(s), 1 remote(s)"),
        "{planned}"
    );
    assert!(
        done.contains("project helix now has repo helix-v2"),
        "{done}"
    );
    let registry = Db::open(&w.paths, None).expect("registry");
    let helix = projects::find(&registry, "helix").expect("helix");
    assert_eq!(helix.working_dir.as_deref(), Some(company.as_path()));
    assert_eq!(
        helix
            .repos
            .iter()
            .map(|r| (r.name.as_str(), r.path.as_path()))
            .collect::<Vec<_>>(),
        [("helix-v2", repo.as_path())]
    );
}
