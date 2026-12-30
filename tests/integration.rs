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

// ---------- pós-MVP: stats, list, search, stale, mirror, fmt, doctor,
// ---------- import, propose, embed

const RULE_GLOBAL_WITH_TABLE: &str = "---\n\
id: db-conventions\n\
tags: [db]\n\
priority: soft\n\
status: active\n\
rationale: database naming rules\n\
---\n\n\
Database naming rules.\n\n\
| tabela | prefixo |\n|---|---|\n| users | usr |\n\n\
![db schema](img/db.png)\n\n\
```mermaid\nflowchart LR\n  API[api] -->|sql| DB[postgres]\n```\n";

#[test]
fn context_records_stats_jsonl() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/mod.py"])
        .assert()
        .success();

    let stats =
        std::fs::read_to_string(dir.path().join(".cordel/stats.jsonl")).expect("stats file");
    assert!(stats.contains("\"cmd\":\"context\""));
    assert!(stats.contains("auth-export-permissions"));
    assert!(stats.contains("\"baseline\":"));
}

#[test]
fn doctor_aggregates_stats() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/mod.py"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["context", "export", "--path", "src/api/mod.py"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["doctor", "--tokens"])
        .assert()
        .success()
        .stdout(contains("invocations: 2"))
        .stdout(contains("auth-export-permissions (2 injections)"));
}

#[test]
fn doctor_without_history_reports_hint() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["doctor", "--tokens"])
        .assert()
        .success()
        .stdout(contains("no invocations recorded"));
}

#[test]
fn list_returns_rules_for_a_scope_target() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["list", "--scope", "src/api/mod.py"])
        .assert()
        .success()
        .stdout(contains("auth-export-permissions"))
        .stdout(contains("docs/rules/auth.md"));

    // style tag: code-style has no scope -> applies to any path
    bin()
        .current_dir(dir.path())
        .args(["list", "--scope", "src/api/mod.py", "--tag", "style"])
        .assert()
        .success()
        .stdout(contains("code-style"));

    bin()
        .current_dir(dir.path())
        .args(["list", "--scope", "src/api/mod.py", "--tag", "db"])
        .assert()
        .success()
        .stdout(contains("no matching rules"));
}

#[test]
fn list_filters_by_kind() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/db.md"), RULE_GLOBAL_WITH_TABLE).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    // auth.md also carries a table and a diagram; only db.md has an image
    bin()
        .current_dir(dir.path())
        .args(["list", "--kind", "image"])
        .assert()
        .success()
        .stdout(contains("db-conventions"))
        .stdout(contains("auth-export-permissions").not());

    bin()
        .current_dir(dir.path())
        .args(["list", "--kind", "diagram"])
        .assert()
        .success()
        .stdout(contains("db-conventions"))
        .stdout(contains("auth-export-permissions"));
}

#[test]
fn search_ranks_rules_and_artifacts() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/db.md"), RULE_GLOBAL_WITH_TABLE).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["search", "naming prefixo"])
        .assert()
        .success()
        .stdout(contains("db-conventions"));

    // artifact hits: md_row text_flat "users usr" matches the table row
    bin()
        .current_dir(dir.path())
        .args(["search", "users usr"])
        .assert()
        .success()
        .stdout(contains("table"))
        .stdout(contains("users usr"));

    bin()
        .current_dir(dir.path())
        .args(["search", "zzz"])
        .assert()
        .success()
        .stdout(contains("no matches"));
}

#[test]
fn search_semantic_requires_embeddings_then_works() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["search", "database naming", "--semantic"])
        .assert()
        .success()
        .stdout(contains("no embeddings stored"));

    bin()
        .current_dir(dir.path())
        .args(["embed"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["search", "database naming", "--semantic"])
        .assert()
        .success()
        .stdout(contains("cos="));
}

#[test]
fn embed_vectorizes_rules_offline() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["embed"])
        .assert()
        .success()
        .stdout(contains("2 rule(s) vectorized"))
        .stdout(contains("hashing-256"));

    bin()
        .current_dir(dir.path())
        .args(["embed", "--model", "external-api-model"])
        .assert()
        .code(1)
        .stderr(contains("unknown embedding model"));
}

#[test]
fn stale_passes_after_rebuild_and_fails_after_edit() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();
    bin()
        .current_dir(dir.path())
        .args(["stale"])
        .assert()
        .success()
        .stdout(contains("index is up to date"));

    std::fs::write(
        dir.path().join("docs/rules/auth.md"),
        RULE_AUTH.replace("Auth rules body.", "CHANGED body."),
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["stale"])
        .assert()
        .code(1)
        .stderr(contains("stale"));
}

#[test]
fn mirror_writes_always_rules_and_refuses_hand_edited_file() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["mirror"])
        .assert()
        .success()
        .stdout(contains("mirror written"));

    let agents = std::fs::read_to_string(dir.path().join("AGENTS.md")).expect("mirror");
    assert!(agents.contains("cordel mirror"));
    assert!(agents.contains("code-style"));
    assert!(!agents.contains("auth-export-permissions"));

    // second run over its own output is fine
    bin()
        .current_dir(dir.path())
        .args(["mirror"])
        .assert()
        .success();

    // a hand-written AGENTS.md is protected
    std::fs::write(dir.path().join("AGENTS.md"), "hand written\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["mirror"])
        .assert()
        .code(1)
        .stderr(contains("--force"));
}

#[test]
fn fmt_check_fails_on_messy_frontmatter_and_fmt_fixes() {
    let dir = setup_project();
    std::fs::write(
        dir.path().join("docs/rules/messy.md"),
        "---\nid: messy\ntags: [messy]\nrationale: out of order\nscope:\n  - src/**\npriority: hard\nstatus: active\n---\nbody\n",
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .code(1)
        .stderr(contains("would reformat"));

    bin()
        .current_dir(dir.path())
        .args(["fmt"])
        .assert()
        .success();
    let fixed = std::fs::read_to_string(dir.path().join("docs/rules/messy.md")).expect("read");
    assert!(fixed.starts_with("---\nid: messy\nscope:\n  - src/**\n"));
    assert!(fixed.ends_with("body\n"));

    bin()
        .current_dir(dir.path())
        .args(["fmt", "--check"])
        .assert()
        .success()
        .stdout(contains("all rule files are normalized"));
}

#[test]
fn init_generates_proposals_from_legacy_moat() {
    // fresh project WITHOUT config: init is the one-stop onboarding
    let dir = setup_project();
    std::fs::remove_dir_all(dir.path().join(".cordel")).expect("remove config");
    std::fs::write(
        dir.path().join("CLAUDE.md"),
        "## Auth Module\nuse bearer tokens in src/api/auth.py\n\n## Export Rules\nno exports without approval\n",
    )
    .expect("write");

    bin()
        .current_dir(dir.path())
        .args(["init"])
        .assert()
        .success()
        .stdout(contains("cordel init:"))
        .stdout(contains("wrote cordel.toml"))
        .stdout(contains("proposals: 4 new candidate(s)"));

    let config = std::fs::read_to_string(dir.path().join("cordel.toml")).expect("config");
    assert!(config.contains("dirs = [\"**/*.md\"]"));

    let proposals =
        std::fs::read_to_string(dir.path().join(".cordel/proposals.jsonl")).expect("proposals");
    assert!(proposals.contains("\"kind\":\"import\""));
    assert!(proposals.contains("auth-module"));
    assert!(proposals.contains("src/api/auth.py/**"));

    // corpus untouched (decision 4) — and NO directories prescribed
    assert!(dir
        .path()
        .join("docs/rules/auth-module.md")
        .metadata()
        .is_err());
}

#[test]
fn init_refuses_when_already_initialized() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["init"])
        .assert()
        .code(1)
        .stderr(contains("already initialized"));

    // --force rewrites
    bin()
        .current_dir(dir.path())
        .args(["init", "--force"])
        .assert()
        .success();
    assert!(dir.path().join("cordel.toml").is_file());
}

#[test]
fn init_local_flag_uses_encapsulated_config() {
    let dir = setup_project();
    std::fs::remove_dir_all(dir.path().join(".cordel")).expect("remove");
    bin()
        .current_dir(dir.path())
        .args(["init", "--local"])
        .assert()
        .success();
    assert!(dir.path().join(".cordel/config.toml").is_file());
    assert!(dir.path().join("cordel.toml").metadata().is_err());
}

#[test]
fn propose_records_proposal_without_touching_corpus() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args([
            "propose",
            "--id",
            "logging-conventions",
            "--scope",
            "src/**",
            "--tag",
            "logging",
            "--body",
            "-",
        ])
        .write_stdin("always use structured logging\n")
        .assert()
        .success()
        .stdout(contains("proposal recorded"));

    let proposals =
        std::fs::read_to_string(dir.path().join(".cordel/proposals.jsonl")).expect("proposals");
    assert!(proposals.contains("logging-conventions"));
    assert!(proposals.contains("structured logging"));

    // invalid id rejected
    bin()
        .current_dir(dir.path())
        .args(["propose", "--id", "Bad Id", "--body", "-"])
        .write_stdin("x")
        .assert()
        .code(1)
        .stderr(contains("invalid rule id"));

    // missing body rejected
    bin()
        .current_dir(dir.path())
        .args(["propose", "--id", "a-b"])
        .assert()
        .code(1)
        .stderr(contains("no body provided"));
}

// ---------- dupes: heuristic conflict detection ----------

const RULE_AUTH_DUPLICATE: &str = "---\n\
id: auth-export-backup\n\
scope:\n\
  - src/api/**\n\
tags: [auth, export]\n\
priority: soft\n\
status: active\n\
rationale: duplicated auth rule on purpose\n\
---\n\n\
Export endpoints require approval before merge.\n";

#[test]
fn dupes_detects_overlapping_scopes_and_tags() {
    let dir = setup_project();
    std::fs::write(dir.path().join("docs/rules/auth2.md"), RULE_AUTH_DUPLICATE).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["dupes"])
        .assert()
        .success()
        .stdout(contains("1 potential conflict(s)"))
        .stdout(contains("auth-export-permissions <-> auth-export-backup"))
        .stdout(contains("scopes overlap near: src/api/**"))
        .stdout(contains("shared tags: auth, export"));
}

#[test]
fn dupes_reports_nothing_when_scopes_are_disjoint() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["dupes"])
        .assert()
        .success()
        .stdout(contains("no potential duplicates detected"));
}

#[test]
fn dupes_respects_min_words_threshold() {
    let dir = setup_project();
    // shared tag (auth) makes it reportable regardless of min_words
    std::fs::write(dir.path().join("docs/rules/auth2.md"), RULE_AUTH_DUPLICATE).expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["dupes", "--min-words", "99"])
        .assert()
        .success()
        .stdout(contains("1 potential conflict(s)"));
}

#[test]
fn dupes_fails_without_index() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["dupes"])
        .assert()
        .code(1)
        .stderr(contains("index missing"));
}

// ---------- init v2: whole-repo scan, vendoring via gitignore, heuristics ----------

#[test]
fn init_scans_whole_repo_excluding_vendoring_via_gitignore() {
    let dir = setup_project();
    std::fs::remove_dir_all(dir.path().join(".cordel")).expect("remove config");
    // vendoring is now excluded through the project's own .gitignore
    std::fs::write(dir.path().join(".gitignore"), "node_modules/\n").expect("write");
    std::fs::create_dir_all(dir.path().join("node_modules/pkg")).expect("mkdir");
    std::fs::write(
        dir.path().join("node_modules/pkg/README.md"),
        "## Vendored\nvendored readme content\n",
    )
    .expect("write");
    std::fs::create_dir_all(dir.path().join("docs/specs")).expect("mkdir");
    std::fs::write(
        dir.path().join("docs/specs/auth-spec.md"),
        "## Auth Spec\nthe auth module handles token verification\n",
    )
    .expect("write");
    std::fs::create_dir_all(dir.path().join("docs/adr")).expect("mkdir");
    std::fs::write(
        dir.path().join("docs/adr/ADR-001.md"),
        "## ADR 001: nunca commitar .env\nsecrets nunca entram no repositorio\n",
    )
    .expect("write");
    std::fs::write(dir.path().join("LICENSE.md"), "license text\n").expect("write");

    bin()
        .current_dir(dir.path())
        .args(["init"])
        .assert()
        .success()
        .stdout(contains("proposals: 4 new candidate(s)"));

    let proposals =
        std::fs::read_to_string(dir.path().join(".cordel/proposals.jsonl")).expect("proposals");
    assert!(proposals.contains("\"kind\":\"rule\""));
    assert!(proposals.contains("\"priority\":\"hard\""));
    assert!(proposals.contains("adr-001-nunca-commitar-env"));
    assert!(proposals.contains("\"kind\":\"reference\""));
    assert!(proposals.contains("suggested_path"));
    assert!(proposals.contains("docs/specs/auth-spec.md"));
    assert!(!proposals.contains("vendored readme"));
    assert!(!proposals.contains("license text"));
}

#[test]
fn reference_rules_are_searchable_but_never_injected() {
    let dir = setup_project();
    std::fs::write(
        dir.path().join("docs/rules/legacy-spec.md"),
        "---\nid: legacy-auth-spec\nkind: reference\ntags: [spec]\npriority: soft\nstatus: active\nrationale: spec material, search only\n---\n\nSpec body about token verification.\n",
    )
    .expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["context", "token", "--path", "src/api/mod.py"])
        .assert()
        .success()
        .stdout(contains("legacy-auth-spec").not());

    bin()
        .current_dir(dir.path())
        .args(["search", "verification"])
        .assert()
        .success()
        .stdout(contains("legacy-auth-spec"));

    bin()
        .current_dir(dir.path())
        .args(["list", "--only", "reference"])
        .assert()
        .success()
        .stdout(contains("legacy-auth-spec"));
    bin()
        .current_dir(dir.path())
        .args(["list", "--only", "rule"])
        .assert()
        .success()
        .stdout(contains("legacy-auth-spec").not());

    bin()
        .current_dir(dir.path())
        .args(["embed"])
        .assert()
        .success()
        .stdout(contains("3 rule(s) vectorized"));
}

#[test]
fn rebuild_refreshes_proposals_for_new_material() {
    let dir = setup_project();
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    // new legacy material appears after the first rebuild
    std::fs::write(
        dir.path().join("CLAUDE.md"),
        "## Rate Limit Rules\nnever exceed 100 rps\n",
    )
    .expect("write");

    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success()
        .stdout(contains("proposals: 1 new candidate(s)"));

    // idempotent: a third rebuild adds nothing new
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();
    let proposals =
        std::fs::read_to_string(dir.path().join(".cordel/proposals.jsonl")).expect("proposals");
    assert_eq!(
        proposals
            .lines()
            .filter(|line| line.contains("rate-limit-rules"))
            .count(),
        1
    );
}

#[test]
fn mine_outputs_json_inventory_for_agents() {
    let dir = setup_project();
    // root-level md creates the (root) cluster with a moat candidate
    std::fs::write(dir.path().join("CLAUDE.md"), "## Legacy\nmoat material\n").expect("write");
    bin()
        .current_dir(dir.path())
        .args(["rebuild"])
        .assert()
        .success();

    bin()
        .current_dir(dir.path())
        .args(["mine", "--format", "json"])
        .assert()
        .success()
        .stdout(contains("\"clusters\""))
        .stdout(contains("\"kind_hint\""))
        .stdout(contains("(root)"))
        .stdout(contains("moat_candidates"))
        .stdout(contains("docs/rules"));

    bin()
        .current_dir(dir.path())
        .args(["mine"])
        .assert()
        .success()
        .stdout(contains("layout inventory"));
}
