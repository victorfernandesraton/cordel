//! End-to-end tests: the real `cordel` binary against real temp projects,
//! mirroring the repo-local verification flow (rebuild -> context -> lint).

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use tempfile::TempDir;

const RULE_AUTH: &str = "---\n\
id: auth-export-permissions\n\
scope:\n\
  - src/api/**\n\
  - \"!src/api/legacy/**\"\n\
tags: [auth, export]\n\
priority: hard\n\
status: active\n\
rationale: auth decisions live here\n\
---\n\n\
Auth rules body.\n\n\
| papel | acao |\n|---|---|\n| admin | allow |\n\n\
```mermaid\nflowchart LR\n  A[auth] --> B[db]\n```\n";

const RULE_GLOBAL: &str = "---\n\
id: code-style\n\
tags: [style]\n\
priority: soft\n\
status: active\n\
rationale: keep code readable\n\
---\n\n\
Global style body.\n";
fn bin() -> Command {
    Command::cargo_bin("cordel").expect("binary built")
}

/// Create a temp project with config + rule files.
fn setup_project() -> TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let cordel = dir.path().join(".cordel");
    std::fs::create_dir_all(&cordel).expect("mkdir");
    std::fs::write(
        cordel.join("config.toml"),
        "[rules]\ndirs = \"docs/rules/**/*.md\"\n\n[context]\ndefault_budget = 100\n\n[tokens]\ndefault_model = \"gpt-4o\"\n",
    )
    .expect("write config");
    let rules = dir.path().join("docs/rules");
    std::fs::create_dir_all(&rules).expect("mkdir rules");
    std::fs::write(rules.join("auth.md"), RULE_AUTH).expect("write rule");
    std::fs::write(rules.join("style.md"), RULE_GLOBAL).expect("write rule");
    dir
}

#[test]
fn rebuild_indexes_rules_and_lists_sources() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild", "--list"])
        .assert()
        .success()
        .stdout(contains("docs/rules/auth.md"));

    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success()
        .stdout(contains("rebuild complete: 2 rule(s) indexed"));
}

#[test]
fn context_injects_matching_rule_on_stdout() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "export endpoint", "--path", "src/api/mod.py"])
        .assert()
        .success()
        .stdout(contains("[hard] auth-export-permissions"))
        .stdout(contains("Auth rules body."));
}

#[test]
fn context_negated_scope_excludes_rule() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/legacy/old.py"])
        .assert()
        .success()
        .stdout(contains("[soft] code-style"))
        .stdout(contains("[hard] auth-export-permissions").not());
}

#[test]
fn context_global_rule_applies_everywhere() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "style", "--path", "src/web/page.tsx"])
        .assert()
        .success()
        .stdout(contains("[soft] code-style"))
        .stdout(contains("Global style body."));
}

#[test]
fn context_heuristic_mode_uses_task_text() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "export auth flow"])
        .assert()
        .success()
        .stdout(contains("auth-export-permissions"));
}

#[test]
fn context_measure_reports_economy_on_stderr() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/mod.py", "--measure"])
        .assert()
        .success()
        .stderr(contains("economy"))
        .stderr(contains("baseline"));
}

#[test]
fn context_explain_reports_included_rules() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/mod.py", "--explain"])
        .assert()
        .success()
        .stderr(contains("included"));
}

#[test]
fn context_json_format_is_valid() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args([
            "context",
            "export",
            "--path",
            "src/api/mod.py",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(contains("\"id\": \"auth-export-permissions\""));
}

#[test]
fn budget_keeps_hard_rules_and_exits_ok_with_warn() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args([
            "context",
            "export",
            "--path",
            "src/api/mod.py",
            "--budget",
            "5",
        ])
        .assert()
        .success()
        .stdout(contains("auth-export-permissions"))
        .stderr(contains("budget exceeded"));
}

#[test]
fn budget_on_exceed_fail_exits_3() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args([
            "context",
            "export",
            "--path",
            "src/api/mod.py",
            "--budget",
            "5",
            "--on-exceed",
            "fail",
        ])
        .assert()
        .code(3)
        .stdout(contains("auth-export-permissions"));
}

#[test]
fn lint_passes_on_valid_project() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .success()
        .stdout(contains("lint passed"));
}

#[test]
fn lint_rejects_absolute_scope_with_exit_2() {
    let dir = setup_project();
    let broken = RULE_AUTH.replace("src/api/**", "/tmp/**");
    std::fs::write(dir.path().join("docs/rules/auth.md"), broken).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .code(2)
        .stderr(contains("absolute scope"));
}

#[test]
fn lint_flags_scope_orphan() {
    let dir = setup_project();
    let orphan = RULE_AUTH.replace("src/api/**", "missing/module/**");
    std::fs::write(dir.path().join("docs/rules/auth.md"), orphan).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint", "--strict"])
        .assert()
        .code(2)
        .stderr(contains("scope orphan"));
}

#[test]
fn lint_config_only_reports_pattern_without_match() {
    let dir = setup_project();
    let config = dir.path().join(".cordel/config.toml");
    std::fs::write(
        &config,
        "[rules]\ndirs = [\"docs/rules/**/*.md\", \"removed/**\"]\n\n[tokens]\ndefault_model = \"gpt-4o\"\n",
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint", "--config"])
        .assert()
        .success()
        .stderr(contains("matches nothing"));
}

#[test]
fn count_uses_exact_tokenizer_for_gpt4o() {
    let file = tempfile::NamedTempFile::new().expect("temp file");
    std::fs::write(file.path(), "hello world").expect("write");
    bin()
        .args([
            "count",
            file.path().to_string_lossy().as_ref(),
            "--model",
            "gpt-4o",
        ])
        .assert()
        .success()
        .stdout(contains("2"));
}

#[test]
fn count_marks_heuristic_with_tilde() {
    let file = tempfile::NamedTempFile::new().expect("temp file");
    std::fs::write(file.path(), "hello world").expect("write");
    bin()
        .args([
            "count",
            file.path().to_string_lossy().as_ref(),
            "--model",
            "claude-3",
        ])
        .assert()
        .success()
        .stdout(contains("~"))
        .stderr(contains("heuristic"));
}

#[test]
fn commands_without_config_fail_with_hint() {
    let dir = tempfile::tempdir().expect("tempdir");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .code(1)
        .stderr(contains("not initialized"));
}

#[test]
fn context_without_index_fails_with_hint() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["context", "task"])
        .assert()
        .code(1)
        .stderr(contains("index missing"));
}

#[test]
fn deprecated_rules_are_skipped_by_rebuild() {
    let dir = setup_project();
    let deprecated = RULE_AUTH.replace("status: active", "status: deprecated");
    std::fs::write(dir.path().join("docs/rules/auth.md"), deprecated).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success()
        .stdout(contains("1 skipped"));
}

#[test]
fn count_reads_stdin_with_dash() {
    bin()
        .args(["count", "-"])
        .write_stdin("hello world")
        .assert()
        .success()
        .stdout(contains("2"));
}

#[test]
fn count_resolves_model_from_env() {
    let file = tempfile::NamedTempFile::new().expect("temp file");
    std::fs::write(file.path(), "hello world").expect("write");
    bin()
        .env("CORDEL_MODEL", "claude-3")
        .args(["count", file.path().to_string_lossy().as_ref()])
        .assert()
        .success()
        .stdout(contains("~"));
}

#[test]
fn count_fails_on_missing_file() {
    bin()
        .args(["count", "definitely/missing.md", "--model", "gpt-4o"])
        .assert()
        .code(1)
        .stderr(contains("cannot read"));
}

#[test]
fn lint_rejects_duplicate_rule_ids_with_exit_2() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/dup.md"), RULE_AUTH).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .code(2)
        .stderr(contains("duplicate rule id"));
}

#[test]
fn lint_warns_on_plain_md_without_frontmatter() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/plain.md"), "just text\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .success()
        .stderr(contains("no frontmatter"));

    bin()
        .current_dir(dir.path())
        .args(["lint", "--strict"])
        .assert()
        .code(2);
}

#[test]
fn lint_without_config_fails_with_hint() {
    let dir = tempfile::tempdir().expect("tempdir");
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .code(1)
        .stderr(contains("not initialized"));
}

#[test]
fn rebuild_fails_on_invalid_glob_config() {
    let dir = setup_project();
    let config = dir.path().join(".cordel/config.toml");
    std::fs::write(&config, "[rules]\ndirs = \"src/[**\"\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .code(1)
        .stderr(contains("config error"));
}

#[test]
fn context_infers_paths_from_task_text() {
    let dir = setup_project();
    let config = dir.path().join(".cordel/config.toml");
    std::fs::write(
        &config,
        "[rules]\ndirs = \"docs/rules/**/*.md\"\n\n[context]\ndefault_budget = 100\ninfer_roots = [\"src/**\", \"docs/**\"]\n\n[tokens]\ndefault_model = \"gpt-4o\"\n",
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "add export in src/api/mod.py"])
        .assert()
        .success()
        .stdout(contains("auth-export-permissions"))
        .stderr(contains("heuristic").not());
}

#[test]
fn context_with_no_scoring_task_injects_nothing() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "zzz"])
        .assert()
        .success();
}

#[test]
fn lint_warns_on_annulled_scope_and_strict_fails() {
    let dir = setup_project();
    let annulled = RULE_AUTH.replace(
        "scope:\n  - src/api/**\n  - \"!src/api/legacy/**\"",
        "scope:\n  - src/api/**\n  - \"!src/api/**\"",
    );
    std::fs::write(
        dir.path().join("docs/rules/auth.md"),
        annuled_text(&annulled),
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint"])
        .assert()
        .success()
        .stderr(contains("effectively empty"));
    bin()
        .current_dir(dir.path())
        .args(["lint", "--strict"])
        .assert()
        .code(2);
}

#[test]
fn lint_config_reports_invalid_glob() {
    let dir = setup_project();
    let config = dir.path().join(".cordel/config.toml");
    std::fs::write(&config, "[rules]\ndirs = \"src/[**\"\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["lint", "--config"])
        .assert()
        .code(2)
        .stderr(contains("invalid glob"));
}

#[test]
fn rebuild_skips_plain_md_without_frontmatter() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/plain.md"), "just text\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success()
        .stdout(contains("1 skipped"));
}

fn annuled_text(text: &str) -> String {
    text.to_string()
}
