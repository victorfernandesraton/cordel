//! Scope matching engine: gitignore-style globs with `!` negation.
//!
//! Semantics (design section 6):
//! - a positive pattern matching a path means the scope applies;
//! - a negative pattern matching a path excludes it;
//! - the LAST matching pattern decides (order matters, like .gitignore);
//! - only-negative scopes apply to everything except the matched paths;
//! - no scope at all means "applies always".

use globset::{Glob, GlobBuilder};

/// One compiled glob pattern with its polarity.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub raw: String,
    pub negative: bool,
    glob: Glob,
}

/// Outcome of matching a path against a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Applies,
    Excluded,
    NoMatch,
}

impl Pattern {
    /// Compile a raw pattern (leading `!` marks negation).
    ///
    /// `literal_separator` keeps `*` inside one path segment, matching
    /// gitignore semantics; `**` still crosses directories.
    pub fn compile(raw: &str, case_insensitive: bool) -> Result<Pattern, String> {
        let trimmed = raw.trim();
        let negative = trimmed.starts_with('!');
        let spec = trimmed.trim_start_matches('!');
        if spec.trim().is_empty() {
            return Err(format!("empty glob pattern: `{raw}`"));
        }
        let mut builder = GlobBuilder::new(spec);
        builder.literal_separator(true);
        builder.case_insensitive(case_insensitive);
        let glob = builder
            .build()
            .map_err(|e| format!("invalid glob `{raw}`: {e}"))?;
        Ok(Pattern {
            raw: raw.to_string(),
            negative,
            glob,
        })
    }

    pub fn matches(&self, path: &str) -> bool {
        self.glob.compile_matcher().is_match(path)
    }
}

/// Normalize a path for matching: resolve `.`/`..`, strip leading `./`,
/// lowercase nothing (case sensitivity is a glob-builder flag).
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                parts.pop();
            }
            seg => parts.push(seg),
        }
    }
    parts.join("/")
}

/// Reject absolute scopes early (lint reports them).
pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || path.contains('\\')
}

/// Evaluate ordered patterns against a normalized path.
///
/// The last matching pattern wins. With no match at all:
/// - all-negative scopes still apply (they mean "everywhere except..."),
/// - mixed/positive scopes do not apply.
pub fn evaluate(patterns: &[Pattern], path: &str) -> Outcome {
    let path = normalize(path);
    let mut last: Option<&Pattern> = None;
    for pattern in patterns {
        if pattern.matches(&path) {
            last = Some(pattern);
        }
    }
    match last {
        Some(pattern) if pattern.negative => Outcome::Excluded,
        Some(_) => Outcome::Applies,
        None if all_negative(patterns) => Outcome::Applies,
        None => Outcome::NoMatch,
    }
}

/// A rule applies when at least one target path yields [`Outcome::Applies`].
pub fn applies_to_any(patterns: &[Pattern], paths: &[String]) -> bool {
    paths
        .iter()
        .any(|path| evaluate(patterns, path) == Outcome::Applies)
}

/// True when every pattern is negative-only (scope "applies everywhere but...").
pub fn all_negative(patterns: &[Pattern]) -> bool {
    !patterns.is_empty() && patterns.iter().all(|pattern| pattern.negative)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(raw: &[&str]) -> Vec<Pattern> {
        raw.iter()
            .map(|raw| Pattern::compile(raw, false).expect("valid pattern"))
            .collect()
    }

    #[test]
    fn positive_match_applies() {
        let patterns = compile(&["src/api/**"]);
        assert_eq!(
            evaluate(&patterns, "src/api/reports/export.py"),
            Outcome::Applies
        );
        assert_eq!(evaluate(&patterns, "src/web/page.tsx"), Outcome::NoMatch);
    }

    #[test]
    fn star_does_not_cross_separator() {
        let patterns = compile(&["src/api/*"]);
        assert_eq!(evaluate(&patterns, "src/api/mod.py"), Outcome::Applies);
        assert_eq!(
            evaluate(&patterns, "src/api/nested/mod.py"),
            Outcome::NoMatch
        );
    }

    #[test]
    fn double_star_crosses_separator() {
        let patterns = compile(&["src/**/*.py"]);
        assert_eq!(
            evaluate(&patterns, "src/deep/nested/mod.py"),
            Outcome::Applies
        );
    }

    #[test]
    fn brace_expansion_works() {
        let patterns = compile(&["src/{api,web}/**"]);
        assert_eq!(evaluate(&patterns, "src/web/page.tsx"), Outcome::Applies);
        assert_eq!(evaluate(&patterns, "src/lib/mod.rs"), Outcome::NoMatch);
    }

    #[test]
    fn last_match_wins_re_enables_negated_area() {
        let patterns = compile(&["src/**", "!src/legacy/**", "src/legacy/auth/**"]);
        assert_eq!(
            evaluate(&patterns, "src/legacy/auth/login.py"),
            Outcome::Applies
        );
        assert_eq!(
            evaluate(&patterns, "src/legacy/other.py"),
            Outcome::Excluded
        );
        assert_eq!(evaluate(&patterns, "src/api/mod.py"), Outcome::Applies);
    }

    #[test]
    fn negative_excludes_after_positive() {
        let patterns = compile(&["src/**", "!src/api/**"]);
        assert_eq!(evaluate(&patterns, "src/api/mod.py"), Outcome::Excluded);
    }

    #[test]
    fn negative_only_applies_everywhere_else() {
        let patterns = compile(&["!src/legacy/**"]);
        assert_eq!(evaluate(&patterns, "src/api/mod.py"), Outcome::Applies);
        assert_eq!(evaluate(&patterns, "src/legacy/old.py"), Outcome::Excluded);
    }

    #[test]
    fn normalization_resolves_dots() {
        let patterns = compile(&["src/api/**"]);
        assert_eq!(
            evaluate(&patterns, "src/./api/../api/mod.py"),
            Outcome::Applies
        );
    }

    #[test]
    fn applies_to_any_short_circuits_on_one_hit() {
        let patterns = compile(&["src/api/**"]);
        let paths = vec!["src/web/page.tsx".to_string(), "src/api/mod.py".to_string()];
        assert!(applies_to_any(&patterns, &paths));
    }

    #[test]
    fn case_sensitivity_flag_is_honored() {
        let insensitive = compile(&["README.MD"]);
        let _ = &insensitive;
        let pattern = Pattern::compile("readme.md", true).expect("valid");
        assert!(pattern.matches("README.MD"));
    }

    #[test]
    fn absolute_paths_are_detected() {
        assert!(is_absolute("/tmp/x"));
        assert!(!is_absolute("src/api/mod.py"));
    }

    #[test]
    fn empty_pattern_is_rejected() {
        assert!(Pattern::compile("!", false).is_err());
    }
}
