//! `cordel import` — slice a legacy moat into proposals (no external API).
//!
//! Heuristic slicing: one rule candidate per `##` heading (or a single
//! candidate when the file has none). Scope is suggested from path-like
//! tokens found in the text; tags from heading words. Everything lands in
//! `proposals.jsonl` for human review — nothing is written to the corpus
//! (decision 4: the cordel never edits rule bodies, and import creates
//! nothing without review).

use std::path::Path;

use crate::cli::ImportArgs;
use crate::config;
use crate::err::CordelError;
use crate::rebuild;

/// One import candidate, as stored in proposals.jsonl.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub source_file: String,
    pub heading: String,
    pub id: String,
    pub scope: Vec<String>,
    pub tags: Vec<String>,
    pub priority: String,
    pub rationale: String,
    pub body: String,
}

/// Run the import command.
pub fn run(args: &ImportArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    let source = config.repo_root.join(&args.file);
    let content = std::fs::read_to_string(&source).map_err(|e| {
        CordelError::Io(std::io::Error::new(
            e.kind(),
            format!("cannot read {}: {e}", args.file),
        ))
    })?;
    let existing = existing_ids(&config)?;
    let candidates = slice(&args.file, &content);
    let proposals_path = config
        .index_path
        .parent()
        .map(|dir| dir.join("proposals.jsonl"))
        .unwrap_or_else(|| config.proposals_path.clone());

    let mut written = 0usize;
    let mut duplicates = 0usize;
    for candidate in &candidates {
        if existing.contains(&candidate.id) {
            duplicates += 1;
            continue;
        }
        append_proposal(&proposals_path, candidate)?;
        written += 1;
    }
    println!(
        "import: {} candidate(s) from {} -> {} ({} duplicate(s) skipped)",
        written,
        args.file,
        proposals_path.display(),
        duplicates
    );
    if written > 0 {
        println!("review the proposals and create the rule files by hand; import never writes to the corpus");
    }
    Ok(())
}

/// Collect ids already present in the index (avoid duplicate proposals).
fn existing_ids(config: &config::Config) -> Result<Vec<String>, CordelError> {
    if !config.index_path.is_file() {
        return Ok(Vec::new());
    }
    let connection = crate::index::open(&config.index_path)?;
    let rules = crate::index::load_rules(&connection)?;
    Ok(rules.into_iter().map(|rule| rule.id).collect())
}

/// Slice legacy content into candidates by `##` headings.
pub fn slice(source: &str, content: &str) -> Vec<Candidate> {
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            if let Some(section) = current.take() {
                sections.push(section);
            }
            current = Some((
                trimmed.strip_prefix("## ").unwrap_or("").trim().to_string(),
                Vec::new(),
            ));
            continue;
        }
        if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    if let Some(section) = current.take() {
        sections.push(section);
    }

    if sections.is_empty() {
        let body = content.trim().to_string();
        if body.is_empty() {
            return Vec::new();
        }
        return vec![candidate_from(source, "imported-rule", &body)];
    }
    sections
        .into_iter()
        .filter(|(_, lines)| !lines.iter().all(|line| line.trim().is_empty()))
        .map(|(heading, lines)| candidate_from(source, &heading, lines.join("\n").trim()))
        .collect()
}

/// Build one candidate with heuristic scope/tags/id from heading + body.
pub fn candidate_from(source: &str, heading: &str, body: &str) -> Candidate {
    let paths = extract_paths(body);
    let scope: Vec<String> = paths.iter().map(|path| format!("{path}/**")).collect();
    let tags = heading
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 3)
        .map(String::from)
        .collect();
    Candidate {
        source_file: source.to_string(),
        heading: heading.to_string(),
        id: slug(heading, source),
        scope,
        tags,
        priority: "soft".to_string(),
        rationale: format!("imported from {source}"),
        body: body.to_string(),
    }
}

/// Path-like tokens in text (contain `/` and look like repo paths).
pub fn extract_paths(body: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for token in body.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let token = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '.');
        if token.contains('/')
            && token.contains('.')
            && !token.contains("..")
            && !token.starts_with('/')
            && !paths.contains(&token.to_string())
        {
            paths.push(token.to_string());
        }
    }
    paths.truncate(4);
    paths
}

/// Kebab-case slug for a heading; source stem breaks ties.
pub fn slug(heading: &str, source: &str) -> String {
    let words: Vec<String> = heading
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(String::from)
        .collect();
    if words.is_empty() {
        let stem = Path::new(source)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("rule")
            .to_ascii_lowercase();
        return format!("{stem}-rule");
    }
    words.join("-")
}

/// Append one candidate as a proposal record.
fn append_proposal(path: &Path, candidate: &Candidate) -> Result<(), CordelError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let record = serde_json::json!({
        "kind": "import",
        "suggested": {
            "id": candidate.id,
            "scope": candidate.scope,
            "tags": candidate.tags,
            "priority": candidate.priority,
            "rationale": candidate.rationale,
            "body": candidate.body,
        },
        "source_file": candidate.source_file,
        "heading": candidate.heading,
    });
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{record}")?;
    Ok(())
}

/// expose hash helper indirectly used through rebuild in tests
#[allow(dead_code)]
fn _assert_dependency() {
    let _ = rebuild::hash_content("");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_by_headings() {
        let content =
            "intro\n## Auth rules\nuse bearer tokens\n\n## Export\nno exports without approval\n";
        let candidates = slice("CLAUDE.md", content);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].id, "auth-rules");
        assert_eq!(candidates[0].body, "use bearer tokens");
        assert_eq!(candidates[1].id, "export");
    }

    #[test]
    fn no_headings_gives_single_candidate() {
        let candidates = slice("AGENTS.md", "just some rules text");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, "imported-rule");
        assert_eq!(candidates[0].heading, "imported-rule");
    }

    #[test]
    fn empty_content_imports_nothing() {
        assert!(slice("AGENTS.md", "").is_empty());
        assert!(slice("AGENTS.md", "   \n").is_empty());
    }

    #[test]
    fn paths_in_body_suggest_scope() {
        let candidate = candidate_from("CLAUDE.md", "Auth", "see src/api/auth.py for the module");
        assert_eq!(candidate.scope, vec!["src/api/auth.py/**".to_string()]);
    }

    #[test]
    fn no_paths_means_always_on_suggestion() {
        let candidate = candidate_from("CLAUDE.md", "Style", "keep it tidy");
        assert!(candidate.scope.is_empty());
    }

    #[test]
    fn tags_come_from_heading_words() {
        let candidate = candidate_from("x.md", "Database Migrations", "body");
        assert_eq!(candidate.tags, vec!["database", "migrations"]);
    }

    #[test]
    fn slug_falls_back_to_source_stem() {
        assert_eq!(slug("!!!", "rules.md"), "rules-rule");
        assert_eq!(slug("Export API", "x.md"), "export-api");
    }

    #[test]
    fn extract_paths_limits_to_four() {
        let paths = extract_paths("a src/1.py src/2.py src/3.py src/4.py src/5.py");
        assert_eq!(paths.len(), 4);
    }

    #[test]
    fn paths_reject_absolute_and_parent_hops() {
        assert!(extract_paths("/etc/passwd ../secret").is_empty());
    }

    #[test]
    fn headings_without_body_are_dropped() {
        let candidates = slice("x.md", "## Empty\n## Real\ncontent here\n");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, "real");
    }

    #[test]
    fn heading_with_no_words_uses_stem_slug() {
        let candidate = candidate_from("CLAUDE.md", "###", "body");
        assert_eq!(candidate.id, "claude-rule");
        assert!(candidate.tags.is_empty());
    }

    #[test]
    fn append_proposal_creates_parent_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("deep/nested/proposals.jsonl");
        append_proposal(&path, &candidate_from("x.md", "Auth", "body")).expect("append");
        let content = std::fs::read_to_string(&path).expect("read");
        assert!(content.contains("\"kind\":\"import\""));
    }

    #[test]
    fn scope_suggestions_are_deduplicated() {
        let candidate = candidate_from("x.md", "Auth", "src/api/a.py and src/api/a.py again");
        assert_eq!(candidate.scope, vec!["src/api/a.py/**".to_string()]);
    }
}
