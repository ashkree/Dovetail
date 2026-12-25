//! When a session's turn counts as running (task #62): scripted stream sequences through the
//! real session code, each ending with the coordinator idle in the snapshot and in `state.db`.
//!
//! The Helix case (2026-12-21): interrupted mid-turn with a message queued, after OOM kills of
//! background tools, the coordinator kept showing "working" with nothing running.

mod common;

use common::*;

use std::time::{Duration, Instant};

use dovetail_api::{
    Command, Snapshot,
    agent::{AgentCommand, AgentId, AgentStatus},
};
use dovetail_core::config::Config;
use dovetail_core::session::state::TurnTimeouts;
use dovetail_driver::{FakeDriver, ReplayOptions, Sent};

/// One step of a script: a line Claude Code writes, or something Dovetail sends.
enum Step {
    /// A stream line.
    Out(String),
    /// The user's prompt.
    Prompt(&'static str),
    /// An interrupt.
    Interrupt,
    /// Check the coordinator is shown working before the next line.
    AssertWorking,
    /// Check the snapshot once the stream is quiet, before the next line.
    Check(&'static str, fn(&Snapshot) -> bool),
    /// Hold the stream this long before the next line.
    Wait(u64),
}

/// The turn timeouts of these tests: short, but well above a held step's settling time.
const TIMEOUTS: TurnTimeouts = TurnTimeouts {
    interrupt: std::time::Duration::from_millis(1500),
    background_grace: std::time::Duration::from_millis(1500),
    input_pickup: std::time::Duration::from_millis(1500),
};

fn init() -> Step {
    Step::Out(
        r#"{"type":"system","subtype":"init","session_id":"s","cwd":"/tmp","permissionMode":"auto"}"#
            .into(),
    )
}

fn state(name: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"system","subtype":"session_state_changed","state":"{name}","session_id":"s"}}"#
    ))
}

fn echo(text: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"parent_tool_use_id":null,"isReplay":true}}"#
    ))
}

fn say(id: &str, text: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"{text}"}}]}},"parent_tool_use_id":null}}"#
    ))
}

fn bash(id: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"assistant","message":{{"id":"m-{id}","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"sleep 20"}}}}]}},"parent_tool_use_id":null}}"#
    ))
}

fn tool_done(id: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}},"parent_tool_use_id":null}}"#
    ))
}

/// A subagent's assistant line (it carries the spawning tool's id).
fn subagent_says(parent: &str, id: &str, text: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"{text}"}}]}},"parent_tool_use_id":"{parent}"}}"#
    ))
}

fn result(cost: f64) -> Step {
    Step::Out(format!(
        r#"{{"type":"result","subtype":"success","is_error":false,"result":"ok","total_cost_usd":{cost}}}"#
    ))
}

fn interrupted(cost: f64) -> Step {
    Step::Out(format!(
        r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"total_cost_usd":{cost}}}"#
    ))
}

fn background(ids: &[&str]) -> Step {
    let tasks: Vec<String> = ids
        .iter()
        .map(|id| format!(r#"{{"task_id":"{id}","task_type":"local_bash","description":"x"}}"#))
        .collect();
    Step::Out(format!(
        r#"{{"type":"system","subtype":"background_tasks_changed","tasks":[{}]}}"#,
        tasks.join(",")
    ))
}

fn task_ended(id: &str, status: &str) -> Step {
    Step::Out(format!(
        r#"{{"type":"system","subtype":"task_notification","task_id":"{id}","status":"{status}","summary":"x"}}"#
    ))
}

fn coordinator(s: &Snapshot) -> AgentStatus {
    coordinator_of(s).status
}

/// Runs `steps`, then waits for the turn's last `result` (`final_cost`) and for the
/// coordinator to be idle while its session is still live; `stored_status` then reads
/// `state.db` after quitting. Each action is
/// taken while the replay is held before the next line, so the order is the script's.
fn run(steps: Vec<Step>, final_cost: f64) -> Harness {
    let mut lines = Vec::new();
    let mut pauses = Vec::new();
    for step in &steps {
        match step {
            Step::Out(line) => lines.push(line.clone()),
            // Hold before the next line (once per spot); the first prompt starts the session,
            // which needs no hold for the lines after it to come in order.
            _ if lines.is_empty() || pauses.last() == Some(&lines.len()) => {}
            _ => pauses.push(lines.len()),
        }
    }
    // The fake session exits once its lines run out, and an exit alone shows idle: hold it
    // open on a line that maps to nothing, so the status is the stream's doing.
    if pauses.last() != Some(&lines.len()) {
        pauses.push(lines.len());
    }
    lines.push(r#"{"type":"system","subtype":"thinking_tokens"}"#.into());
    let fake = FakeDriver::from_ndjson(&lines.join("\n"))
        .expect("fixture")
        .with_options(ReplayOptions {
            pause_before: pauses,
            ..ReplayOptions::default()
        });
    TURN_TIMEOUTS.with(|t| *t.borrow_mut() = Some(TIMEOUTS));
    let mut h = Harness::start(fake.clone(), true, Config::default());
    let mut seen = 0;
    let mut held = false;
    let mut prompts = 0;
    for step in &steps {
        match step {
            Step::Out(_) => {
                if held {
                    fake.resume();
                    held = false;
                }
                seen += 1;
            }
            Step::Prompt(text) => {
                prompt(&h, text);
                prompts += 1;
                wait_for_sent(&fake, "the prompt", |sent| {
                    sent.iter().filter(|s| matches!(s, Sent::User(_))).count() == prompts
                });
                held |= seen > 0;
            }
            Step::Interrupt => {
                h.send(Command::Agent(AgentCommand::Interrupt {
                    agent: AgentId(COORDINATOR.into()),
                }));
                wait_for_sent(&fake, "the interrupt", |sent| {
                    sent.contains(&Sent::Interrupt)
                });
                held = true;
            }
            Step::AssertWorking => {
                // Every line before the hold has been applied once the stream goes quiet.
                h.drain(std::time::Duration::from_millis(300));
                assert_eq!(
                    coordinator(&h.snap),
                    AgentStatus::Working,
                    "before line {seen}"
                );
                held = true;
            }
            Step::Check(what, check) => {
                h.drain(std::time::Duration::from_millis(300));
                assert!(check(&h.snap), "{what}, before line {seen}");
                held = true;
            }
            Step::Wait(ms) => {
                std::thread::sleep(std::time::Duration::from_millis(*ms));
                held = true;
            }
        }
    }
    // A script ending on a step is held on the closing line already.
    // The session is still live, held before the closing line.
    h.wait_for("the last result and an idle coordinator", |s| {
        s.agents
            .iter()
            .any(|a| (a.cost_usd - final_cost).abs() < 1e-9)
            && coordinator(s) == AgentStatus::Idle
    });
    // Nothing later flips it back.
    h.drain(std::time::Duration::from_millis(200));
    assert_eq!(coordinator(&h.snap), AgentStatus::Idle);
    h
}

/// Waits until what was sent to the fake session satisfies `done` (sending emits no event to
/// wait on).
fn wait_for_sent(fake: &FakeDriver, what: &str, done: impl Fn(&[Sent]) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !done(&fake.sent()) {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} was not sent: {:?}",
            fake.sent()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The status `state.db` keeps for the coordinator, read while the app still runs (the
/// session held open, so an exit cannot be what wrote it); then the app quits.
fn stored_status(h: Harness) -> AgentStatus {
    let db = dovetail_core::db::Db::open(&h.paths, Some("p")).expect("state.db");
    let read = || {
        db.load_agents()
            .wait()
            .expect("agents")
            .into_iter()
            .find(|r| r.agent.id.0 == COORDINATOR)
            .expect("coordinator row")
            .agent
            .status
    };
    // The core tells the UI first and stores the row on its database thread, so it may take a
    // moment. It is read before the quit, which could change it.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut status = read();
    while status != AgentStatus::Idle && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        status = read();
    }
    h.fake.resume();
    h.quit();
    status
}

#[test]
fn an_interrupt_with_a_message_queued_ends_idle_after_the_message_runs() {
    // The order of a live run (claude 2.1.351, 2026-12-21): the queued message is echoed after
    // the interrupted result and the next init.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Prompt("B"),
            Step::Interrupt,
            interrupted(0.01),
            init(),
            echo("B"),
            say("m2", "banana"),
            result(0.02),
            state("idle"),
        ],
        0.02,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_interrupt_with_the_echo_before_the_init_and_a_self_started_turn_after_ends_idle() {
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Prompt("B"),
            Step::Interrupt,
            interrupted(0.01),
            echo("B"),
            init(),
            say("m2", "banana"),
            result(0.02),
            state("idle"),
            // A task notification wakes it again with no input from Dovetail.
            state("running"),
            init(),
            say("m3", "the task finished"),
            result(0.03),
            state("idle"),
        ],
        0.03,
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_message_the_interrupt_swallowed_does_not_keep_the_session_working() {
    // B is sent mid-turn and the interrupt drops it: never echoed, never run. The input count
    // alone would wait for it for good; Claude Code's `idle` says nothing is queued.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Prompt("B"),
            Step::Interrupt,
            interrupted(0.01),
            state("idle"),
        ],
        0.01,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert!(
        h.entries(COORDINATOR)
            .iter()
            .any(|(_, text)| text == "Interrupted")
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_interrupted_turn_with_nothing_after_it_ends_idle() {
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Interrupt,
            interrupted(0.01),
            state("idle"),
        ],
        0.01,
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_self_started_turn_with_no_input_ends_idle() {
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            say("m1", "started a background task"),
            background(&["b1"]),
            result(0.01),
            state("idle"),
            task_ended("b1", "completed"),
            background(&[]),
            state("running"),
            init(),
            say("m2", "it finished"),
            result(0.02),
            state("idle"),
        ],
        0.02,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_killed_background_task_never_removed_from_the_list_does_not_keep_the_session_working() {
    // The task's end is reported (`failed`, as an OOM-killed tool is) but no list follows.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            background(&["b1"]),
            result(0.01),
            state("idle"),
            Step::AssertWorking,
            task_ended("b1", "failed"),
        ],
        0.01,
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_long_tool_call_and_a_queued_prompt_still_show_working() {
    // No `idle` comes between the two results, so the first does not end the work.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::AssertWorking,
            Step::Prompt("B"),
            say("m1", "one"),
            result(0.01),
            Step::AssertWorking,
            init(),
            echo("B"),
            say("m2", "two"),
            result(0.02),
            state("idle"),
        ],
        0.02,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_session_that_exits_mid_turn_is_stored_idle() {
    let fake = FakeDriver::from_ndjson(
        &[
            r#"{"type":"system","subtype":"session_state_changed","state":"running"}"#,
            r#"{"type":"system","subtype":"init","session_id":"s","cwd":"/tmp","permissionMode":"auto"}"#,
            r#"{"type":"user","message":{"role":"user","content":"A"},"parent_tool_use_id":null,"isReplay":true}"#,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"sleep 20"}}]},"parent_tool_use_id":null}"#,
        ]
        .join("\n"),
    )
    .expect("fixture");
    let mut h = Harness::start(fake, true, Config::default());
    prompt(&h, "A");
    // The lines run out and the process exits cleanly, with no result.
    h.wait_for("the exit", |s| {
        coordinator(s) == AgentStatus::Idle
            && s.conversations
                .get(&AgentId(COORDINATOR.into()))
                .is_some_and(|t| t.entries.iter().any(|e| e.text.contains("Bash")))
    });
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

fn idle(s: &Snapshot) -> bool {
    coordinator(s) == AgentStatus::Idle
}

fn working(s: &Snapshot) -> bool {
    coordinator(s) == AgentStatus::Working
}

#[test]
fn an_interrupt_the_session_never_answers_ends_the_turn_once_the_stream_is_quiet() {
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Interrupt,
            Step::AssertWorking,
            Step::Wait(TIMEOUTS.interrupt.as_millis() as u64 + 500),
            Step::Check("idle once the interrupt is given up on", idle),
        ],
        0.0,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert!(
        h.entries(COORDINATOR)
            .iter()
            .any(|(_, text)| text == "Interrupted (the session did not confirm it)")
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_session_still_writing_after_an_interrupt_is_not_given_up_on() {
    // Each gap is under the timeout, the whole wait well over it.
    let gap = TIMEOUTS.interrupt.as_millis() as u64 / 3;
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Interrupt,
            Step::Wait(gap),
            say("m1", "one"),
            Step::Wait(gap),
            say("m2", "two"),
            Step::Wait(gap),
            say("m3", "three"),
            Step::Check("still working while the stream writes", working),
            interrupted(0.01),
            state("idle"),
        ],
        0.01,
    );
    assert!(
        !h.entries(COORDINATOR)
            .iter()
            .any(|(_, text)| text.contains("did not confirm"))
    );
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_slow_interrupt_given_up_on_shows_working_again_at_its_late_lines() {
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            bash("t1"),
            Step::Interrupt,
            Step::Wait(TIMEOUTS.interrupt.as_millis() as u64 + 500),
            Step::Check("idle once the interrupt is given up on", idle),
            say("m2", "the tool gave way"),
            Step::Check("working at a late assistant line", working),
            interrupted(0.01),
            Step::Check("working until the idle after the late result", working),
            state("idle"),
        ],
        0.01,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_idle_read_after_a_fresh_prompt_was_sent_does_not_end_it() {
    // Claude Code wrote the idle before it read B; Dovetail sent B before it read the idle.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            say("m1", "one"),
            result(0.01),
            Step::AssertWorking,
            Step::Prompt("B"),
            state("idle"),
            Step::Check("B keeps the session working, with no finished turn", |s| {
                working(s) && finished_turns(s) == 0
            }),
            state("running"),
            init(),
            echo("B"),
            say("m2", "two"),
            result(0.02),
            state("idle"),
        ],
        0.02,
    );
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn the_last_background_task_ending_with_no_turn_after_it_finishes_the_work() {
    let mut h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            say("m1", "started a background task"),
            background(&["b1"]),
            result(0.01),
            state("idle"),
            Step::AssertWorking,
            task_ended("b1", "completed"),
            background(&[]),
            Step::Check("no finished turn before the grace", |s| {
                idle(s) && finished_turns(s) == 0
            }),
        ],
        0.01,
    );
    h.wait_for("the finished turn after the grace", |s| {
        finished_turns(s) == 1
    });
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

/// A plain turn: prompt `A`, one reply, its result, `idle`.
fn plain_turn(cost: f64) -> Vec<Step> {
    vec![
        Step::Prompt("A"),
        state("running"),
        init(),
        echo("A"),
        say("m1", "one"),
        result(cost),
        state("idle"),
        Step::Check("idle after the turn", idle),
    ]
}

#[test]
fn late_lines_after_a_plain_idle_leave_the_session_idle() {
    // Trailing output, or lines replayed on resume: no `idle` would follow to end a revival.
    let mut steps = plain_turn(0.01);
    steps.extend([
        say("m9", "late"),
        bash("t9"),
        tool_done("t9"),
        Step::Check("still idle after late lines", idle),
    ]);
    let h = run(steps, 0.01);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_late_result_after_a_plain_idle_leaves_the_session_idle() {
    let mut steps = plain_turn(0.01);
    steps.extend([
        result(0.02),
        Step::Check("still idle after a late result", idle),
    ]);
    let h = run(steps, 0.02);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn subagent_lines_after_idle_leave_the_session_idle() {
    let mut steps = plain_turn(0.01);
    steps.extend([
        subagent_says("toolu_agent", "s1", "still going"),
        Step::Check("still idle after a subagent line", idle),
    ]);
    let h = run(steps, 0.01);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_input_dropped_after_a_stale_idle_ends_idle() {
    // The idle is read after B went out, so it is taken as written before B was read; Claude
    // Code then never takes B up. Only the pickup deadline can end the work.
    let h = run(
        vec![
            Step::Prompt("A"),
            state("running"),
            init(),
            echo("A"),
            say("m1", "one"),
            result(0.01),
            Step::Prompt("B"),
            state("idle"),
            Step::Check("B keeps the session working", working),
            Step::Wait(TIMEOUTS.input_pickup.as_millis() as u64 + 500),
            Step::Check("idle once B is taken as dropped", idle),
        ],
        0.01,
    );
    assert_eq!(finished_turns(&h.snap), 1, "the turn before B is finished");
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_input_sent_while_idle_and_never_taken_up_ends_idle() {
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        Step::Check("B shows working", working),
        Step::Wait(TIMEOUTS.input_pickup.as_millis() as u64 + 500),
        Step::Check("idle once B is taken as dropped", idle),
    ]);
    let h = run(steps, 0.01);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

/// Past the pickup deadline, counted from the stream's last line.
fn past_pickup() -> Step {
    Step::Wait(TIMEOUTS.input_pickup.as_millis() as u64 + 500)
}

#[test]
fn a_running_inside_the_pickup_deadline_keeps_the_session_working() {
    // The input is taken up late (a slow hook), but in time.
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        Step::Wait(TIMEOUTS.input_pickup.as_millis() as u64 * 2 / 3),
        state("running"),
        past_pickup(),
        Step::Check("still working past the deadline", working),
        init(),
        echo("B"),
        say("m2", "two"),
        result(0.02),
        state("idle"),
    ]);
    let h = run(steps, 0.02);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn an_input_taken_up_without_a_running_stays_working_through_a_quiet_tool() {
    // The echo and the turn's lines show B taken up; then a long tool writes nothing.
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        init(),
        echo("B"),
        bash("t2"),
        past_pickup(),
        Step::Check("still working through the quiet tool", working),
        tool_done("t2"),
        say("m2", "two"),
        result(0.02),
        state("idle"),
    ]);
    let h = run(steps, 0.02);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_line_after_a_missed_pickup_shows_working_again() {
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        past_pickup(),
        Step::Check("idle once B is taken as dropped", idle),
        say("m2", "B was taken up after all"),
        Step::Check("working at a line of the turn", working),
        result(0.02),
        Step::Check("working until the idle", working),
        state("idle"),
    ]);
    let h = run(steps, 0.02);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn a_running_after_a_missed_pickup_shows_working_again() {
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        past_pickup(),
        Step::Check("idle once B is taken as dropped", idle),
        state("running"),
        Step::Check("working at a late running", working),
        init(),
        echo("B"),
        say("m2", "two"),
        result(0.02),
        state("idle"),
    ]);
    let h = run(steps, 0.02);
    assert_eq!(finished_turns(&h.snap), 1);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}

#[test]
fn lines_that_take_nothing_up_still_push_the_pickup_deadline() {
    // Subagent lines are not the session's own turn, but the stream is not quiet: the
    // deadline counts from the last of them, so it passes only once they stop.
    let gap = TIMEOUTS.input_pickup.as_millis() as u64 / 2;
    let mut steps = plain_turn(0.01);
    steps.extend([
        Step::Prompt("B"),
        Step::Wait(gap),
        subagent_says("toolu_agent", "s1", "one"),
        Step::Wait(gap),
        subagent_says("toolu_agent", "s2", "two"),
        Step::Wait(gap),
        subagent_says("toolu_agent", "s3", "three"),
        Step::Check("working while the stream writes", working),
        past_pickup(),
        Step::Check("idle once the stream went quiet", idle),
    ]);
    let h = run(steps, 0.01);
    assert_eq!(stored_status(h), AgentStatus::Idle);
}
