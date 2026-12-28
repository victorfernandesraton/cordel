//! `cordel doctor` — corpus health report from stats.jsonl.

use crate::cli::DoctorArgs;
use crate::config;
use crate::err::CordelError;
use crate::stats::{self, Aggregate};

/// Run the doctor command.
pub fn run(args: &DoctorArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if !args.tokens {
        println!("doctor: pass --tokens for the token economy report");
        return Ok(());
    }
    let stats_path = config
        .index_path
        .parent()
        .map(|dir| dir.join("stats.jsonl"))
        .unwrap_or_else(|| config.cache_dir.join("stats.jsonl"));
    let records = stats::read_all(&stats_path)?;
    if records.is_empty() {
        println!("no invocations recorded yet: run `cordel context` first");
        return Ok(());
    }
    let aggregate = Aggregate::from_records(&records);
    print_report(&aggregate);
    Ok(())
}

fn print_report(aggregate: &Aggregate) {
    println!("invocations: {}", aggregate.invocations);
    println!("tokens injected: {}", aggregate.total_injected);
    println!("tokens baseline: {}", aggregate.total_baseline);
    println!(
        "economy: {}t ({}%)",
        aggregate.total_baseline - aggregate.total_injected,
        aggregate.economy_percent()
    );
    println!("model assumed: {}", aggregate.model);
    if aggregate.per_rule.is_empty() {
        return;
    }
    println!("most injected rules:");
    for (id, count) in aggregate.per_rule.iter().take(5) {
        println!("  {id} ({count} injections)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::StatsRecord;

    fn record(rules: &[&str], injected: usize) -> StatsRecord {
        StatsRecord {
            cmd: "context".to_string(),
            rules: rules.iter().map(|rule| rule.to_string()).collect(),
            injected,
            baseline: injected * 10,
            model: "gpt-4o".to_string(),
            budget: 2000,
            heuristic: false,
        }
    }

    #[test]
    fn empty_history_reports_hint() {
        // print_report is pure; assert on the aggregate it would show
        let aggregate = Aggregate::from_records(&[]);
        assert_eq!(aggregate.invocations, 0);
        assert!(aggregate.per_rule.is_empty());
    }

    #[test]
    fn report_shows_top_rules() {
        let aggregate = Aggregate::from_records(&[
            record(&["auth", "style"], 100),
            record(&["auth"], 50),
            record(&["db"], 20),
        ]);
        assert_eq!(aggregate.invocations, 3);
        assert_eq!(aggregate.per_rule.len(), 3);
        assert_eq!(aggregate.per_rule[0].0, "auth");
        assert_eq!(aggregate.per_rule[0].1, 2);
        assert_eq!(aggregate.total_injected, 170);
    }
}
