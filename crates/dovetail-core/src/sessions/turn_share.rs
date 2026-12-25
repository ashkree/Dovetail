//! What one turn used and cost, from a driver's `result`.
//!
//! Claude Code's `modelUsage` and `total_cost_usd` are running totals, and after a resume they
//! carry on from before it. Its `model_usage_since_last_result` is the turn alone, so that is
//! what counts (`docs/plan/logging-and-usage.md`). [`Totals`] is the fallback for a Claude Code
//! that does not send that field: there a turn is how far the totals moved.

use dovetail_driver::{ModelUsage, TurnResult};

/// Costs below this are rounding in a sum, not a price.
const NO_COST: f64 = 1e-9;

/// The totals one session process has reported so far.
#[derive(Debug, Default)]
pub(crate) struct Totals {
    cost: f64,
    models: Vec<ModelUsage>,
    /// The missing field has been logged.
    logged: bool,
}

/// What one turn used.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct TurnShare {
    /// Its cost; `None` without a price (agy).
    pub(crate) cost: Option<f64>,
    /// Per model, those with any use only.
    pub(crate) models: Vec<ModelUsage>,
}

impl Totals {
    /// The share of the turn `result` ends, which is then part of the totals. A stray `result`
    /// (no model call behind it) sends the per-turn field empty, or totals that did not move:
    /// either way its share is nothing.
    pub(crate) fn turn(&mut self, result: &TurnResult) -> TurnShare {
        let total_cost = result.total_cost_usd;
        let share = match &result.turn_usage {
            Some(models) => {
                let costs: Vec<f64> = models.iter().filter_map(|m| m.cost_usd).collect();
                TurnShare {
                    cost: (!costs.is_empty()).then(|| costs.iter().sum()),
                    models: models.clone(),
                }
            }
            None => {
                if !self.logged && (total_cost.is_some() || !result.model_usage.is_empty()) {
                    self.logged = true;
                    tracing::warn!(
                        "a result came without model_usage_since_last_result: turns are counted \
                         from the running totals, which is too high after a resume"
                    );
                }
                TurnShare {
                    cost: total_cost.map(|total| (total - self.cost).max(0.0)),
                    models: result.model_usage.iter().map(|m| self.moved(m)).collect(),
                }
            }
        };
        // The totals reported, or, when a result has only its own turn's figures, their sum so far.
        self.cost = (self.cost + share.cost.unwrap_or(0.0)).max(total_cost.unwrap_or(0.0));
        for m in &share.models {
            self.add(m);
        }
        for m in &result.model_usage {
            self.raise(m);
        }
        TurnShare {
            cost: share.cost,
            models: share.models.into_iter().filter(used).collect(),
        }
    }

    /// `total` less what was already reported for its model.
    fn moved(&self, total: &ModelUsage) -> ModelUsage {
        let Some(seen) = self.models.iter().find(|m| m.model == total.model) else {
            return total.clone();
        };
        ModelUsage {
            cost_usd: total
                .cost_usd
                .map(|c| (c - seen.cost_usd.unwrap_or(0.0)).max(0.0)),
            input_tokens: total.input_tokens.saturating_sub(seen.input_tokens),
            output_tokens: total.output_tokens.saturating_sub(seen.output_tokens),
            cache_read_tokens: total
                .cache_read_tokens
                .saturating_sub(seen.cache_read_tokens),
            cache_creation_tokens: total
                .cache_creation_tokens
                .saturating_sub(seen.cache_creation_tokens),
            ..total.clone()
        }
    }

    fn add(&mut self, turn: &ModelUsage) {
        let Some(seen) = self.models.iter_mut().find(|m| m.model == turn.model) else {
            self.models.push(turn.clone());
            return;
        };
        if let Some(cost) = turn.cost_usd {
            seen.cost_usd = Some(seen.cost_usd.unwrap_or(0.0) + cost);
        }
        seen.input_tokens += turn.input_tokens;
        seen.output_tokens += turn.output_tokens;
        seen.cache_read_tokens += turn.cache_read_tokens;
        seen.cache_creation_tokens += turn.cache_creation_tokens;
    }

    /// Raises what is held for a model to `total`.
    fn raise(&mut self, total: &ModelUsage) {
        let Some(seen) = self.models.iter_mut().find(|m| m.model == total.model) else {
            self.models.push(total.clone());
            return;
        };
        if let Some(cost) = total.cost_usd {
            seen.cost_usd = Some(seen.cost_usd.unwrap_or(0.0).max(cost));
        }
        seen.input_tokens = seen.input_tokens.max(total.input_tokens);
        seen.output_tokens = seen.output_tokens.max(total.output_tokens);
        seen.cache_read_tokens = seen.cache_read_tokens.max(total.cache_read_tokens);
        seen.cache_creation_tokens = seen.cache_creation_tokens.max(total.cache_creation_tokens);
    }
}

fn used(m: &ModelUsage) -> bool {
    m.input_tokens + m.output_tokens + m.cache_read_tokens + m.cache_creation_tokens > 0
        || m.cost_usd.is_some_and(|c| c > NO_COST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn usage(cost: f64, output: u64) -> Value {
        json!({"opus": {"costUSD": cost, "outputTokens": output}})
    }

    /// A `result` line with these totals and, when given, this per-turn field.
    fn result(total: (f64, u64), turn: Option<Value>) -> TurnResult {
        let mut line = json!({"type": "result", "subtype": "success",
            "total_cost_usd": total.0, "modelUsage": usage(total.0, total.1)});
        if let Some(turn) = turn {
            line["model_usage_since_last_result"] = turn;
        }
        parse(line)
    }

    fn parse(line: Value) -> TurnResult {
        let events = dovetail_driver::parse::map_value(line);
        let Some(dovetail_driver::DriverEvent::TurnResult(r)) = events.into_iter().next() else {
            panic!("not a result");
        };
        r
    }

    fn figures(share: &TurnShare) -> (f64, u64) {
        let output = share.models.iter().map(|m| m.output_tokens).sum();
        let cost = share.cost.unwrap_or(0.0);
        ((cost * 1e6).round() / 1e6, output)
    }

    #[test]
    fn without_the_field_a_turn_is_how_far_the_totals_moved() {
        let mut totals = Totals::default();
        assert_eq!(figures(&totals.turn(&result((0.1, 10), None))), (0.1, 10));
        assert_eq!(figures(&totals.turn(&result((0.3, 25), None))), (0.2, 15));
        let stray = totals.turn(&result((0.3, 25), None));
        assert_eq!(figures(&stray), (0.0, 0));
        assert_eq!(stray.models, [], "no row for a stray result");
        assert!(totals.logged);
    }

    #[test]
    fn a_stray_result_counts_nothing_whether_its_field_is_empty_or_missing() {
        for stray in [Some(json!({})), None] {
            // A resumed session: its total starts at what came before.
            let mut totals = Totals::default();
            let first = totals.turn(&result((0.5, 50), Some(usage(0.1, 10))));
            assert_eq!(figures(&first), (0.1, 10));
            let share = totals.turn(&result((0.5, 50), stray));
            assert_eq!(figures(&share), (0.0, 0));
            assert_eq!(share.models, []);
        }
    }

    #[test]
    fn a_result_with_only_its_own_turn_still_moves_the_totals() {
        // An interrupted result of an older Claude Code: no `modelUsage`.
        let mut totals = Totals::default();
        totals.turn(&result((0.1, 10), None));
        let cut = totals.turn(&parse(json!({"type": "result",
            "subtype": "error_during_execution",
            "model_usage_since_last_result": usage(0.05, 5)})));
        assert_eq!(figures(&cut), (0.05, 5));
        let next = totals.turn(&result((0.2, 20), None));
        assert_eq!(figures(&next), (0.05, 5));
    }
}
