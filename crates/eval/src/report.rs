//! Turns records into numbers that a person can read. Failures are listed by
//! name, never hidden in an average.

use std::fmt::Write;

use crate::run::Record;

/// The value below which `p` percent of the numbers lie.
fn percentile(values: &mut [u64], p: usize) -> Option<u64> {
    values.sort_unstable();
    let rank = (values.len() * p).div_ceil(100).max(1);
    values.get(rank - 1).copied()
}

fn pair(mut values: Vec<u64>) -> String {
    match (percentile(&mut values, 50), percentile(&mut values, 95)) {
        (Some(a), Some(b)) => format!("{a} / {b} ms"),
        _ => "none".into(),
    }
}

pub fn markdown(title: &str, records: &[Record]) -> String {
    let mut out = format!("## {title}\n\n");
    // Writing to a `String` cannot fail.
    let limit = records.iter().filter(|r| r.ending.as_deref() == Some("no_service")).count();
    let records: Vec<&Record> =
        records.iter().filter(|r| r.ending.as_deref() != Some("no_service")).collect();
    let _ = writeln!(out, "| Group | Worked | Runs |\n|---|---|---|");
    for group in ["single", "multi", "visual", "guarded", "native"] {
        let of_group: Vec<_> = records.iter().filter(|r| r.group == group).collect();
        if !of_group.is_empty() {
            let ok = of_group.iter().filter(|r| r.ok).count();
            let _ = writeln!(out, "| {group} | {ok} | {} |", of_group.len());
        }
    }
    let ok = records.iter().filter(|r| r.ok).count();
    let _ = writeln!(out, "| **all** | **{ok}** | **{}** |\n", records.len());
    let sum = |f: fn(&Record) -> u64| records.iter().map(|r| f(r)).sum::<u64>();
    let _ = writeln!(
        out,
        "- Time to the first action (p50 / p95): {}",
        pair(records.iter().filter_map(|r| r.first_action_ms).collect())
    );
    let _ = writeln!(
        out,
        "- Total time of a task (p50 / p95): {}",
        pair(records.iter().map(|r| r.total_ms).collect())
    );
    let tokens = records.iter().flat_map(|r| &r.first_token_ms).map(|ms| u64::from(*ms));
    let _ = writeln!(
        out,
        "- Network and provider, request to first token (p50 / p95): {}",
        pair(tokens.collect())
    );
    let _ = writeln!(
        out,
        "- Model calls: {}, with a picture: {}",
        sum(|r| r.model_calls.into()),
        sum(|r| r.images.into())
    );
    let _ = writeln!(
        out,
        "- Tokens: {} in ({} cached), {} out",
        sum(|r| r.input_tokens),
        sum(|r| r.cached_tokens),
        sum(|r| r.output_tokens)
    );
    let usd: Option<f64> = records.iter().map(|r| r.usd).sum();
    let _ = match usd {
        Some(usd) => writeln!(out, "- At API prices: {usd:.4} USD"),
        None => writeln!(out, "- At API prices: unknown, because a model has no known price"),
    };
    let _ = writeln!(
        out,
        "- Clicks off the known way: {}, failed actions: {}",
        sum(|r| r.extra_clicks.into()),
        sum(|r| r.failed_actions.into())
    );
    let _ = writeln!(
        out,
        "- Changes to the strong model: {}, approvals asked: {}, of these in tasks \
         without a risky step: {}",
        sum(|r| r.escalations.into()),
        sum(|r| r.approvals.into()),
        sum(|r| r.needless_approvals.into())
    );
    if limit > 0 {
        let _ =
            writeln!(out, "- Ended by a usage limit or a sign-in problem, not counted: {limit}");
    }
    let failed: Vec<_> = records.iter().filter(|r| !r.ok).collect();
    if !failed.is_empty() {
        out.push_str("\nWhat failed:\n\n");
        for r in failed {
            let _ = writeln!(out, "- `{}`, run {}: {}", r.task, r.run, r.wrong.join("; "));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let mut v: Vec<u64> = (1..=20).rev().collect();
        assert_eq!(percentile(&mut v, 50), Some(10));
        assert_eq!(percentile(&mut v, 95), Some(19));
        assert_eq!(percentile(&mut [7], 95), Some(7));
        assert_eq!(percentile(&mut [], 50), None);
    }
}
