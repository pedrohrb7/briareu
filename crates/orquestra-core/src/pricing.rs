//! Live cost estimates (spec 4.6).
//!
//! Claude Code reports no cost per model call, so while a worker runs its cost is estimated as
//! `usage x price(model)` from a table keyed by model id. The estimate is always labeled as one
//! and the provider's `total_cost_usd` replaces it when the run ends. A model that is not in the
//! table has no estimate (`None`, shown as "-").
//!
//! The production prices are open question 3 and are decided in step 10 of the spec, taken from
//! the official pricing page; this module ships the mechanism with an empty table on purpose
//! and invents no prices.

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

/// The built-in table. Empty until step 10 fills it from the official pricing page (open
/// question 3), so every estimate is `None` for now.
pub(crate) const DEFAULT_PRICES: &PriceTable = &[];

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
    fn the_default_table_is_empty_until_step_10() {
        assert!(DEFAULT_PRICES.is_empty());
        assert_eq!(estimate("claude-haiku-5-5", &usage(1, 1, 1, 1)), None);
    }
}
