//! `cordel rebuild` — expand `rules.dirs`, parse and index every rule file.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::cli;
use crate::config::{self, Config};
use crate::err::CordelError;
use crate::frontmatter::{self, Frontmatter, Kind, Priority, Status};
use crate::index::{self, RuleRecord};
use crate::md;
use crate::scope::{self, Pattern};
use crate::tokens;

/// Run the rebuild command.
pub fn run(args: &cli::RebuildArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if args.list {
        return list(&config);
    }
    rebuild(&config)
}

/// Expand the source globs and print what matched (no indexing).
fn list(config: &Config) -> Result<(), CordelError> {
    let files = expand_sources(config)?;
    println!("rules.dirs expanded to {} file(s):", files.len());
    for file in &files {
        println!("  {file}");
    }
    Ok(())
}

/// Full rebuild: walk, parse, index, compute token counts.
fn rebuild(config: &Config) -> Result<(), CordelError> {
    let connection = index::open(&config.index_path)?;
    index::truncate(&connection)?;

    let counter = tokens::Counter::for_model(&config.default_model);
    let files = expand_sources(config)?;
    let mut indexed = 0usize;
    let mut skipped = 0usize;

    for relative in &files {
        let path = config.repo_root.join(relative);
        let content = std::fs::read_to_string(&path)
            .map_err(|e| CordelError::Rule(format!("cannot read {relative}: {e}")))?;
        let (yaml, body) = match frontmatter::split(&content) {
            Some(parts) => parts,
            None => {
                skipped += 1;
                continue;
            }
        };
        let front = parse_front(yaml, relative, &config.require_fields)?;
        if front.status != Status::Active {
            // deprecated/proposal rules stay on disk, out of the index
            skipped += 1;
            continue;
        }
        let extracted = md::extract(body);
        let token_count = counter.count(body);
        let record = RuleRecord {
            id: front.id.clone(),
            source_path: relative.clone(),
            hash: hash_content(&content),
            priority: priority_str(front.priority),
            status: status_str(front.status),
            kind: kind_str(front.kind),
            tags: front.tags.clone(),
            rationale: front.rationale.clone(),
            body: body.trim().to_string(),
            token_count,
            scopes: front.scope.unwrap_or_default(),
        };
        index::insert_rule(
            &connection,
            &record,
            &extracted.tables,
            &extracted.blocks,
            &extracted.images,
        )?;
        indexed += 1;
    }
    let proposals = crate::proposals::refresh(config)?;
    println!(
        "rebuild complete: {indexed} rule(s) indexed, {skipped} skipped, tokenizer {}{}",
        counter.prefix(),
        counter.model(),
    );
    if proposals.written > 0 {
        println!(
            "proposals: {} new candidate(s) in .cordel/proposals.jsonl (curate them)",
            proposals.written
        );
    }
    Ok(())
}

fn parse_front(
    yaml: &str,
    relative: &str,
    required: &[String],
) -> Result<Frontmatter, CordelError> {
    frontmatter::parse(yaml, required).map_err(|e| CordelError::Rule(format!("{relative}: {e}")))
}

fn priority_str(priority: Priority) -> String {
    match priority {
        Priority::Hard => "hard".to_string(),
        Priority::Soft => "soft".to_string(),
    }
}

fn kind_str(kind: Kind) -> String {
    match kind {
        Kind::Rule => "rule".to_string(),
        Kind::Reference => "reference".to_string(),
    }
}

fn status_str(status: Status) -> String {
    match status {
        Status::Active => "active".to_string(),
        Status::Deprecated => "deprecated".to_string(),
        Status::Proposal => "proposal".to_string(),
    }
}

pub fn hash_content(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    format!("{digest:x}")
}

/// Walk the repo respecting the project's own `.gitignore` (plus hidden
/// entries skipped) — the engine adapts to how the project already
/// organizes itself; no hardcoded paths (design 17/18: zero fixed paths
/// beyond the config location).
fn gitignore_walk(config: &Config) -> Vec<String> {
    let walker = ignore::WalkBuilder::new(&config.repo_root)
        .follow_links(false)
        .hidden(true)
        .require_git(false)
        .build();
    let mut files = Vec::new();
    for entry in walker.filter_map(|entry| entry.ok()) {
        let is_file = entry
            .file_type()
            .map(|file_type| file_type.is_file())
            .unwrap_or(false);
        if !is_file {
            continue;
        }
        let relative = relative_path(&config.repo_root, entry.path());
        if relative.is_empty() {
            continue;
        }
        files.push(relative);
    }
    files.sort();
    files
}

/// Expand `rules.dirs` over the repo tree applying `rules.ignore` first.
///
/// Both fields use gitignore-style patterns with `!` negation; last match
/// wins inside each list. Paths in the result are repo-root relative.
pub fn expand_sources(config: &Config) -> Result<Vec<String>, CordelError> {
    let include = compile_list(&config.rules_dirs, config.case_insensitive)?;
    let exclude = compile_list(&config.rules_ignore, config.case_insensitive)?;

    let mut files = Vec::new();
    for relative in gitignore_walk(config) {
        if scope::evaluate(&exclude, &relative) == scope::Outcome::Applies {
            continue;
        }
        if scope::evaluate(&include, &relative) == scope::Outcome::Applies {
            files.push(relative);
        }
    }
    files.sort();
    Ok(files)
}

/// All files under the repo root (gitignore-respecting, minus
/// `rules.ignore`), for orphan checks and import scans.
pub fn walk_repo(config: &Config) -> Result<Vec<String>, CordelError> {
    let exclude = compile_list(&config.rules_ignore, config.case_insensitive)?;
    let mut files = Vec::new();
    for relative in gitignore_walk(config) {
        if scope::evaluate(&exclude, &relative) == scope::Outcome::Applies {
            continue;
        }
        files.push(relative);
    }
    files.sort();
    Ok(files)
}

fn compile_list(patterns: &[String], case_insensitive: bool) -> Result<Vec<Pattern>, CordelError> {
    patterns
        .iter()
        .map(|raw| Pattern::compile(raw, case_insensitive))
        .collect::<Result<Vec<_>, String>>()
        .map_err(CordelError::Config)
}

fn relative_path(repo_root: &Path, path: &Path) -> String {
    let stripped = path.strip_prefix(repo_root).unwrap_or(path);
    stripped.to_string_lossy().replace('\\', "/")
}
