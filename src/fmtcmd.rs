//! `cordel fmt` — normalize rule frontmatter; bodies preserved byte for
//! byte (decision 4: the cordel never rewrites rule bodies).
//!
//! Normalization: canonical field order, inline tag lists, scope globs
//! one per line with `!` items quoted. Scope ORDER is never changed:
//! matching is last-match-wins (design 6.1), so reordering would be a
//! semantic change, not formatting.

use crate::cli::FmtArgs;
use crate::config;
use crate::err::CordelError;
use crate::frontmatter::{self, Frontmatter, Priority, Status};
use crate::rebuild;

/// Run the fmt command.
pub fn run(args: &FmtArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    let files = rebuild::expand_sources(&config)?;
    let mut changed = Vec::new();
    for relative in &files {
        if let Some(file) = process(&config.repo_root.join(relative), relative, args)? {
            changed.push(file);
        }
    }
    if args.check {
        if changed.is_empty() {
            println!("fmt check: all rule files are normalized");
            return Ok(());
        }
        for file in &changed {
            eprintln!("would reformat: {file}");
        }
        return Err(CordelError::Index(format!(
            "{} file(s) need formatting",
            changed.len()
        )));
    }
    if changed.is_empty() {
        println!("fmt: nothing to do");
        return Ok(());
    }
    for file in &changed {
        println!("reformatted: {file}");
    }
    println!("fmt: {} file(s) normalized", changed.len());
    Ok(())
}

/// Process one rule file. Returns Some(relative) when content changed.
fn process(
    path: &std::path::Path,
    relative: &str,
    args: &FmtArgs,
) -> Result<Option<String>, CordelError> {
    let content = std::fs::read_to_string(path)?;
    let (yaml, _) = match frontmatter::split(&content) {
        Some(parts) => parts,
        None => {
            eprintln!("warning: {relative}: no frontmatter, skipped");
            return Ok(None);
        }
    };
    let front =
        frontmatter::parse(yaml, &[]).map_err(|e| CordelError::Rule(format!("{relative}: {e}")))?;
    let normalized = render_frontmatter(&front, args.preserve_order);
    let body_offset = find_body_offset(&content);
    let current_block = &content[..body_offset];
    if normalized == current_block {
        return Ok(None);
    }
    let body = &content[body_offset..];
    let updated = format!("{normalized}{body}");
    if !args.check {
        std::fs::write(path, updated)?;
    }
    Ok(Some(relative.to_string()))
}

/// Byte offset where the rule body starts (after the closing `---` line).
/// Returns 0 when there is no frontmatter (caller skips such files).
fn find_body_offset(content: &str) -> usize {
    let rest = match content.strip_prefix("---\n") {
        Some(rest) => rest,
        None => return 0,
    };
    let consumed = content.len() - rest.len();
    let end = match rest.find("\n---") {
        Some(end) => end,
        None => return 0,
    };
    let after_first_fence = consumed + end + 1;
    let closing = match content[after_first_fence..].find("---\n") {
        Some(offset) => offset + 4,
        None => 0,
    };
    after_first_fence + closing
}

/// Canonical frontmatter rendering from parsed values.
///
/// `preserve_order` keeps the author's scope list order untouched (matching
/// is last-match-wins); field order is always canonical with `id` first.
pub fn render_frontmatter(front: &Frontmatter, _preserve_order: bool) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("id: {}\n", front.id));
    match &front.scope {
        None => out.push_str("# scope absent: this rule applies always\n"),
        Some(scopes) => {
            out.push_str("scope:\n");
            for scope in scopes {
                if scope.trim_start().starts_with('!') {
                    out.push_str(&format!("  - \"{scope}\"\n"));
                } else {
                    out.push_str(&format!("  - {scope}\n"));
                }
            }
        }
    }
    if !front.tags.is_empty() {
        out.push_str(&format!("tags: [{}]\n", front.tags.join(", ")));
    }
    out.push_str(&format!("priority: {}\n", priority_str(front.priority)));
    out.push_str(&format!("status: {}\n", status_str(front.status)));
    if front.kind == crate::frontmatter::Kind::Reference {
        out.push_str("kind: reference\n");
    }
    if !front.rationale.is_empty() {
        out.push_str(&format!("rationale: {}\n", front.rationale));
    }
    out.push_str("---\n");
    out
}

fn priority_str(priority: Priority) -> &'static str {
    match priority {
        Priority::Hard => "hard",
        Priority::Soft => "soft",
    }
}

fn status_str(status: Status) -> &'static str {
    match status {
        Status::Active => "active",
        Status::Deprecated => "deprecated",
        Status::Proposal => "proposal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(id: &str, scopes: Vec<String>) -> Frontmatter {
        Frontmatter {
            id: id.to_string(),
            scope: if scopes.is_empty() {
                None
            } else {
                Some(scopes)
            },
            tags: vec!["auth".to_string()],
            priority: Priority::Hard,
            status: Status::Active,
            kind: crate::frontmatter::Kind::Rule,
            rationale: "why".to_string(),
        }
    }

    #[test]
    fn render_is_canonical_and_reparses_equal() {
        let front = front(
            "a",
            vec!["src/**".to_string(), "!src/legacy/**".to_string()],
        );
        let rendered = render_frontmatter(&front, false);
        assert_eq!(
            rendered,
            "---\nid: a\nscope:\n  - src/**\n  - \"!src/legacy/**\"\ntags: [auth]\npriority: hard\nstatus: active\nrationale: why\n---\n"
        );
        let (yaml, _) = frontmatter::split(&rendered).expect("frontmatter present");
        let parsed = frontmatter::parse(yaml, &[]).expect("reparse");
        assert_eq!(parsed, front);
    }

    #[test]
    fn id_is_rendered_when_not_preserving_order() {
        let rendered = render_frontmatter(&front("a", vec![]), false);
        assert!(rendered.contains("id: a"));
        assert!(rendered.contains("applies always"));
    }

    #[test]
    fn scope_order_is_never_reordered() {
        let front = front(
            "a",
            vec![
                "src/**".to_string(),
                "!src/legacy/**".to_string(),
                "src/legacy/auth/**".to_string(),
            ],
        );
        let rendered = render_frontmatter(&front, false);
        assert!(rendered.find("src/**").unwrap() < rendered.find("!src/legacy/**").unwrap());
        assert!(
            rendered.find("!src/legacy/**").unwrap() < rendered.find("src/legacy/auth/**").unwrap()
        );
    }

    #[test]
    fn body_offset_skips_both_fences() {
        let content = "---\nid: a\n---\nbody here\n";
        assert_eq!(find_body_offset(content), "---\nid: a\n---\n".len());
        assert_eq!(find_body_offset("no frontmatter"), 0);
    }

    #[test]
    fn fmt_normalizes_frontmatter_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cordel = dir.path().join(".cordel");
        std::fs::create_dir_all(&cordel).expect("mkdir");
        std::fs::write(
            cordel.join("config.toml"),
            "[rules]\ndirs = \"docs/rules/**/*.md\"\n",
        )
        .expect("write");
        let rules = dir.path().join("docs/rules");
        std::fs::create_dir_all(&rules).expect("mkdir");
        let messy = "---\nid: messy\nrationale: x\nscope:\n  - src/**\n---\nBODY LINE\n";
        std::fs::write(rules.join("messy.md"), messy).expect("write");
        std::env::set_current_dir(dir.path()).expect("chdir");

        let check = FmtArgs {
            check: true,
            preserve_order: false,
        };
        assert!(run(&check).is_err(), "check must fail on messy file");
        assert_eq!(
            std::fs::read_to_string(rules.join("messy.md")).expect("read"),
            messy,
            "check mode must not write"
        );

        run(&FmtArgs {
            check: false,
            preserve_order: false,
        })
        .expect("write");
        let after = std::fs::read_to_string(rules.join("messy.md")).expect("read");
        assert!(after.starts_with("---\nid: messy\nscope:\n  - src/**\n"));
        assert!(after.ends_with("BODY LINE\n"), "body must be preserved");
        assert!(!after.contains("rationale: x\nscope:"), "fields reordered");
    }
}
