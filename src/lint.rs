//! `cordel lint` — validate config and rules; exit 2 on failures.

use std::collections::HashSet;

use crate::cli::LintArgs;
use crate::config::{self, Config};
use crate::err::CordelError;
use crate::frontmatter::{self, Status};
use crate::rebuild;
use crate::scope::{self, Pattern};

/// One lint finding.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub severity: Severity,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// Result of a lint run.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn error(&mut self, message: String) {
        self.findings.push(Finding {
            severity: Severity::Error,
            message,
        });
    }

    pub fn warning(&mut self, message: String) {
        self.findings.push(Finding {
            severity: Severity::Warning,
            message,
        });
    }

    /// Exit code for a report under the resolved `fail_on` and `--strict`.
    pub fn exit_code(&self, fail_on_warning: bool, strict: bool) -> i32 {
        let warnings_count = self
            .findings
            .iter()
            .filter(|finding| finding.severity == Severity::Warning)
            .count();
        let errors = self
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error);
        let warnings_fail = (fail_on_warning || strict) && warnings_count > 0;
        if errors || warnings_fail {
            crate::exit::LINT_FAILED
        } else {
            crate::exit::OK
        }
    }
}

/// Run the lint command.
pub fn run(args: &LintArgs) -> Result<i32, CordelError> {
    let config = config::load()?;
    if args.config {
        let report = lint_config(&config);
        print_findings(&report);
        return Ok(report.exit_code(config.fail_on_warning, args.strict));
    }
    let report = lint_all(&config)?;
    print_findings(&report);
    let code = report.exit_code(config.fail_on_warning, args.strict);
    if code == crate::exit::OK {
        println!("lint passed: config and rules are valid");
    }
    Ok(code)
}

fn print_findings(report: &Report) {
    for finding in &report.findings {
        match finding.severity {
            Severity::Error => eprintln!("error: {}", finding.message),
            Severity::Warning => eprintln!("warning: {}", finding.message),
        }
    }
}

/// Config-only checks: invalid globs, patterns without match.
pub fn lint_config(config: &Config) -> Report {
    let mut report = Report::default();
    let files = match rebuild::walk_repo(config) {
        Ok(files) => files,
        Err(e) => {
            report.error(format!("cannot walk repo: {e}"));
            return report;
        }
    };
    check_patterns(&mut report, &config.rules_dirs, &files, "rules.dirs");
    check_patterns(&mut report, &config.lint_exclude, &files, "lint.exclude");
    report
}

/// Full lint: config + every rule file on disk (not the index).
pub fn lint_all(config: &Config) -> Result<Report, CordelError> {
    let mut report = lint_config(config);
    let files = match rebuild::expand_sources(config) {
        Ok(files) => files,
        Err(e) => {
            report.error(format!("cannot expand sources: {e}"));
            return Ok(report);
        }
    };
    // orphan checks need the whole repo tree, not only rule sources
    let repo_files = rebuild::walk_repo(config)?;
    let mut seen_ids: HashSet<String> = HashSet::new();
    for relative in &files {
        lint_rule(config, relative, &repo_files, &mut report, &mut seen_ids);
    }
    Ok(report)
}

fn lint_rule(
    config: &Config,
    relative: &str,
    repo_files: &[String],
    report: &mut Report,
    seen_ids: &mut HashSet<String>,
) {
    let path = config.repo_root.join(relative);
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(e) => {
            report.error(format!("{relative}: cannot read ({e})"));
            return;
        }
    };
    let (yaml, _) = match frontmatter::split(&content) {
        Some(parts) => parts,
        None => {
            report.warning(format!(
                "{relative}: no frontmatter, file will be skipped by rebuild"
            ));
            return;
        }
    };
    let front = match frontmatter::parse(yaml, &config.require_fields) {
        Ok(front) => front,
        Err(e) => {
            report.error(format!("{relative}: {e}"));
            return;
        }
    };
    if !seen_ids.insert(front.id.clone()) {
        report.error(format!("{relative}: duplicate rule id `{}`", front.id));
    }
    let scopes = match &front.scope {
        Some(scopes) => scopes.clone(),
        None => return,
    };
    let patterns = match compile_scopes(config, &scopes) {
        Ok(patterns) => patterns,
        Err(message) => {
            report.error(format!("{relative}: {message}"));
            return;
        }
    };
    for (pattern, raw) in patterns.iter().zip(scopes.iter()) {
        if scope::is_absolute(&pattern.raw) {
            report.error(format!(
                "{relative}: absolute scope `{raw}` rejected (scopes are repo-relative)"
            ));
        }
    }
    if patterns.is_empty() {
        report.error(format!("{relative}: scope is effectively empty"));
        return;
    }
    if scope::all_negative(&patterns) {
        report.warning(format!(
            "{relative}: negative-only scope applies everywhere except the negated paths"
        ));
    }
    if scope_annulled(&patterns) {
        report.warning(format!(
            "{relative}: scope is effectively empty (positives cancel negatives)"
        ));
    }
    if !scope_matches_any_file(&patterns, repo_files) {
        report.warning(format!(
            "{relative}: scope orphan - no file in the repo matches it (renamed or removed?)"
        ));
    }
}

fn compile_scopes(config: &Config, scopes: &[String]) -> Result<Vec<Pattern>, String> {
    scopes
        .iter()
        .map(|raw| Pattern::compile(raw, config.case_insensitive))
        .collect()
}

/// True when positives and negatives cancel each other out.
///
/// Only meaningful when negatives exist; a narrow positive scope alone is
/// just narrow, not empty.
fn scope_annulled(patterns: &[Pattern]) -> bool {
    let has_negative = patterns.iter().any(|pattern| pattern.negative);
    if !has_negative {
        return false;
    }
    !scope_could_match(patterns)
}

/// Heuristic check: does the combined scope leave any matchable path?
fn scope_could_match(patterns: &[Pattern]) -> bool {
    let probes = ["src/main.rs", "src/lib.rs", "docs/index.md", "README.md"];
    probes
        .iter()
        .any(|probe| scope::evaluate(patterns, probe) == scope::Outcome::Applies)
}

/// Orphan check: does the scope match any existing file in the repo?
fn scope_matches_any_file(patterns: &[Pattern], repo_files: &[String]) -> bool {
    repo_files
        .iter()
        .any(|file| scope::evaluate(patterns, file) == scope::Outcome::Applies)
}

fn check_patterns(report: &mut Report, raw_patterns: &[String], files: &[String], field: &str) {
    for raw in raw_patterns {
        let pattern = match Pattern::compile(raw, false) {
            Ok(pattern) => pattern,
            Err(message) => {
                report.error(format!("{field}: {message}"));
                continue;
            }
        };
        let matches = files.iter().any(|file| {
            scope::evaluate(std::slice::from_ref(&pattern), file) != scope::Outcome::NoMatch
        });
        if !matches {
            report.warning(format!(
                "{field}: pattern `{raw}` matches nothing (service removed?)"
            ));
        }
    }
}

/// Expose status check helper for tests.
pub fn is_injectable(status: Status) -> bool {
    status == Status::Active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_exit_codes_follow_fail_on() {
        let mut report = Report::default();
        report.warning("w".to_string());
        assert_eq!(report.exit_code(false, false), crate::exit::OK);
        assert_eq!(report.exit_code(true, false), crate::exit::LINT_FAILED);
        assert_eq!(report.exit_code(false, true), crate::exit::LINT_FAILED);

        let mut failed = Report::default();
        failed.error("e".to_string());
        assert_eq!(failed.exit_code(false, false), crate::exit::LINT_FAILED);
    }

    #[test]
    fn only_active_rules_are_injectable() {
        assert!(is_injectable(Status::Active));
        assert!(!is_injectable(Status::Deprecated));
        assert!(!is_injectable(Status::Proposal));
    }

    #[test]
    fn annulled_scope_detected_by_probe() {
        let canceling = vec![
            Pattern::compile("src/**", false).expect("ok"),
            Pattern::compile("!src/**", false).expect("ok"),
        ];
        assert!(!scope_could_match(&canceling));
        let docs_only = vec![Pattern::compile("docs/**", false).expect("ok")];
        assert!(scope_matches_any_file(
            &docs_only,
            &["docs/rules/auth.md".to_string()]
        ));
        assert!(!scope_matches_any_file(
            &docs_only,
            &["src/main.rs".to_string()]
        ));
    }
}
