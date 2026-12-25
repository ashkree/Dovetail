//! `proc` against real processes, on whichever system the tests run.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

use dovetail_platform::proc;

/// A child that waits for input (`cat -`); killed and reaped on drop.
struct Waiting(Child);

impl Waiting {
    /// Returns once the child has echoed a line. `spawn` alone returns while the kernel is still
    /// setting the new program up, when its command line reads as empty.
    fn start() -> Self {
        let mut child = Command::new("cat")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start cat");
        let stdin = child.stdin.as_mut().expect("piped stdin");
        stdin.write_all(b"up\n").expect("write");
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().expect("piped stdout"))
            .read_line(&mut line)
            .expect("read");
        assert_eq!(line, "up\n");
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn end(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.end();
    }
}

#[test]
fn a_running_child_has_every_fact() {
    let child = Waiting::start();
    let pid = child.pid();

    assert!(proc::is_alive(pid).expect("alive"));
    let started = proc::start_time(pid).expect("start time").expect("runs");
    assert_eq!(proc::start_time(pid).expect("again"), Some(started));
    assert!(proc::resident_bytes(pid).expect("memory").expect("runs") > 0);
    let args = proc::command_line(pid).expect("args").expect("runs");
    assert_eq!(args.last().expect("an argument"), "-");
    let exe = proc::executable(pid).expect("exe").expect("runs");
    assert!(exe.is_absolute(), "{}", exe.display());
}

#[test]
fn lists_hold_this_process_and_its_child() {
    let child = Waiting::start();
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
    assert_eq!(own.expect("the child").1.last().expect("arg"), "-");
}

#[test]
fn an_ended_process_is_not_running_rather_than_unreadable() {
    let mut child = Waiting::start();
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
