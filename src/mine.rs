//! `cordel mine` — instant layout inventory for agents.
//!
//! Groups every markdown file by path/subpath cluster with counts,
//! frontmatter adoption status, kind hints and heading samples. The
//! harness/LLM uses this JSON to decide how the config organization
//! should look per project; humans get the text view. Zero fixed paths:
//! the report adapts to whatever layout exists (design 18).

use std::collections::BTreeMap;

use crate::cli::MineArgs;
use crate::config::{self, Config};
use crate::err::CordelError;
use crate::index;
use crate::rebuild;

/// One path cluster of the layout inventory.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    pub path: String,
    pub files: usize,
    pub with_frontmatter: usize,
    pub kind_hint: String,
    pub moat_candidates: Vec<String>,
    pub headings: Vec<String>,
}

/// Full inventory result.
#[derive(Debug, Clone, PartialEq)]
pub struct Inventory {
    pub clusters: Vec<Cluster>,
    pub total_md: usize,
}

/// Run the mine command.
pub fn run(args: &MineArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    let inventory = inventory(&config, args.depth);
    match args.format {
        crate::cli::Format::Json => {
            let json = serde_json::to_string_pretty(&to_json(&inventory))
                .unwrap_or_else(|_| "{}".to_string());
            println!("{json}");
        }
        _ => print_text(&inventory),
    }
    Ok(())
}

/// Build the layout inventory (gitignore-respecting walk, no fixed paths).
pub fn inventory(config: &Config, depth: usize) -> Inventory {
    let corpus: std::collections::HashSet<String> = rebuild::expand_sources(config)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let indexed: std::collections::HashSet<String> = match index::open(&config.index_path) {
        Ok(connection) => index::load_rules(&connection, true)
            .unwrap_or_default()
            .into_iter()
            .map(|rule| rule.source_path)
            .collect(),
        Err(_) => std::collections::HashSet::new(),
    };

    let mut clusters: BTreeMap<String, Cluster> = BTreeMap::new();
    let mut total_md = 0usize;
    for relative in rebuild::walk_repo(config).unwrap_or_default() {
        if !relative.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        if crate::proposals::is_noise_basename(&relative) {
            continue;
        }
        total_md += 1;
        let key = cluster_key(&relative, depth);
        let entry = clusters.entry(key.clone()).or_insert_with(|| Cluster {
            path: key,
            files: 0,
            with_frontmatter: 0,
            kind_hint: String::new(),
            moat_candidates: Vec::new(),
            headings: Vec::new(),
        });
        entry.files += 1;
        let content = std::fs::read_to_string(config.repo_root.join(&relative)).unwrap_or_default();
        let has_front = crate::frontmatter::split(&content).is_some();
        if has_front {
            entry.with_frontmatter += 1;
        }
        if !has_front && !relative.contains('/') {
            // root-level md without frontmatter: legacy moat material
            entry.moat_candidates.push(relative.clone());
        }
        if entry.kind_hint.is_empty() {
            entry.kind_hint = crate::proposals::infer_kind(&relative, "");
        }
        if entry.headings.len() < 3 && (has_front || corpus.contains(&relative)) {
            if let Some(headings) = sample_headings(&content) {
                for heading in headings {
                    if !entry.headings.contains(&heading) {
                        entry.headings.push(heading);
                    }
                }
            }
        }
        let _ = indexed;
    }
    let mut list: Vec<Cluster> = clusters.into_values().collect();
    list.sort_by(|a, b| a.path.cmp(&b.path));
    Inventory {
        clusters: list,
        total_md,
    }
}

/// Cluster key: first `depth` path segments; root files share "(root)".
fn cluster_key(relative: &str, depth: usize) -> String {
    let segments: Vec<&str> = relative.split('/').collect();
    if segments.len() <= depth {
        return "(root)".to_string();
    }
    segments[..depth].join("/")
}

/// First up-to-3 headings of a markdown file.
fn sample_headings(content: &str) -> Option<Vec<String>> {
    let options = pulldown_cmark::Options::empty();
    let parser = pulldown_cmark::Parser::new_ext(content, options);
    let mut headings = Vec::new();
    let mut in_heading = false;
    let mut current = String::new();
    for event in parser {
        match event {
            pulldown_cmark::Event::Start(pulldown_cmark::Tag::Heading { .. }) => {
                in_heading = true;
                current = String::new();
            }
            pulldown_cmark::Event::End(pulldown_cmark::TagEnd::Heading(_)) => {
                in_heading = false;
                let text = current.trim().to_string();
                if !text.is_empty() {
                    headings.push(text);
                }
                if headings.len() >= 3 {
                    break;
                }
            }
            pulldown_cmark::Event::Text(text) if in_heading => current.push_str(&text),
            _ => {}
        }
    }
    if headings.is_empty() {
        None
    } else {
        Some(headings)
    }
}

fn to_json(inventory: &Inventory) -> serde_json::Value {
    let clusters: Vec<serde_json::Value> = inventory
        .clusters
        .iter()
        .map(|cluster| {
            serde_json::json!({
                "path": cluster.path,
                "files": cluster.files,
                "with_frontmatter": cluster.with_frontmatter,
                "kind_hint": cluster.kind_hint,
                "moat_candidates": cluster.moat_candidates,
                "headings": cluster.headings,
            })
        })
        .collect();
    serde_json::json!({
        "clusters": clusters,
        "totals": { "md_files": inventory.total_md, "clusters": inventory.clusters.len() }
    })
}

fn print_text(inventory: &Inventory) {
    println!(
        "layout inventory: {} md file(s) in {} cluster(s)\n",
        inventory.total_md,
        inventory.clusters.len()
    );
    for cluster in &inventory.clusters {
        println!(
            "  {:<24} files={} frontmatter={}",
            cluster.path, cluster.files, cluster.with_frontmatter
        );
        println!("    kind_hint: {}", cluster.kind_hint);
        if !cluster.moat_candidates.is_empty() {
            println!(
                "    moat candidates: {} (run `cordel import` — the import logic is now part of init/rebuild)",
                cluster.moat_candidates.join(", ")
            );
        }
        for heading in &cluster.headings {
            println!("    · {heading}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_of(dir: &std::path::Path) -> Config {
        Config {
            repo_root: dir.to_path_buf(),
            index_path: dir.join("x.duckdb"),
            proposals_path: dir.join("proposals.jsonl"),
            cache_dir: dir.join("cache"),
            rules_dirs: vec!["**/*.md".to_string()],
            rules_ignore: vec![],
            case_insensitive: false,
            default_budget: 0,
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
    fn cluster_key_depth_two() {
        assert_eq!(cluster_key("docs/adr/x.md", 2), "docs/adr");
        assert_eq!(cluster_key("README.md", 2), "(root)");
        assert_eq!(cluster_key("docs/specs/a/b.md", 1), "docs");
    }

    #[test]
    fn inventory_groups_by_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        for path in [
            "docs/adr/adr1.md",
            "docs/adr/adr2.md",
            "docs/specs/s.md",
            "README.md",
        ] {
            let full = dir.path().join(path);
            std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
            std::fs::write(&full, "## Heading One\n\ntext\n").expect("write");
        }
        let inventory = inventory(&config_of(dir.path()), 2);
        assert_eq!(inventory.total_md, 4);
        assert_eq!(inventory.clusters.len(), 3);
        let adr = inventory
            .clusters
            .iter()
            .find(|cluster| cluster.path == "docs/adr")
            .expect("adr cluster");
        assert_eq!(adr.files, 2);
        assert_eq!(adr.kind_hint, "rule");
        assert_eq!(adr.headings, vec!["Heading One".to_string()]);
        let root = inventory
            .clusters
            .iter()
            .find(|cluster| cluster.path == "(root)")
            .expect("root cluster");
        assert_eq!(root.moat_candidates, vec!["README.md".to_string()]);
    }

    #[test]
    fn inventory_counts_frontmatter_adoption() {
        let dir = tempfile::tempdir().expect("tempdir");
        let full = dir.path().join("docs/adr/adopted.md");
        std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        std::fs::write(&full, "---\nid: a\n---\n## Adopted\n").expect("write");
        let inventory = inventory(&config_of(dir.path()), 2);
        let adr = &inventory.clusters[0];
        assert_eq!(adr.with_frontmatter, 1);
    }
}
