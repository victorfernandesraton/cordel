//! Config loading and resolution (`.cordel/config.toml`).
//!
//! Every path field accepts a string or a list (single is sugar for one);
//! globs use the same syntax as frontmatter scopes; paths are relative to
//! the repo root. Config never overrides frontmatter.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::err::CordelError;

/// Resolved configuration with defaults applied.
#[derive(Debug, Clone)]
pub struct Config {
    pub repo_root: PathBuf,
    pub index_path: PathBuf,
    pub proposals_path: PathBuf,
    pub cache_dir: PathBuf,
    pub rules_dirs: Vec<String>,
    pub rules_ignore: Vec<String>,
    pub case_insensitive: bool,
    pub default_budget: usize,
    pub infer_roots: Vec<String>,
    pub fallback_scopes: Vec<String>,
    pub require_fields: Vec<String>,
    pub lint_exclude: Vec<String>,
    pub fail_on_warning: bool,
    pub allow_targets: Vec<String>,
    pub import_exclude: Vec<String>,
    pub default_model: String,
}

/// Find the config file walking up from `start`.
///
/// Two valid locations per level (design 7): `cordel.toml` at the repo
/// root wins over `.cordel/config.toml` when both exist — a visible file
/// is an explicit choice. State always lives in `.cordel/`.
pub fn discover(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start.to_path_buf());
    while let Some(dir) = current {
        let root_config = dir.join("cordel.toml");
        if root_config.is_file() {
            return Some(root_config);
        }
        let nested = dir.join(".cordel").join("config.toml");
        if nested.is_file() {
            return Some(nested);
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    None
}

/// True when both config locations exist at the same level (lint warns).
pub fn duplicated_at(config_path: &Path) -> bool {
    let Some(dir) = config_path.parent() else {
        return false;
    };
    let is_root = config_path.file_name() == Some(std::ffi::OsStr::new("cordel.toml"));
    let root = dir.join("cordel.toml");
    let nested = dir.join(".cordel").join("config.toml");
    if is_root {
        nested.is_file()
    } else {
        root.is_file()
    }
}

/// Load and resolve the config walking up from the current directory.
pub fn load() -> Result<Config, CordelError> {
    let path = discover(&std::env::current_dir()?).ok_or(CordelError::NotInitialized)?;
    let text = std::fs::read_to_string(&path)?;
    let file: ConfigFile =
        toml::from_str(&text).map_err(|e| CordelError::Config(format!("invalid config: {e}")))?;
    resolve(&file, path)
}

fn resolve(file: &ConfigFile, config_path: PathBuf) -> Result<Config, CordelError> {
    let config_dir = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    // root cordel.toml: parent is already the repo root; nested
    // .cordel/config.toml: two parents up
    let repo_root = match &file.repo {
        Some(repo) => config_dir.join(repo.root.as_deref().unwrap_or(".").trim_start_matches("./")),
        None => {
            if config_path.file_name() == Some(std::ffi::OsStr::new("cordel.toml")) {
                config_dir
            } else {
                config_dir
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or(config_dir)
            }
        }
    };
    let workspace = std::env::var("CORDEL_WORKSPACE")
        .unwrap_or_else(|_| repo_root.to_string_lossy().to_string());

    let index = file.index.clone().unwrap_or_default();
    let index_path = interpolate(
        index.path.as_deref().unwrap_or(".cordel/index.duckdb"),
        &repo_root,
        &workspace,
    );
    let proposals_path = interpolate(
        index
            .proposals
            .as_deref()
            .unwrap_or(".cordel/proposals.jsonl"),
        &repo_root,
        &workspace,
    );
    let cache_dir = interpolate(
        index.cache_dir.as_deref().unwrap_or(".cordel/cache"),
        &repo_root,
        &workspace,
    );

    let rules = file.rules.clone().unwrap_or_default();
    let dirs = match rules.dirs.clone() {
        Some(spec) => {
            let values = interpolate_list(spec.into_vec(), &repo_root, &workspace);
            if values.is_empty() {
                return Err(CordelError::Config(
                    "`rules.dirs` is empty: at least one source glob is required".to_string(),
                ));
            }
            values
        }
        None => vec!["**/*.md".to_string()],
    };
    let ignore = interpolate_list(
        rules
            .ignore
            .clone()
            .map(OneOrMany::into_vec)
            .unwrap_or_default(),
        &repo_root,
        &workspace,
    );

    let context = file.context.clone().unwrap_or_default();
    let lint = file.lint.clone().unwrap_or_default();
    let propose = file.propose.clone().unwrap_or_default();
    let import = file.import.clone().unwrap_or_default();
    let tokens = file.tokens.clone().unwrap_or_default();

    Ok(Config {
        repo_root: repo_root.clone(),
        index_path: absolute(&repo_root, &index_path),
        proposals_path: absolute(&repo_root, &proposals_path),
        cache_dir: absolute(&repo_root, &cache_dir),
        rules_dirs: dirs,
        rules_ignore: ignore,
        case_insensitive: resolve_case_sensitive(rules.case_sensitive)?,
        default_budget: context.default_budget.unwrap_or(2000),
        infer_roots: interpolate_list(
            context
                .infer_roots
                .map(OneOrMany::into_vec)
                .unwrap_or_default(),
            &repo_root,
            &workspace,
        ),
        fallback_scopes: interpolate_list(
            context
                .fallback_scopes
                .map(OneOrMany::into_vec)
                .unwrap_or_default(),
            &repo_root,
            &workspace,
        ),
        require_fields: match lint.require_fields.clone().map(OneOrMany::into_vec) {
            Some(fields) => fields,
            None => ["id", "scope", "tags", "priority", "status", "rationale"]
                .iter()
                .map(|name| name.to_string())
                .collect(),
        },
        lint_exclude: interpolate_list(
            lint.exclude.map(OneOrMany::into_vec).unwrap_or_default(),
            &repo_root,
            &workspace,
        ),
        fail_on_warning: match lint.fail_on.as_deref().unwrap_or("error") {
            "warning" => true,
            "error" => false,
            other => {
                return Err(CordelError::Config(format!(
                    "invalid lint.fail_on `{other}` (expected warning | error)"
                )))
            }
        },
        allow_targets: interpolate_list(
            propose
                .allow_targets
                .map(OneOrMany::into_vec)
                .unwrap_or_default(),
            &repo_root,
            &workspace,
        ),
        import_exclude: interpolate_list(
            import.exclude.map(OneOrMany::into_vec).unwrap_or_default(),
            &repo_root,
            &workspace,
        ),
        default_model: tokens.default_model.unwrap_or_else(|| "gpt-4o".to_string()),
    })
}

fn absolute(repo_root: &Path, path: &str) -> PathBuf {
    let candidate = PathBuf::from(path);
    if candidate.is_absolute() {
        candidate
    } else {
        repo_root.join(candidate)
    }
}

/// Expand `${repo.root}`, `${workspace}` and `${env:VAR}` in a string.
///
/// Resolution order: repo.root/workspace first, then env placeholders.
pub fn interpolate(input: &str, repo_root: &Path, workspace: &str) -> String {
    let mut output = input.to_string();
    output = replace_var(&output, "repo.root", &repo_root.to_string_lossy());
    output = replace_var(&output, "workspace", workspace);
    while let Some(start) = output.find("${env:") {
        let end_rel = match output[start..].find('}') {
            Some(offset) => offset,
            None => break,
        };
        let end = start + end_rel;
        let var = output[start + 6..end].to_string();
        let value = std::env::var(&var).unwrap_or_default();
        output.replace_range(start..=end, &value);
    }
    output
}

fn replace_var(input: &str, name: &str, value: &str) -> String {
    let placeholder = format!("${{{}}}", name);
    input.replace(&placeholder, value)
}

fn interpolate_list(values: Vec<String>, repo_root: &Path, workspace: &str) -> Vec<String> {
    values
        .into_iter()
        .map(|value| interpolate(&value, repo_root, workspace))
        .collect()
}

/// `case_sensitive = "auto" | true | false` (bool or string in TOML).
fn resolve_case_sensitive(value: Option<CaseSensitive>) -> Result<bool, CordelError> {
    match value {
        None => Ok(cfg!(target_os = "windows")),
        Some(CaseSensitive::Bool(flag)) => Ok(!flag),
        Some(CaseSensitive::Text(text)) => match text.as_str() {
            "auto" => Ok(cfg!(target_os = "windows")),
            "true" => Ok(false),
            "false" => Ok(true),
            other => Err(CordelError::Config(format!(
                "invalid case_sensitive `{other}` (expected auto | true | false)"
            ))),
        },
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum CaseSensitive {
    Bool(bool),
    Text(String),
}

/// String or list of strings, as accepted by every path field.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl Default for OneOrMany {
    fn default() -> Self {
        OneOrMany::Many(Vec::new())
    }
}

impl OneOrMany {
    pub fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::One(value) => vec![value],
            OneOrMany::Many(values) => values,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ConfigFile {
    repo: Option<RepoSection>,
    index: Option<IndexSection>,
    rules: Option<RulesSection>,
    context: Option<ContextSection>,
    lint: Option<LintSection>,
    propose: Option<ProposeSection>,
    import: Option<ImportSection>,
    tokens: Option<TokensSection>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RepoSection {
    root: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct IndexSection {
    path: Option<String>,
    proposals: Option<String>,
    cache_dir: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RulesSection {
    dirs: Option<OneOrMany>,
    ignore: Option<OneOrMany>,
    case_sensitive: Option<CaseSensitive>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ContextSection {
    default_budget: Option<usize>,
    infer_roots: Option<OneOrMany>,
    fallback_scopes: Option<OneOrMany>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LintSection {
    require_fields: Option<OneOrMany>,
    exclude: Option<OneOrMany>,
    fail_on: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ProposeSection {
    allow_targets: Option<OneOrMany>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ImportSection {
    exclude: Option<OneOrMany>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TokensSection {
    default_model: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_config(dir: &Path, body: &str) -> PathBuf {
        let cordel_dir = dir.join(".cordel");
        std::fs::create_dir_all(&cordel_dir).expect("mkdir");
        let path = cordel_dir.join("config.toml");
        std::fs::write(&path, body).expect("write");
        path
    }

    #[test]
    fn discover_finds_config_upwards() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("a/b");
        std::fs::create_dir_all(&nested).expect("mkdir");
        write_config(dir.path(), "[rules]\ndirs = \"docs/rules\"\n");
        assert!(discover(&nested).is_some());
    }

    #[test]
    fn discover_misses_without_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(discover(dir.path()).is_none());
    }

    #[test]
    fn defaults_are_applied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[rules]\ndirs = \"docs/rules\"\n");
        let file: ConfigFile = toml::from_str("[rules]\ndirs = \"docs/rules\"\n").expect("toml");
        let config = resolve(&file, path).expect("resolve");
        assert_eq!(config.default_budget, 2000);
        assert_eq!(config.default_model, "gpt-4o");
        assert!(config.require_fields.contains(&"id".to_string()));
        assert!(!config.fail_on_warning);
    }

    #[test]
    fn string_or_list_is_sugar() {
        let file: ConfigFile = toml::from_str("[rules]\ndirs = [\"a\", \"b\"]\n").expect("toml");
        let rules = file.rules.expect("rules");
        assert_eq!(
            rules
                .dirs
                .clone()
                .map(OneOrMany::into_vec)
                .unwrap_or_default()
                .len(),
            2
        );
        let file: ConfigFile = toml::from_str("[rules]\ndirs = \"a\"\n").expect("toml");
        let rules = file.rules.expect("rules");
        assert_eq!(
            rules
                .dirs
                .clone()
                .map(OneOrMany::into_vec)
                .unwrap_or_default(),
            vec!["a".to_string()]
        );
    }

    #[test]
    fn interpolation_replaces_repo_root() {
        let output = interpolate("${repo.root}/docs/**", Path::new("/repo"), "/repo");
        assert_eq!(output, "/repo/docs/**");
    }

    #[test]
    fn interpolation_replaces_env_var() {
        unsafe { std::env::set_var("CORDEL_TEST_VAR", "docs/rules") };
        let output = interpolate("${env:CORDEL_TEST_VAR}/**", Path::new("/"), "/");
        unsafe { std::env::remove_var("CORDEL_TEST_VAR") };
        assert_eq!(output, "docs/rules/**");
    }

    #[test]
    fn empty_dirs_is_config_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[rules]\ndirs = []\n");
        let file: ConfigFile = toml::from_str("[rules]\ndirs = []\n").expect("toml");
        let error = resolve(&file, path).expect_err("must fail");
        assert!(error.to_string().contains("rules.dirs"));
    }

    #[test]
    fn invalid_fail_on_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(
            dir.path(),
            "[rules]\ndirs=\"a\"\n[lint]\nfail_on=\"bogus\"\n",
        );
        let file: ConfigFile =
            toml::from_str("[rules]\ndirs=\"a\"\n[lint]\nfail_on=\"bogus\"\n").expect("toml");
        let error = resolve(&file, path).expect_err("must fail");
        assert!(error.to_string().contains("fail_on"));
    }

    #[test]
    fn case_sensitive_variants_parse() {
        let file: ConfigFile =
            toml::from_str("[rules]\ndirs=\"a\"\ncase_sensitive=true\n").expect("toml");
        let config = resolve(
            &file,
            tempfile::tempdir()
                .expect("t")
                .keep()
                .join(".cordel/config.toml"),
        )
        .expect("resolve");
        assert!(!config.case_insensitive);

        let file: ConfigFile =
            toml::from_str("[rules]\ndirs=\"a\"\ncase_sensitive=\"false\"\n").expect("toml");
        let config = resolve(
            &file,
            tempfile::tempdir()
                .expect("t")
                .keep()
                .join(".cordel/config.toml"),
        )
        .expect("resolve");
        assert!(config.case_insensitive);
    }

    #[test]
    fn repo_root_overrides_config_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("sub")).expect("mkdir");
        let file: ConfigFile =
            toml::from_str("[repo]\nroot = \"sub\"\n[rules]\ndirs = \"docs/rules\"\n")
                .expect("toml");
        let config = resolve(&file, dir.path().join(".cordel/config.toml")).expect("resolve");
        assert!(config.repo_root.ends_with("sub"));
        assert!(config.index_path.starts_with(config.repo_root.clone()));
    }

    #[test]
    fn root_cordel_toml_repo_root_is_its_own_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), ""); // nested .cordel/config.toml
        let file: ConfigFile = toml::from_str("").expect("toml");
        let config = resolve(&file, path).expect("resolve");
        assert_eq!(config.repo_root, dir.path());

        // root cordel.toml: one parent only (regression: parent-of-parent
        // used to escape the repo)
        let root_path = dir.path().join("cordel.toml");
        std::fs::write(&root_path, "").expect("write");
        let file: ConfigFile = toml::from_str("").expect("toml");
        let config = resolve(&file, root_path).expect("resolve");
        assert_eq!(config.repo_root, dir.path());
        assert!(config.index_path.starts_with(dir.path()));
    }

    #[test]
    fn default_dirs_apply_when_unspecified() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "");
        let file: ConfigFile = toml::from_str("").expect("toml");
        let config = resolve(&file, path).expect("resolve");
        assert_eq!(config.rules_dirs, vec!["**/*.md".to_string()]);
    }

    #[test]
    fn discover_prefers_root_cordel_toml() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("cordel.toml"), "").expect("write");
        let nested = dir.path().join(".cordel/config.toml");
        std::fs::create_dir_all(nested.parent().expect("parent")).expect("mkdir");
        std::fs::write(&nested, "").expect("write");
        let found = discover(dir.path()).expect("found");
        assert!(found.ends_with("cordel.toml"));
        assert!(duplicated_at(&found), "both present at same level");
    }

    #[test]
    fn discover_falls_back_to_nested_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join(".cordel/config.toml");
        std::fs::create_dir_all(nested.parent().expect("parent")).expect("mkdir");
        std::fs::write(&nested, "").expect("write");
        let found = discover(dir.path()).expect("found");
        assert!(found.ends_with("config.toml"));
        assert!(!duplicated_at(&found));
    }
}
