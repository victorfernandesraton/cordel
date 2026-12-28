//! `cordel dupes` — detect potential conflicts between active rules.
//!
//! Heuristic v1, zero external API (design 18): two rules are a potential
//! conflict when their scopes overlap (a positive pattern of one matches,
//! as a path, the scope engine of the other) AND their content overlaps
//! (shared tags or at least `--min-words` shared body words). Reports are
//! advisory: real allow/deny conflicts need human judgment.

use std::collections::HashSet;

use crate::cli::DupesArgs;
use crate::config;
use crate::err::CordelError;
use crate::index::{self, RuleRow};
use crate::scope::{self, Outcome, Pattern};

/// Content overlap between two rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContentOverlap {
    pub tags: Vec<String>,
    pub words: Vec<String>,
}

impl ContentOverlap {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.words.is_empty()
    }
}

/// Positive patterns of a scope list (negatives do not declare territory).
pub fn positives(scopes: &[String]) -> Vec<String> {
    scopes
        .iter()
        .filter(|raw| !raw.trim_start().starts_with('!'))
        .cloned()
        .collect()
}

/// True when the scopes of two rules can apply to the same path.
///
/// Direction A->B: A's positive patterns, read as sample paths, evaluated
/// against B's full scope engine. Both directions are probed.
pub fn scope_overlap(a_scopes: &[String], b_scopes: &[String], case_insensitive: bool) -> bool {
    overlap_direction(a_scopes, b_scopes, case_insensitive)
        || overlap_direction(b_scopes, a_scopes, case_insensitive)
}

fn overlap_direction(from: &[String], against: &[String], case_insensitive: bool) -> bool {
    let against_patterns = compile(against, case_insensitive);
    if against_patterns.is_empty() {
        // rule without scope applies everywhere: overlaps with anything
        return true;
    }
    for sample in positives(from) {
        if scope::evaluate(&against_patterns, &sample) == Outcome::Applies {
            return true;
        }
    }
    false
}

fn compile(scopes: &[String], case_insensitive: bool) -> Vec<Pattern> {
    scopes
        .iter()
        .filter_map(|raw| Pattern::compile(raw, case_insensitive).ok())
        .collect()
}

/// Shared tags and shared body words (lowercase, length > 2).
pub fn content_overlap(a: &RuleRow, b: &RuleRow) -> ContentOverlap {
    let a_tags: HashSet<String> = a.tags.iter().map(|tag| tag.to_ascii_lowercase()).collect();
    let b_tags: HashSet<String> = b.tags.iter().map(|tag| tag.to_ascii_lowercase()).collect();
    let tags: Vec<String> = a_tags.intersection(&b_tags).cloned().collect();
    let tags = sort_ci(tags);

    let a_words: HashSet<String> = words(&a.body);
    let b_words: HashSet<String> = words(&b.body);
    let words: Vec<String> = a_words.intersection(&b_words).cloned().collect();
    let words = sort_ci(words);
    ContentOverlap { tags, words }
}

/// Body words (lowercase, length > 3 to skip filler like `the`).
///
/// The id is deliberately excluded: id words are identity, not content.
pub fn words(body: &str) -> HashSet<String> {
    body.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 3)
        .map(String::from)
        .collect()
}

fn sort_ci(mut values: Vec<String>) -> Vec<String> {
    values.sort_by_key(|value| value.to_ascii_lowercase());
    values
}

/// One potential conflict pair, ready for output.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub first: String,
    pub second: String,
    pub sample_scope: Option<String>,
    pub overlap: ContentOverlap,
}

impl Conflict {
    pub fn is_reportable(&self, min_words: usize) -> bool {
        !self.overlap.tags.is_empty() || self.overlap.words.len() >= min_words
    }
}

/// Compare every active rule pair; returns reportable conflicts.
pub fn detect(rules: &[RuleRow], case_insensitive: bool, min_words: usize) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    for (index, first) in rules.iter().enumerate() {
        for second in rules.iter().skip(index + 1) {
            if !scope_overlap(&first.scopes, &second.scopes, case_insensitive) {
                continue;
            }
            let overlap = content_overlap(first, second);
            let sample_scope = first
                .scopes
                .first()
                .cloned()
                .or_else(|| second.scopes.first().cloned());
            let conflict = Conflict {
                first: first.id.clone(),
                second: second.id.clone(),
                sample_scope,
                overlap,
            };
            if conflict.is_reportable(min_words) {
                conflicts.push(conflict);
            }
        }
    }
    conflicts
}

/// Run the dupes command.
pub fn run(args: &DupesArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let connection = index::open(&config.index_path)?;
    let rules = index::load_rules(&connection, false)?;
    let conflicts = detect(&rules, config.case_insensitive, args.min_words);
    if conflicts.is_empty() {
        println!(
            "no potential duplicates detected across {} rule(s)",
            rules.len()
        );
        return Ok(());
    }
    println!(
        "{} potential conflict(s) among {} rule(s):",
        conflicts.len(),
        rules.len()
    );
    for conflict in &conflicts {
        println!("  {} <-> {}", conflict.first, conflict.second);
        if let Some(sample) = &conflict.sample_scope {
            println!("    scopes overlap near: {sample}");
        }
        if !conflict.overlap.tags.is_empty() {
            println!("    shared tags: {}", conflict.overlap.tags.join(", "));
        }
        if !conflict.overlap.words.is_empty() {
            println!("    shared words: {}", conflict.overlap.words.join(", "));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, scopes: &[&str], tags: &[&str], body: &str) -> RuleRow {
        RuleRow {
            id: id.to_string(),
            source_path: format!("docs/rules/{id}.md"),
            priority: "soft".to_string(),
            status: "active".to_string(),
            kind: "rule".to_string(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            rationale: String::new(),
            body: body.to_string(),
            token_count: 0,
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        }
    }

    #[test]
    fn positives_drops_negations() {
        assert_eq!(
            positives(&["src/**".to_string(), "!src/legacy/**".to_string()]),
            vec!["src/**".to_string()]
        );
    }

    #[test]
    fn scope_overlap_detects_narrow_inside_wide() {
        let a = ["src/api/**".to_string()];
        let b = ["src/**".to_string()];
        assert!(scope_overlap(&a, &b, false));
    }

    #[test]
    fn scope_overlap_detects_identical_scopes() {
        let a = ["src/api/**".to_string()];
        let b = ["src/api/**".to_string()];
        assert!(scope_overlap(&a, &b, false));
    }

    #[test]
    fn disjoint_scopes_do_not_overlap() {
        let a = ["docs/**".to_string()];
        let b = ["src/**".to_string()];
        assert!(!scope_overlap(&a, &b, false));
    }

    #[test]
    fn negative_only_scope_overlaps_everything() {
        let a = ["!src/legacy/**".to_string()];
        let b = ["docs/**".to_string()];
        // b's positives as paths against a: !src/legacy does not match docs/**
        // a's positives as paths against b: docs/** matches "!src/legacy/**"
        // read as path? no. but a is negative-only -> applies everywhere
        assert!(scope_overlap(&a, &b, false));
    }

    #[test]
    fn scopeless_rule_overlaps_everything() {
        let a: [String; 0] = [];
        let b = ["src/**".to_string()];
        assert!(scope_overlap(&a, &b, false));
    }

    #[test]
    fn content_overlap_shared_tags_and_words() {
        let a = rule(
            "auth-export-a",
            &["src/**"],
            &["auth", "export"],
            "export endpoints require bearer token checks",
        );
        let b = rule(
            "auth-export-b",
            &["src/**"],
            &["auth"],
            "export endpoints always need token validation",
        );
        let overlap = content_overlap(&a, &b);
        assert_eq!(overlap.tags, vec!["auth".to_string()]);
        assert!(overlap.words.contains(&"export".to_string()));
        assert!(overlap.words.contains(&"endpoints".to_string()));
        assert!(overlap.words.contains(&"token".to_string()));
    }

    #[test]
    fn detect_reports_overlapping_pair() {
        let rules = vec![
            rule(
                "auth-a",
                &["src/api/**"],
                &["auth"],
                "export endpoints require approval",
            ),
            rule(
                "auth-b",
                &["src/api/**"],
                &["auth"],
                "export endpoints require approval",
            ),
            rule("docs", &["docs/**"], &["docs"], "readme rules only"),
        ];
        let conflicts = detect(&rules, false, 2);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].first, "auth-a");
        assert_eq!(conflicts[0].second, "auth-b");
    }

    #[test]
    fn detect_ignores_scopeless_content_only_rules_without_overlap() {
        let rules = vec![
            rule("a", &["src/**"], &["auth"], "auth rules for api"),
            rule("b", &["docs/**"], &["docs"], "docs rules only"),
        ];
        assert!(detect(&rules, false, 2).is_empty());
    }

    #[test]
    fn reportable_requires_tags_or_min_words() {
        let conflict = Conflict {
            first: "a".to_string(),
            second: "b".to_string(),
            sample_scope: None,
            overlap: ContentOverlap {
                tags: vec![],
                words: vec!["only".to_string()],
            },
        };
        assert!(!conflict.is_reportable(2));
        assert!(conflict.is_reportable(1));
        let tagged = Conflict {
            overlap: ContentOverlap {
                tags: vec!["auth".to_string()],
                words: vec![],
            },
            ..conflict
        };
        assert!(tagged.is_reportable(2));
    }
}
