//! Live cost estimates (spec 4.6).
//!
//! Claude Code reports no cost per model call, so while a worker runs its cost is estimated as
//! `usage x price(model)` from a table keyed by model id. The estimate is always labeled as one
//! and the provider's `total_cost_usd` replaces it when the run ends. A model that is not in the
//! table has no estimate (`None`, shown as "-").
//!
//! The built-in prices come from the official pricing page
//! (<https://platform.claude.com/docs/en/about-claude/pricing>, read 2026-11-07). Update them
//! when the page changes; the final cost never depends on them, since it is the provider's.
//!
//! Two simplifications, both only affecting the live estimate:
//! - `cache_write` is the price of 1-hour cache writes, because Claude Code writes 1-hour cache
//!   entries (every recorded fixture reports its cache writes as `ephemeral_1h_input_tokens`).
//! - Claude Haiku 5.5 costs more for requests whose prompt is over 100,000 tokens; the live
//!   estimate uses the lower tier, since it only sees summed usage, not each request's prompt.

use crate::event::TokenUsage;

/// What one million tokens of each kind cost, in USD.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ModelPrice {
    pub(crate) input: f64,
    pub(crate) output: f64,
    pub(crate) cache_read: f64,
    pub(crate) cache_write: f64,
}

/// A price table: `(model id, price)`, matched exactly against the model id the CLI reports.
pub(crate) type PriceTable = [(&'static str, ModelPrice)];

/// The built-in table: the current Claude models, by the exact model id Claude Code reports.
pub(crate) const DEFAULT_PRICES: &PriceTable = &[
    (
        "claude-fable-5-1",
        ModelPrice {
            input: 10.0,
            output: 50.0,
            cache_read: 0.25,
            cache_write: 20.0,
        },
    ),
    (
        "claude-opus-5-5",
        ModelPrice {
            input: 4.0,
            output: 20.0,
            cache_read: 0.20,
            cache_write: 8.0,
        },
    ),
    (
        "claude-sonnet-5-5",
        ModelPrice {
            input: 2.0,
            output: 10.0,
            cache_read: 0.10,
            cache_write: 4.0,
        },
    ),
    (
        // Prompts up to 100,000 tokens; see the module comment.
        "claude-haiku-5-5",
        ModelPrice {
            input: 0.10,
            output: 0.50,
            cache_read: 0.01,
            cache_write: 0.20,
        },
    ),
];

const TOKENS_PER_PRICE_UNIT: f64 = 1_000_000.0;

/// The estimated cost of `usage` on `model` with the built-in table, or `None` for a model that
/// is not in it.
#[cfg(test)]
pub(crate) fn estimate(model: &str, usage: &TokenUsage) -> Option<f64> {
    estimate_with(DEFAULT_PRICES, model, usage)
}

/// [`estimate`] with an explicit table.
pub(crate) fn estimate_with(table: &PriceTable, model: &str, usage: &TokenUsage) -> Option<f64> {
    let (_, price) = table.iter().find(|(id, _)| *id == model)?;
    // Token counts stay far below 2^53, so the conversion to f64 is exact.
    let cost = |tokens: u64, per_million: f64| tokens as f64 * per_million;
    let total = cost(usage.input, price.input)
        + cost(usage.output, price.output)
        + cost(usage.cache_read, price.cache_read)
        + cost(usage.cache_write, price.cache_write);
    Some(total / TOKENS_PER_PRICE_UNIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &PriceTable = &[
        (
            "model-a",
            ModelPrice {
                input: 1.0,
                output: 5.0,
                cache_read: 0.1,
                cache_write: 1.25,
            },
        ),
        (
            "model-b",
            ModelPrice {
                input: 3.0,
                output: 15.0,
                cache_read: 0.3,
                cache_write: 3.75,
            },
        ),
    ];

    fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> TokenUsage {
        TokenUsage {
            input,
            output,
            cache_read,
            cache_write,
        }
    }

    fn close(left: f64, right: f64) -> bool {
        (left - right).abs() < 1e-12
    }

    #[test]
    fn a_known_model_is_priced_per_million_tokens() {
        let got = estimate_with(
            TABLE,
            "model-a",
            &usage(2_000_000, 1_000_000, 10_000_000, 0),
        );

        // 2 x 1.0 + 1 x 5.0 + 10 x 0.1
        assert!(close(got.unwrap(), 8.0), "{got:?}");
    }

    #[test]
    fn every_token_kind_has_its_own_price() {
        let got = estimate_with(TABLE, "model-b", &usage(1_000, 2_000, 3_000, 4_000));

        let expected = (1_000.0 * 3.0 + 2_000.0 * 15.0 + 3_000.0 * 0.3 + 4_000.0 * 3.75) / 1e6;
        assert!(close(got.unwrap(), expected), "{got:?}");
    }

    #[test]
    fn no_usage_costs_nothing() {
        assert_eq!(
            estimate_with(TABLE, "model-a", &TokenUsage::default()),
            Some(0.0)
        );
    }

    #[test]
    fn an_unknown_model_has_no_estimate() {
        assert_eq!(estimate_with(TABLE, "model-z", &usage(1, 1, 1, 1)), None);
        assert_eq!(estimate_with(TABLE, "", &usage(1, 1, 1, 1)), None);
    }

    #[test]
    fn the_default_table_reproduces_real_haiku_costs() {
        // Final usage and total_cost_usd of the recorded runs (Claude Code 2.1.319, haiku):
        // the estimate from the built-in prices equals what the provider billed.
        let bash_tool = estimate("claude-haiku-5-5", &usage(4, 218, 29_590, 7_069));
        assert!(close(bash_tool.unwrap(), 0.001_819_1), "{bash_tool:?}");
        let write_edit = estimate("claude-haiku-5-5", &usage(6, 316, 22_673, 4_093));
        assert!(close(write_edit.unwrap(), 0.001_203_93), "{write_edit:?}");
    }

    #[test]
    fn the_default_table_covers_the_current_models_only() {
        for model in [
            "claude-fable-5-1",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
        ] {
            assert!(estimate(model, &usage(1, 1, 1, 1)).is_some(), "{model}");
        }
        assert_eq!(
            estimate("haiku", &usage(1, 1, 1, 1)),
            None,
            "aliases are not ids"
        );
        assert_eq!(estimate("claude-test", &usage(1, 1, 1, 1)), None);
    }
}
