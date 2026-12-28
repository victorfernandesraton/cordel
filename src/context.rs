//! `cordel context` — selective injection with budget contract and measure.

use std::path::Path;

use crate::cli::{ContextArgs, Format, OnExceed};
use crate::config::{self, Config};
use crate::err::CordelError;
use crate::index::{self, RuleRow};
use crate::scope::{self, Pattern};
use crate::stats;
use crate::tokens::Counter;
use zeroize::Zeroizing;

/// Complete result of a context invocation: stdout carries the injection,
/// stderr carries reports; stdout must stay pure for piping.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub exit: i32,
}

/// Run the context command end to end.
///
/// Every successful invocation appends one line to `.cordel/stats.jsonl`
/// (design 9): the economy loop must be measurable even without --measure.
pub fn run(args: &ContextArgs) -> Output {
    let config = match config::load() {
        Ok(config) => config,
        Err(e) => return error_output(&e),
    };
    match execute(args, &config) {
        Ok((output, stats)) => {
            let stats_path = config
                .index_path
                .parent()
                .map(|dir| dir.join("stats.jsonl"));
            if let (Some(path), Some(record)) = (stats_path, stats) {
                if let Err(e) = stats::append(&path, &record) {
                    eprintln!("warning: could not write stats: {e}");
                }
            }
            output
        }
        Err(e) => error_output(&e),
    }
}

fn error_output(e: &CordelError) -> Output {
    Output {
        stdout: String::new(),
        stderr: format!("error: {e}\n"),
        exit: crate::exit::GENERAL_ERROR,
    }
}

fn execute(
    args: &ContextArgs,
    config: &Config,
) -> Result<(Output, Option<stats::StatsRecord>), CordelError> {
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let connection = index::open(&config.index_path)?;
    let mut rules = index::load_rules(&connection, false)?;

    let counter = Counter::for_model(&config.default_model);
    let mut report = String::new();
    let paths = resolve_paths(args, config);

    let (selected, heuristic) = select(&mut rules, &paths, args);
    let (included, budget_exceeded) = enforce_budget(&selected, budget(args, config));

    let stdout = format_injection(&included, args.format, &counter);
    if args.explain {
        report.push_str(&explain(&selected, &included, &paths));
    }
    if args.measure {
        report.push_str(&measure(&included, config, &counter, args, heuristic));
    }
    let exit = match (budget_exceeded, args.on_exceed) {
        (true, OnExceed::Fail) => crate::exit::BUDGET_EXCEEDED,
        _ => crate::exit::OK,
    };
    let record = stats::StatsRecord {
        cmd: "context".to_string(),
        rules: included.iter().map(|rule| rule.id.clone()).collect(),
        injected: included.iter().map(|rule| rule.token_count).sum(),
        baseline: baseline_for_stats(&included, config, args),
        model: counter.model().to_string(),
        budget: budget(args, config),
        heuristic,
    };
    Ok((
        Output {
            stdout,
            stderr: report,
            exit,
        },
        Some(record),
    ))
}

fn budget(args: &ContextArgs, config: &Config) -> usize {
    args.budget.unwrap_or(config.default_budget)
}

/// Resolve target paths: explicit `--path`, else inference from task text.
fn resolve_paths(args: &ContextArgs, config: &Config) -> Vec<String> {
    if !args.paths.is_empty() {
        return args.paths.clone();
    }
    let infer = compile(config.case_insensitive, &config.infer_roots).unwrap_or_default();
    if infer.is_empty() {
        return Vec::new();
    }
    args.task
        .split_whitespace()
        .filter(|token| token.contains('/'))
        .map(|token| {
            token
                .trim_matches(|c: char| ",.;:!\"'()".contains(c))
                .to_string()
        })
        .filter(|token| scope::applies_to_any(&infer, std::slice::from_ref(token)))
        .collect()
}

fn compile(case_insensitive: bool, patterns: &[String]) -> Result<Vec<Pattern>, String> {
    patterns
        .iter()
        .map(|raw| Pattern::compile(raw, case_insensitive))
        .collect()
}

/// Select applicable rules: scope matching, or heuristic affinity when no
/// path could be inferred. Returns (selected, heuristic_mode).
fn select(rules: &mut Vec<RuleRow>, paths: &[String], args: &ContextArgs) -> (Vec<RuleRow>, bool) {
    if paths.is_empty() {
        let mut scored: Vec<(usize, RuleRow)> = rules
            .drain(..)
            .filter_map(|rule| {
                let score = affinity(&rule, &args.task);
                if score > 0 {
                    Some((score, rule))
                } else {
                    None
                }
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let selected = scored.into_iter().map(|(_, rule)| rule).collect();
        return (selected, true);
    }
    let mut compiled: Vec<(RuleRow, Vec<Pattern>)> = Vec::new();
    for rule in rules.drain(..) {
        let patterns = compile(false, &rule.scopes).unwrap_or_default();
        compiled.push((rule, patterns));
    }
    let mut selected = Vec::new();
    for (rule, patterns) in compiled {
        if !patterns.is_empty() && scope::applies_to_any(&patterns, paths) {
            selected.push(rule);
        } else if patterns.is_empty() {
            // rules without scope apply always (design 6.1)
            selected.push(rule);
        }
    }
    (selected, false)
}

/// Lexical affinity of a rule to the task text (tags + id + rationale).
fn affinity(rule: &RuleRow, task: &str) -> usize {
    let task_words: Vec<String> = task
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 2)
        .map(String::from)
        .collect();
    let mut haystack = rule.id.to_ascii_lowercase();
    for tag in &rule.tags {
        haystack.push(' ');
        haystack.push_str(&tag.to_ascii_lowercase());
    }
    haystack.push(' ');
    haystack.push_str(&rule.rationale.to_ascii_lowercase());
    task_words
        .iter()
        .filter(|word| haystack.contains(*word))
        .count()
}

/// Budget contract (design 8.3): hard rules always included; soft fills the
/// remaining budget; hard overflow warns but never truncates a hard rule.
fn enforce_budget(selected: &[RuleRow], budget: usize) -> (Vec<RuleRow>, bool) {
    if budget == 0 {
        return (selected.to_vec(), false);
    }
    let mut included = Vec::new();
    let mut hard_tokens = 0usize;
    for rule in selected {
        if rule.priority == "hard" {
            hard_tokens += rule.token_count;
            included.push(rule.clone());
        }
    }
    let mut used = hard_tokens;
    for rule in selected {
        if rule.priority != "hard" && used + rule.token_count <= budget {
            used += rule.token_count;
            included.push(rule.clone());
        }
    }
    if hard_tokens > budget {
        eprintln!(
            "warning: budget exceeded: {}t in hard rules > {}t requested",
            hard_tokens, budget
        );
    }
    let total: usize = included.iter().map(|rule| rule.token_count).sum();
    if total > budget {
        eprintln!(
            "warning: truncating by priority: {} rule(s) excluded by budget",
            selected.len() - included.len()
        );
    }
    (included, total > budget)
}

/// Compact injection format (design 10): short headers + body, never JSON
/// by default; hard rules first. Rule bodies are zeroized buffers (17.4):
/// the heap copy is scrubbed when the injection string is built.
fn format_injection(included: &[RuleRow], format: Format, counter: &Counter) -> String {
    let mut out = String::new();
    match format {
        Format::Json => {
            let entries: Vec<serde_json::Value> = included
                .iter()
                .map(|rule| {
                    serde_json::json!({
                        "id": rule.id,
                        "priority": rule.priority,
                        "source": rule.source_path,
                        "tokens": rule.token_count,
                        "body": rule.body,
                    })
                })
                .collect();
            out.push_str(&serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".into()));
            out.push('\n');
        }
        Format::Text | Format::Md => {
            for rule in included {
                let body = Zeroizing::new(rule.body.clone());
                out.push_str(&format!(
                    "[{}] {} {} ({}: {}t)\n",
                    rule.priority,
                    rule.id,
                    if rule.scopes.is_empty() {
                        "**"
                    } else {
                        rule.scopes[0].as_str()
                    },
                    rule.source_path,
                    counter.prefix(),
                ));
                out.push_str(&body);
                out.push_str("\n\n");
            }
        }
    }
    out
}

/// --explain report: why each rule entered (which outcome matched).
fn explain(selected: &[RuleRow], included: &[RuleRow], paths: &[String]) -> String {
    let included_ids: Vec<&str> = included.iter().map(|rule| rule.id.as_str()).collect();
    let mut report = String::from("explain:\n");
    for rule in selected {
        let status = if included_ids.contains(&rule.id.as_str()) {
            "included"
        } else {
            "excluded by budget"
        };
        report.push_str(&format!("  {} ({status})\n", rule.id));
        for path in paths {
            let patterns = compile(false, &rule.scopes).unwrap_or_default();
            let outcome = scope::evaluate(&patterns, path);
            report.push_str(&format!("    {path}: {outcome:?}\n"));
        }
    }
    report
}

/// --measure report (stderr): injection vs honest baseline.
fn measure(
    included: &[RuleRow],
    config: &Config,
    counter: &Counter,
    args: &ContextArgs,
    heuristic: bool,
) -> String {
    let injected: usize = included.iter().map(|rule| rule.token_count).sum();
    let matched_files: Vec<&str> = included
        .iter()
        .map(|rule| rule.source_path.as_str())
        .collect();
    let baseline = sum_baseline(included, matched_files, config, args);

    let mut report = format!(
        "measure:\n  rules applicable: {} \n  tokens injected: {}{}t\n  budget: {} ({}% used)\n",
        included.len(),
        counter.prefix(),
        injected,
        budget(args, config),
        percent(injected, budget(args, config)),
    );
    if heuristic {
        report.push_str("  # heuristic (no path inferred)\n");
    }
    report.push_str(&format!(
        "  baseline ({}): {}{}t\n  economy: {}{}t ({}%)\n",
        args.baseline,
        counter.prefix(),
        baseline,
        counter.prefix(),
        baseline.saturating_sub(injected),
        percent(baseline.saturating_sub(injected), baseline),
    ));
    report
}

/// Baseline for the stats record (same definition as --measure realistic).
fn baseline_for_stats(included: &[RuleRow], config: &Config, args: &ContextArgs) -> usize {
    let matched_files: Vec<&str> = included
        .iter()
        .map(|rule| rule.source_path.as_str())
        .collect();
    sum_baseline(included, matched_files, config, args)
}

/// Baseline = full tokens of the matched rule sources; `full` adds the
/// entire active corpus (pessimistic, for reports).
fn sum_baseline(
    included: &[RuleRow],
    matched_files: Vec<&str>,
    config: &Config,
    args: &ContextArgs,
) -> usize {
    let connection = match open_quiet(&config.index_path) {
        Ok(connection) => connection,
        Err(_) => return included.iter().map(|rule| rule.token_count).sum(),
    };
    let all = match index::load_rules(&connection, false) {
        Ok(all) => all,
        Err(_) => return included.iter().map(|rule| rule.token_count).sum(),
    };
    let mut baseline = 0usize;
    for rule in &all {
        let is_matched = matched_files.contains(&rule.source_path.as_str());
        let is_hard = rule.priority == "hard";
        let count_full = args.baseline == "full" || is_matched || is_hard;
        if count_full {
            baseline += rule.token_count;
        }
    }
    baseline
}

fn open_quiet(path: &Path) -> Result<duckdb::Connection, CordelError> {
    index::open(path)
}

fn percent(part: usize, total: usize) -> usize {
    (part * 100).checked_div(total).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, priority: &str, tokens: usize, scopes: &[&str]) -> RuleRow {
        RuleRow {
            id: id.to_string(),
            source_path: format!("docs/rules/{id}.md"),
            priority: priority.to_string(),
            status: "active".to_string(),
            kind: "rule".to_string(),
            tags: vec![id.to_string()],
            rationale: id.to_string(),
            body: format!("body of {id}"),
            token_count: tokens,
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        }
    }

    #[test]
    fn hard_rules_always_included_even_over_budget() {
        let selected = vec![rule("a", "hard", 100, &["**"])];
        let (included, exceeded) = enforce_budget(&selected, 50);
        assert_eq!(included.len(), 1);
        assert!(exceeded);
    }

    #[test]
    fn soft_rules_fill_remaining_budget() {
        let selected = vec![
            rule("hard1", "hard", 300, &["**"]),
            rule("soft1", "soft", 100, &["**"]),
            rule("soft2", "soft", 100, &["**"]),
        ];
        let (included, _) = enforce_budget(&selected, 400);
        assert_eq!(included.len(), 2);
        assert!(included.iter().any(|rule| rule.id == "soft1"));
        assert!(included.iter().all(|rule| rule.id != "soft2"));
    }

    #[test]
    fn zero_budget_is_unlimited() {
        let selected = vec![rule("a", "soft", 9999, &["**"])];
        let (included, exceeded) = enforce_budget(&selected, 0);
        assert_eq!(included.len(), 1);
        assert!(!exceeded);
    }

    #[test]
    fn scope_selection_matches_any_path() {
        let mut rules = vec![rule("auth", "hard", 50, &["src/api/**"])];
        let paths = vec!["src/api/mod.py".to_string()];
        let (selected, heuristic) = select(&mut rules, &paths, &fake_args());
        assert_eq!(selected.len(), 1);
        assert!(!heuristic);
    }

    #[test]
    fn rules_without_scope_apply_always() {
        let mut rules = vec![rule("global", "soft", 50, &[])];
        let paths = vec!["anything/else.py".to_string()];
        let (selected, _) = select(&mut rules, &paths, &fake_args());
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn no_paths_falls_back_to_heuristic() {
        let mut rules = vec![rule("auth-export", "hard", 50, &["src/**"])];
        let args = ContextArgs {
            task: "export the auth module".to_string(),
            paths: vec![],
            budget: Some(0),
            measure: false,
            explain: false,
            format: Format::Text,
            on_exceed: OnExceed::Warn,
            baseline: "realistic".to_string(),
        };
        let (selected, heuristic) = select(&mut rules, &[], &args);
        assert!(heuristic);
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn affinity_scores_tags_and_id() {
        let rule = rule("auth-export", "hard", 10, &["**"]);
        assert!(affinity(&rule, "export auth flow") > 0);
        assert_eq!(affinity(&rule, "unrelated task here"), 0);
    }

    #[test]
    fn text_format_starts_with_header() {
        let counter = Counter::heuristic();
        let included = vec![rule("auth", "hard", 10, &["src/**"])];
        let out = format_injection(&included, Format::Text, &counter);
        assert!(out.starts_with("[hard] auth"));
        assert!(out.contains("body of auth"));
    }

    #[test]
    fn json_format_is_valid_json() {
        let counter = Counter::heuristic();
        let included = vec![rule("auth", "hard", 10, &["src/**"])];
        let out = format_injection(&included, Format::Json, &counter);
        let parsed: serde_json::Value = serde_json::from_str(out.trim()).expect("valid json");
        assert_eq!(parsed.as_array().expect("array").len(), 1);
    }

    fn fake_args() -> ContextArgs {
        ContextArgs {
            task: "task".to_string(),
            paths: vec![],
            budget: Some(2000),
            measure: false,
            explain: false,
            format: Format::Text,
            on_exceed: OnExceed::Warn,
            baseline: "realistic".to_string(),
        }
    }
}
