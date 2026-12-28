//! Round-trip test of the DuckDB index: insert a rule with tables/blocks,
//! reload it back through the same query path used by `context`.

use cordel_cli::index::{self, RuleRecord};
use cordel_cli::md;

fn record(id: &str, scopes: &[&str]) -> RuleRecord {
    RuleRecord {
        id: id.to_string(),
        source_path: format!("docs/rules/{id}.md"),
        hash: "abc123".to_string(),
        priority: "hard".to_string(),
        status: "active".to_string(),
        kind: "rule".to_string(),
        tags: vec!["auth".to_string()],
        rationale: "keep auth consistent".to_string(),
        body: "rule body".to_string(),
        token_count: 42,
        scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
    }
}

#[test]
fn insert_and_load_rule_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("index.duckdb");
    let connection = index::open(&path).expect("open");

    let scopes = vec!["src/api/**", "!src/api/legacy/**"];
    let table = md::TableData {
        name: "Permissoes".to_string(),
        cols: vec!["papel".to_string(), "acao".to_string()],
        rows: vec![vec!["admin".to_string(), "allow".to_string()]],
    };
    let block = md::BlockData {
        kind: "mermaid".to_string(),
        heading: "Flow".to_string(),
        text: "flowchart LR\n  A --> B".to_string(),
        nodes: vec![md::NodeDef {
            id: "A".into(),
            label: "auth".into(),
        }],
        edges: vec![md::EdgeDef {
            src: "A".into(),
            dst: "B".into(),
            label: String::new(),
        }],
    };
    let image = md::ImageData {
        url: "img/arch.png".to_string(),
        alt: "architecture".to_string(),
        title: "Arch".to_string(),
        heading: "Diagrams".to_string(),
    };

    index::insert_rule(
        &connection,
        &record("auth", &scopes),
        &[table],
        &[block],
        &[image],
    )
    .expect("insert");
    index::insert_rule(&connection, &record("docs-rule", &[]), &[], &[], &[]).expect("insert");

    let rules = index::load_rules(&connection, true).expect("load");
    assert_eq!(rules.len(), 2);

    let auth = rules.iter().find(|rule| rule.id == "auth").expect("found");
    assert_eq!(auth.priority, "hard");
    assert_eq!(auth.token_count, 42);
    assert_eq!(auth.scopes, vec!["src/api/**", "!src/api/legacy/**"]);
    assert_eq!(auth.tags, vec!["auth".to_string()]);
    assert_eq!(auth.body, "rule body");
}

#[test]
fn load_rules_orders_hard_first() {
    let dir = tempfile::tempdir().expect("tempdir");
    let connection = index::open(&dir.path().join("index.duckdb")).expect("open");
    index::insert_rule(&connection, &record("a-soft", &[]), &[], &[], &[]).expect("insert");

    let mut soft = record("b-soft", &[]);
    soft.priority = "soft".to_string();
    index::insert_rule(&connection, &soft, &[], &[], &[]).expect("insert");

    let rules = index::load_rules(&connection, true).expect("load");
    assert_eq!(rules[0].priority, "hard");
    assert_eq!(rules[1].priority, "soft");
}

#[test]
fn reopen_is_idempotent_ddl() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("index.duckdb");
    let connection = index::open(&path).expect("open first");
    index::insert_rule(&connection, &record("auth", &[]), &[], &[], &[]).expect("insert");
    drop(connection);

    let connection = index::open(&path).expect("open second");
    let rules = index::load_rules(&connection, true).expect("load");
    assert_eq!(rules.len(), 1);
}

#[test]
fn embeddings_store_and_load() {
    use cordel_cli::index;
    let dir = tempfile::tempdir().expect("tempdir");
    let connection = index::open(&dir.path().join("index.duckdb")).expect("open");
    let vector = vec![0.5_f32, -0.5, 1.0];
    index::store_embedding(&connection, "auth", "hashing-256", 3, &vector).expect("store");
    let embeddings = index::load_embeddings(&connection, "hashing-256").expect("load");
    assert_eq!(embeddings.len(), 1);
    assert_eq!(embeddings[0].rule_id, "auth");
    assert_eq!(embeddings[0].vector, vec![0.5, -0.5, 1.0]);
    assert!(index::load_embeddings(&connection, "other-model")
        .expect("load")
        .is_empty());
}

#[test]
fn artifacts_are_searchable_by_word() {
    use cordel_cli::index::{self};
    let dir = tempfile::tempdir().expect("tempdir");
    let connection = index::open(&dir.path().join("index.duckdb")).expect("open");
    let table = cordel_cli::md::TableData {
        name: "Permissoes".into(),
        cols: vec!["papel".into(), "acao".into()],
        rows: vec![vec!["admin".into(), "allow".into()]],
    };
    let block = cordel_cli::md::BlockData {
        kind: "mermaid".into(),
        heading: "Flow".into(),
        text: "API[api] -->|sql| DB[postgres]".into(),
        nodes: vec![],
        edges: vec![],
    };
    index::insert_rule(&connection, &record("auth", &[]), &[table], &[block], &[]).expect("insert");
    let hits = index::search_artifacts(&connection, &["admin".to_string(), "allow".to_string()])
        .expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, "table");
    assert!(hits[0].text.contains("admin allow"));

    assert!(index::search_artifacts(&connection, &["zzz".to_string()])
        .expect("search")
        .is_empty());
    let diagrams = index::rules_with_artifact(&connection, "diagram").expect("query");
    assert_eq!(diagrams, vec!["auth".to_string()]);
    assert!(index::rules_with_artifact(&connection, "image")
        .expect("query")
        .is_empty());
}
