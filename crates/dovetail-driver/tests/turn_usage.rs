//! What a turn used, as recorded: Claude Code's totals carry on across a resume, so only the
//! per-turn field says what one turn cost (`docs/plan/logging-and-usage.md`).

use dovetail_driver::{
    DriverEvent, FakeDriver, ModelUsage, SessionDriver, SessionSpec, TurnResult,
};

async fn results(name: &str) -> Vec<TurnResult> {
    let path = format!(
        "{}/tests/fixtures/{name}.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut fake = FakeDriver::from_file(path).expect("fixture loads");
    if name.starts_with("agy/") {
        fake = fake.for_agy();
    }
    let mut session = fake
        .start(SessionSpec::new("s-1", "/tmp"))
        .expect("session starts");
    let mut events = session.take_events();
    let mut out = Vec::new();
    while let Some(event) = events.recv().await {
        match event {
            DriverEvent::TurnResult(r) => out.push(r),
            DriverEvent::Exited(_) => break,
            _ => {}
        }
    }
    out
}

fn turn(result: &TurnResult) -> &[ModelUsage] {
    result.turn_usage.as_deref().expect("the field was sent")
}

fn cost(usage: &[ModelUsage]) -> f64 {
    usage.iter().filter_map(|m| m.cost_usd).sum()
}

#[tokio::test]
async fn a_resumed_session_reports_the_turn_apart_from_its_running_total() {
    let resumed = results("resume").await;
    assert_eq!(resumed.len(), 1);
    assert!((resumed[0].total_cost_usd.unwrap() - 0.0652599).abs() < 1e-7);
    assert!((cost(turn(&resumed[0])) - 0.0281697).abs() < 1e-7);
}

#[tokio::test]
async fn a_stray_result_reports_a_turn_that_used_nothing() {
    let all = results("double_result").await;
    assert_eq!(all.len(), 3);
    assert!((cost(turn(&all[1])) - 0.0495971).abs() < 1e-7);
    assert_eq!(turn(&all[2]), []);
    assert!(!all[2].model_usage.is_empty(), "its totals are still sent");
}

#[tokio::test]
async fn an_agy_turn_reports_its_tokens_without_a_price() {
    let all = results("agy/plain_turn").await;
    let used = turn(all.last().expect("a result"));
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].input_tokens, used[0].output_tokens), (8526, 1));
    assert_eq!(used[0].cost_usd, None);
}
