//! `cordel search` — lexical ranking over rules and artifacts; semantic
//! cosine ranking when embeddings were computed by `cordel embed`.

use crate::cli::SearchArgs;
use crate::config;
use crate::embed;
use crate::err::CordelError;
use crate::index::{self, RuleRow};
use crate::tokens::Counter;

/// Tokenize a query into lowercase words usable for lexical matching.
pub fn tokenize(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 2)
        .map(String::from)
        .collect()
}

/// Lexical score of a rule against query words.
pub fn score_rule(rule: &RuleRow, words: &[String]) -> usize {
    let mut haystack = format!("{} {}", rule.id, rule.rationale);
    for tag in &rule.tags {
        haystack.push(' ');
        haystack.push_str(tag);
    }
    haystack.push(' ');
    haystack.push_str(&rule.body);
    let lowered = haystack.to_ascii_lowercase();
    words.iter().filter(|word| lowered.contains(*word)).count()
}

/// Run the search command.
pub fn run(args: &SearchArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let connection = index::open(&config.index_path)?;
    if args.semantic {
        return semantic(&args.query, &connection);
    }
    lexical(&args.query, &connection)
}

fn lexical(query: &str, connection: &duckdb::Connection) -> Result<(), CordelError> {
    let words = tokenize(query);
    if words.is_empty() {
        println!("query has no searchable words");
        return Ok(());
    }
    let mut rules = index::load_rules(connection, true)?;
    rules.retain(|rule| score_rule(rule, &words) > 0);
    rules.sort_by(|a, b| {
        score_rule(b, &words)
            .cmp(&score_rule(a, &words))
            .then_with(|| a.id.cmp(&b.id))
    });

    let artifacts = index::search_artifacts(connection, &words)?;

    if rules.is_empty() && artifacts.is_empty() {
        println!("no matches for `{query}`");
        return Ok(());
    }
    for rule in &rules {
        println!(
            "rule  {}  {}  hits={}",
            rule.id,
            rule.source_path,
            score_rule(rule, &words)
        );
    }
    for artifact in &artifacts {
        println!(
            "{}  {}#{}  {}",
            artifact.kind, artifact.source_path, artifact.heading, artifact.text
        );
    }
    Ok(())
}

fn semantic(query: &str, connection: &duckdb::Connection) -> Result<(), CordelError> {
    let config = config::load()?;
    let embeddings = index::load_embeddings(connection, embed::DEFAULT_MODEL)?;
    if embeddings.is_empty() {
        println!("no embeddings stored: run `cordel embed` first");
        return Ok(());
    }
    let query_vector = embed::hashing_vector(query);
    let mut ranked: Vec<(String, String, f32)> = Vec::new();
    let rules = index::load_rules(connection, true)?;
    for embedding in &embeddings {
        let similarity = embed::cosine(&query_vector, &embedding.vector);
        if let Some(rule) = rules.iter().find(|rule| rule.id == embedding.rule_id) {
            ranked.push((rule.id.clone(), rule.source_path.clone(), similarity));
        }
    }
    ranked.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    if ranked.is_empty() {
        println!("no matches for `{query}`");
        return Ok(());
    }
    for (id, source, similarity) in &ranked {
        println!("rule  {id}  {source}  cos={similarity:.3}");
    }
    let counter = Counter::for_model(&config.default_model);
    let _ = counter;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, body: &str, tags: &[&str]) -> RuleRow {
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
            scopes: vec![],
        }
    }

    #[test]
    fn tokenize_filters_short_and_punctuation() {
        let words = tokenize("Add the export endpoint, now!");
        assert_eq!(words, vec!["add", "the", "export", "endpoint", "now"]);
    }

    #[test]
    fn lexical_score_counts_word_hits() {
        let auth = rule("auth-export", "export requires auth token", &["auth"]);
        let words = tokenize("export auth");
        assert_eq!(score_rule(&auth, &words), 2);
        assert_eq!(score_rule(&auth, &tokenize("unrelated")), 0);
    }

    #[test]
    fn empty_query_tokenizes_to_nothing() {
        assert!(tokenize(".. !!").is_empty());
    }
}
