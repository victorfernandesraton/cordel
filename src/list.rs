//! `cordel list` — rules (and artifacts) that apply to a path or tag.
//!
//! Same scope engine as `context`, inverse direction: the caller provides
//! the path, the CLI returns matching rules.

use duckdb::Connection;

use crate::cli::{Kind, ListArgs};
use crate::config;
use crate::err::CordelError;
use crate::index::{self, RuleRow};
use crate::scope::{self, Pattern};

/// Run the list command.
pub fn run(args: &ListArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let connection = index::open(&config.index_path)?;
    let mut rules = index::load_rules(&connection, true)?;
    filter_by_kind(&connection, &mut rules, args.kind)?;
    filter_by_class(&mut rules, &args.class);
    filter_by_tag(&mut rules, &args.tag);
    if let Some(scope) = &args.scope {
        filter_by_scope(&mut rules, scope, config.case_insensitive)?;
    }
    print_rules(&rules);
    Ok(())
}

fn filter_by_tag(rules: &mut Vec<RuleRow>, tag: &Option<String>) {
    if let Some(tag) = tag {
        let lowered = tag.to_ascii_lowercase();
        rules.retain(|rule| {
            rule.tags
                .iter()
                .any(|candidate| candidate.to_ascii_lowercase() == lowered)
        });
    }
}

/// Class filter: rule (injectable) or reference (searchable only).
fn filter_by_class(rules: &mut Vec<RuleRow>, class: &Option<String>) {
    if let Some(class) = class {
        rules.retain(|rule| rule.kind == *class);
    }
}

/// Kind filter queries the index artifacts; "rule" keeps everything.
fn filter_by_kind(
    connection: &Connection,
    rules: &mut Vec<RuleRow>,
    kind: Option<Kind>,
) -> Result<(), CordelError> {
    let Some(kind) = kind else {
        return Ok(());
    };
    if kind == Kind::Rule {
        return Ok(());
    }
    let artifact_kind = match kind {
        Kind::Table => "table",
        Kind::Diagram => "diagram",
        _ => "image",
    };
    let ids = index::rules_with_artifact(connection, artifact_kind)?;
    rules.retain(|rule| ids.contains(&rule.id));
    Ok(())
}

fn filter_by_scope(
    rules: &mut Vec<RuleRow>,
    scope: &str,
    case_insensitive: bool,
) -> Result<(), CordelError> {
    // A concrete path matches rules whose scope applies to it; a glob-like
    // argument (contains * or {) is matched against rule scopes directly.
    let as_scope_target = !scope.contains('*') && !scope.contains('{');
    if !as_scope_target {
        // glob argument: a rule matches when one of its own patterns
        // matches the argument read as a literal path
        rules.retain(|rule| {
            let patterns = compile(rule, case_insensitive);
            !patterns.is_empty() && patterns.iter().any(|p| p.matches(scope))
        });
        return Ok(());
    }
    rules.retain(|rule| {
        let patterns = compile(rule, case_insensitive);
        patterns.is_empty() || scope::applies_to_any(&patterns, &[scope.to_string()])
    });
    Ok(())
}

fn compile(rule: &RuleRow, case_insensitive: bool) -> Vec<Pattern> {
    rule.scopes
        .iter()
        .filter_map(|raw| Pattern::compile(raw, case_insensitive).ok())
        .collect()
}

fn print_rules(rules: &[RuleRow]) {
    if rules.is_empty() {
        println!("no matching rules");
        return;
    }
    println!("{:<32} {:<6} {:<24} source", "id", "prio", "scope");
    for rule in rules {
        let scope_display = if rule.scopes.is_empty() {
            "**".to_string()
        } else {
            rule.scopes.join(",")
        };
        println!(
            "{:<32} {:<6} {:<24} {}",
            rule.id, rule.priority, scope_display, rule.source_path
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, tags: &[&str], scopes: &[&str]) -> RuleRow {
        RuleRow {
            id: id.to_string(),
            source_path: format!("docs/rules/{id}.md"),
            priority: "soft".to_string(),
            status: "active".to_string(),
            kind: "rule".to_string(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            rationale: String::new(),
            body: String::new(),
            token_count: 0,
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        }
    }

    #[test]
    fn tag_filter_is_case_insensitive() {
        let mut rules = vec![rule("auth", &["Auth"], &["**"])];
        filter_by_tag(&mut rules, &Some("auth".to_string()));
        assert_eq!(rules.len(), 1);
        filter_by_tag(&mut rules, &Some("db".to_string()));
        assert!(rules.is_empty());
    }

    #[test]
    fn scope_target_matches_applicable_rules() {
        let mut rules = vec![rule("auth", &[], &["src/api/**"])];
        filter_by_scope(&mut rules, "src/api/mod.py", false).expect("filter");
        assert_eq!(rules.len(), 1);
        let mut rules = vec![rule("other", &[], &["docs/**"])];
        filter_by_scope(&mut rules, "src/api/mod.py", false).expect("filter");
        assert!(rules.is_empty());
    }

    #[test]
    fn rules_without_scope_survive_any_target() {
        let mut rules = vec![rule("global", &[], &[])];
        filter_by_scope(&mut rules, "whatever/x.py", false).expect("filter");
        assert_eq!(rules.len(), 1);
    }

    #[test]
    fn glob_argument_matches_rule_scopes_directly() {
        let mut rules = vec![rule("auth", &[], &["src/api/**"])];
        filter_by_scope(&mut rules, "src/api/**", false).expect("filter");
        assert_eq!(rules.len(), 1);
        let mut rules = vec![rule("other", &[], &["docs/**"])];
        filter_by_scope(&mut rules, "src/api/**", false).expect("filter");
        assert!(rules.is_empty());
    }
}
