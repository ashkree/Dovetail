//! `proc` against real processes, on whichever system the tests run.

use std::process::{Child, Command, Stdio};

use dovetail_platform::proc;

/// A child that sleeps; killed and reaped on drop.
struct Sleeper(Child);

impl Sleeper {
    fn start() -> Self {
        Self(
            Command::new("sleep")
                .arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .expect("start sleep"),
        )
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        self.end();
    }
}

#[test]
fn a_running_child_has_every_fact() {
    let child = Sleeper::start();
    let pid = child.pid();

    assert!(proc::is_alive(pid).expect("alive"));
    let started = proc::start_time(pid).expect("start time").expect("runs");
    assert_eq!(proc::start_time(pid).expect("again"), Some(started));
    assert!(proc::resident_bytes(pid).expect("memory").expect("runs") > 0);
    let args = proc::command_line(pid).expect("args").expect("runs");
    assert_eq!(args.last().expect("an argument"), "60");
    let exe = proc::executable(pid).expect("exe").expect("runs");
    assert!(exe.is_absolute(), "{}", exe.display());
}

#[test]
fn lists_hold_this_process_and_its_child() {
    let child = Sleeper::start();
    let (me, pid) = (std::process::id(), child.pid());

    let table = proc::table().expect("table");
    let row = |pid| table.iter().find(|p| p.pid == pid).expect("a row");
    assert_eq!(row(pid).parent, me);
    assert!(row(pid).resident_bytes.expect("memory") > 0);
    assert!(row(me).resident_bytes.expect("memory") > 0);

    let real = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .expect("own path");
    assert!(proc::executables().expect("exes").contains(&(me, real)));

    let lines = proc::command_lines().expect("command lines");
    let own = lines.known.iter().find(|(p, _)| *p == pid);
    assert_eq!(own.expect("the child").1.last().expect("arg"), "60");
}

#[test]
fn an_ended_process_is_not_running_rather_than_unreadable() {
    let mut child = Sleeper::start();
    let pid = child.pid();
    child.end();

    assert!(!proc::is_alive(pid).expect("alive"));
    assert_eq!(proc::start_time(pid).expect("start time"), None);
    assert_eq!(proc::executable(pid).expect("exe"), None);
    assert_eq!(proc::command_line(pid).expect("args"), None);
    assert_eq!(proc::resident_bytes(pid).expect("memory"), None);
}

/// Pid 1 belongs to root: some facts are hidden, but it must never look ended.
#[test]
fn another_users_process_never_looks_ended() {
    assert!(proc::is_alive(1).expect("alive"));
    assert!(!matches!(proc::start_time(1), Ok(None)));
    assert!(!matches!(proc::command_line(1), Ok(None)));
    assert!(!matches!(proc::executable(1), Ok(None)));
}
