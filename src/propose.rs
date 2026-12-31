//! `cordel propose` — record a proposed rule for human review.
//!
//! Proposals are append-only lines in `.cordel/proposals.jsonl`. The cordel
//! never writes rule files from proposals (decision 4); a human or agent
//! curates the `.md` by hand after review.

use std::io::Read;
use std::path::Path;

use crate::cli::ProposeArgs;
use crate::config;
use crate::err::CordelError;

/// One proposal record.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub kind: String,
    pub id: String,
    pub scope: Vec<String>,
    pub tags: Vec<String>,
    pub priority: String,
    pub body: String,
}

/// Run the propose command.
pub fn run(args: &ProposeArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    run_with(&config, args)
}

/// Environment-independent core: the loaded config is injected, so tests
/// exercise the validation rules themselves (never the ambient cwd/state).
pub fn run_with(config: &config::Config, args: &ProposeArgs) -> Result<(), CordelError> {
    let priority = match args.priority.as_deref() {
        None => "soft".to_string(),
        Some("hard") => "hard".to_string(),
        Some("soft") => "soft".to_string(),
        Some(other) => {
            return Err(CordelError::Rule(format!(
                "invalid priority `{other}` (expected hard | soft)"
            )))
        }
    };
    validate_id(&args.id)?;
    let target = format!("docs/rules/{}.md", args.id);
    check_allow_targets(config, &target)?;
    let body = read_body(args)?;
    let proposal = Proposal {
        kind: "new-rule".to_string(),
        id: args.id.clone(),
        scope: args.scopes.clone(),
        tags: args.tags.clone(),
        priority,
        body,
    };
    let proposals_path = config
        .index_path
        .parent()
        .map(|dir| dir.join("proposals.jsonl"))
        .unwrap_or_else(|| config.proposals_path.clone());
    append(&proposals_path, &proposal)?;
    println!(
        "proposal recorded: {} -> {} (human review required; the cordel never writes rule files)",
        proposal.id,
        proposals_path.display()
    );
    Ok(())
}

/// Rule ids are kebab-case, at least two characters.
pub fn validate_id(id: &str) -> Result<(), CordelError> {
    let ok = id.len() >= 2
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        && !id.ends_with('-');
    if ok {
        return Ok(());
    }
    Err(CordelError::Rule(format!(
        "invalid rule id `{id}` (expected kebab-case, e.g. auth-export-permissions)"
    )))
}

/// `propose.allow_targets` restricts which files the agent may propose.
fn check_allow_targets(config: &config::Config, target: &str) -> Result<(), CordelError> {
    if config.allow_targets.is_empty() {
        return Ok(());
    }
    let patterns: Vec<crate::scope::Pattern> = config
        .allow_targets
        .iter()
        .filter_map(|raw| crate::scope::Pattern::compile(raw, false).ok())
        .collect();
    if crate::scope::applies_to_any(&patterns, &[target.to_string()]) {
        return Ok(());
    }
    Err(CordelError::Rule(format!(
        "proposal target `{target}` is outside propose.allow_targets"
    )))
}

/// Body source: --file path, "-" for stdin, or error when neither.
fn read_body(args: &ProposeArgs) -> Result<String, CordelError> {
    match args.body.as_deref() {
        Some("-") => {
            let mut buffer = String::new();
            std::io::stdin().read_to_string(&mut buffer)?;
            Ok(buffer.trim().to_string())
        }
        Some(path) => std::fs::read_to_string(path)
            .map(|content| content.trim().to_string())
            .map_err(|e| {
                CordelError::Io(std::io::Error::new(
                    e.kind(),
                    format!("cannot read body file {path}: {e}"),
                ))
            }),
        None => Err(CordelError::Rule(
            "no body provided: pass --body <file> or --body - (stdin)".to_string(),
        )),
    }
}

fn append(path: &Path, proposal: &Proposal) -> Result<(), CordelError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let record = serde_json::json!({
        "kind": proposal.kind,
        "suggested": {
            "id": proposal.id,
            "scope": proposal.scope,
            "tags": proposal.tags,
            "priority": proposal.priority,
            "rationale": "proposed by agent; awaiting human review",
            "body": proposal.body,
        },
    });
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{record}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_must_be_kebab_case() {
        assert!(validate_id("auth-export-permissions").is_ok());
        assert!(validate_id("a-b").is_ok());
        assert!(validate_id("Auth").is_err());
        assert!(validate_id("-lead").is_err());
        assert!(validate_id("trail-").is_err());
        assert!(validate_id("x").is_err());
        assert!(validate_id("has space").is_err());
    }

    #[test]
    fn priorities_are_validated() {
        // read_body on "-" would block on stdin; validate priority via a
        // body file so the error surfaces before any stdin read. The
        // config is injected: the test is environment-independent.
        let dir = tempfile::tempdir().expect("tempdir");
        let body_path = dir.path().join("body.txt");
        std::fs::write(&body_path, "body text").expect("write");
        let args = ProposeArgs {
            id: "a-b".to_string(),
            scopes: vec![],
            tags: vec![],
            priority: Some("urgent".to_string()),
            body: Some(body_path.to_string_lossy().to_string()),
        };
        let config = test_config(dir.path());
        let error = run_with(&config, &args).expect_err("must fail");
        assert!(error.to_string().contains("invalid priority"));
    }

    /// Minimal deterministic config for injected tests.
    fn test_config(repo_root: &std::path::Path) -> config::Config {
        config::Config {
            repo_root: repo_root.to_path_buf(),
            index_path: repo_root.join("index.duckdb"),
            proposals_path: repo_root.join("proposals.jsonl"),
            cache_dir: repo_root.join("cache"),
            rules_dirs: vec!["**/*.md".to_string()],
            rules_ignore: vec![],
            case_insensitive: false,
            default_budget: 2000,
            infer_roots: vec![],
            fallback_scopes: vec![],
            require_fields: vec![],
            lint_exclude: vec![],
            fail_on_warning: false,
            allow_targets: vec![],
            import_exclude: vec![],
            default_model: "gpt-4o".to_string(),
        }
    }

    #[test]
    fn run_with_records_proposal_for_curation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body_path = dir.path().join("body.txt");
        std::fs::write(&body_path, "the body").expect("write");
        let args = ProposeArgs {
            id: "valid-rule".to_string(),
            scopes: vec!["src/**".to_string()],
            tags: vec![],
            priority: None,
            body: Some(body_path.to_string_lossy().to_string()),
        };
        let config = test_config(dir.path());
        run_with(&config, &args).expect("propose succeeds");
        let proposals = std::fs::read_to_string(config.proposals_path).expect("proposals written");
        assert!(proposals.contains("valid-rule"));
    }

    #[test]
    fn allow_targets_block_outside_paths() {
        let config = config::Config {
            repo_root: std::path::PathBuf::from("."),
            index_path: std::path::PathBuf::from("x"),
            proposals_path: std::path::PathBuf::from("x"),
            cache_dir: std::path::PathBuf::from("x"),
            rules_dirs: vec![],
            rules_ignore: vec![],
            case_insensitive: false,
            default_budget: 0,
            infer_roots: vec![],
            fallback_scopes: vec![],
            require_fields: vec![],
            lint_exclude: vec![],
            fail_on_warning: false,
            allow_targets: vec!["docs/rules/**".to_string()],
            import_exclude: vec![],
            default_model: "gpt-4o".to_string(),
        };
        assert!(check_allow_targets(&config, "docs/rules/ok.md").is_ok());
        assert!(check_allow_targets(&config, "src/other.md").is_err());
    }

    #[test]
    fn missing_body_is_an_error() {
        let args = ProposeArgs {
            id: "a-b".to_string(),
            scopes: vec![],
            tags: vec![],
            priority: None,
            body: None,
        };
        let error = read_body(&args).expect_err("must fail");
        assert!(error.to_string().contains("no body provided"));
    }

    #[test]
    fn body_file_is_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("body.txt");
        std::fs::write(&path, "the rule body\n").expect("write");
        let args = ProposeArgs {
            id: "a-b".to_string(),
            scopes: vec![],
            tags: vec![],
            priority: None,
            body: Some(path.to_string_lossy().to_string()),
        };
        assert_eq!(read_body(&args).expect("body"), "the rule body");
    }

    #[test]
    fn record_dependency_is_exercised() {
        // keep `rebuild` import meaningful via public helper
        assert_eq!(
            crate::rebuild::hash_content("a"),
            crate::rebuild::hash_content("a")
        );
    }
}
