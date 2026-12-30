//! `cordel init` — repo-aware first-time setup.
//!
//! Scans the existing markdown layout (nothing is prescribed), writes the
//! config at the user-chosen location, merges state entries into
//! `.gitignore`, and refreshes proposals so the first migration list is
//! ready. Creates zero directories: rules live wherever the team
//! organizes them — frontmatter is the only opt-in marker (design 18).

use std::path::{Path, PathBuf};

use crate::cli::InitArgs;
use crate::config;
use crate::err::CordelError;
use crate::mine;
use crate::proposals;

/// Run the init command.
pub fn run(args: &InitArgs) -> Result<(), CordelError> {
    let repo_root = std::env::current_dir()?;
    // initialized = ANY valid config location, not just the chosen target
    let initialized = config::discover(&repo_root).is_some();
    let config_path = config_target(&repo_root, args.local);
    if initialized && !args.force {
        return Err(CordelError::Index(format!(
            "repo already initialized ({} exists); pass --force to overwrite the target {}",
            config::discover(&repo_root)
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            config_path.display()
        )));
    }

    let config = config_template();
    write_config(&config_path, &config)?;

    let gitignore_added = merge_gitignore(&repo_root)?;

    let resolved = crate::config::load()?;
    let summary = proposals::refresh(&resolved)?;

    print_report(
        &mine::inventory(&resolved, 2),
        &summary,
        &config_path,
        gitignore_added,
    );
    Ok(())
}

/// Default config location: `cordel.toml` at the current directory;
/// `--local` uses the encapsulated `.cordel/config.toml`.
pub fn config_target(repo_root: &Path, local: bool) -> PathBuf {
    if local {
        repo_root.join(".cordel").join("config.toml")
    } else {
        repo_root.join("cordel.toml")
    }
}

/// Default config content: repo-wide sources, vendoring excluded by the
/// engine through the project's own .gitignore.
pub fn config_template() -> String {
    let mut template = String::new();
    template.push_str("# cordel config — frontmatter is the marker, not the folder:\n");
    template.push_str("# any .md in the repo becomes a rule once it carries valid frontmatter\n");
    template.push_str("# (kind: rule is injectable; kind: reference is searchable only).\n");
    template.push_str("# Sources are repo-wide; exclusions come from the project's .gitignore\n");
    template.push_str("# plus the optional [rules] ignore list below.\n");
    template.push_str("[rules]\n");
    template.push_str("dirs = [\"**/*.md\"]\n");
    template.push_str("# ignore = [\"docs/archive/**\"]\n");
    template.push_str("\n[context]\n");
    template.push_str("default_budget = 2000\n");
    template.push_str("\n[tokens]\n");
    template.push_str("default_model = \"gpt-4o\"\n");
    template
}

fn write_config(path: &Path, content: &str) -> Result<(), CordelError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)?;
    Ok(())
}

/// Append missing state entries to `.gitignore` (idempotent).
pub fn merge_gitignore(repo_root: &Path) -> Result<usize, CordelError> {
    let entries = [".cordel/"];
    let path = repo_root.join(".gitignore");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let missing: Vec<&str> = entries
        .iter()
        .filter(|entry| !existing.lines().any(|line| line.trim() == **entry))
        .copied()
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }
    let mut updated = existing.clone();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str("# cordel derived state (index, proposals, stats, cache)\n");
    for entry in &missing {
        updated.push_str(entry);
        updated.push('\n');
    }
    std::fs::write(&path, updated)?;
    Ok(missing.len())
}

/// The stdout report: what was detected, what was written, what comes next.
fn print_report(
    inventory: &mine::Inventory,
    summary: &proposals::Summary,
    config_path: &Path,
    gitignore_added: usize,
) {
    println!(
        "cordel init: {} md file(s) in {} cluster(s)",
        inventory.total_md,
        inventory.clusters.len()
    );
    for cluster in &inventory.clusters {
        let hint = match cluster.kind_hint.as_str() {
            "rule" => "decision/normative material — add frontmatter (kind: rule) in place",
            "reference" => "reference material — add frontmatter (kind: reference) when adopted",
            _ => "unclassified",
        };
        println!(
            "  {:<24} files={} frontmatter={} — {hint}",
            cluster.path, cluster.files, cluster.with_frontmatter
        );
        if !cluster.moat_candidates.is_empty() {
            println!(
                "    moat candidates: {} — proposals were generated; curate them",
                cluster.moat_candidates.join(", ")
            );
        }
    }
    println!(
        "wrote {}",
        config_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| config_path.display().to_string())
    );
    if gitignore_added > 0 {
        println!(
            "updated .gitignore ({gitignore_added} state entr{})",
            if gitignore_added == 1 { "y" } else { "ies" }
        );
    }
    println!(
        "proposals: {} new candidate(s) in .cordel/proposals.jsonl",
        summary.written
    );
    println!();
    println!("frontmatter template for the first rule:");
    println!("  ---");
    println!("  id: my-first-rule");
    println!("  scope: [\"src/**\"]");
    println!("  tags: [example]");
    println!("  priority: soft");
    println!("  status: active");
    println!("  rationale: why this rule exists");
    println!("  ---");
    println!();
    println!("then: cordel rebuild && cordel lint && cordel context \"<task>\" --measure");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_target_respects_local_flag() {
        let root = Path::new("/repo");
        assert_eq!(
            config_target(root, false),
            PathBuf::from("/repo/cordel.toml")
        );
        assert_eq!(
            config_target(root, true),
            PathBuf::from("/repo/.cordel/config.toml")
        );
    }

    #[test]
    fn template_declares_repo_wide_sources() {
        let template = config_template();
        assert!(template.contains("dirs = [\"**/*.md\"]"));
        assert!(template.contains("frontmatter is the marker"));
        assert!(!template.contains("docs/rules"));
    }

    #[test]
    fn gitignore_merge_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(merge_gitignore(dir.path()).expect("merge"), 1);
        assert_eq!(merge_gitignore(dir.path()).expect("merge again"), 0);
        let content = std::fs::read_to_string(dir.path().join(".gitignore")).expect("read");
        assert!(content.contains(".cordel/"));
    }

    #[test]
    fn gitignore_merge_appends_to_existing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(".gitignore"), "/target\n").expect("write");
        merge_gitignore(dir.path()).expect("merge");
        let content = std::fs::read_to_string(dir.path().join(".gitignore")).expect("read");
        assert!(content.starts_with("/target\n"));
        assert!(content.contains(".cordel/"));
    }
}
