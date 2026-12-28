//! DuckDB index schema and access. The index is derived and disposable:
//! every rebuild truncates and repopulates; it is never committed.

use std::path::Path;

use duckdb::Connection;

use crate::err::CordelError;

/// A rule row as loaded from the index for injection.
#[derive(Debug, Clone)]
pub struct RuleRow {
    pub id: String,
    pub source_path: String,
    pub priority: String,
    pub status: String,
    pub kind: String,
    pub tags: Vec<String>,
    pub rationale: String,
    pub body: String,
    pub token_count: usize,
    pub scopes: Vec<String>,
}

const DDL: &str = "
CREATE TABLE IF NOT EXISTS source_file (path TEXT PRIMARY KEY, hash TEXT, mtime BIGINT);
CREATE TABLE IF NOT EXISTS rule (
  id TEXT PRIMARY KEY, source_path TEXT, hash TEXT, priority TEXT,
  status TEXT, kind TEXT, tags TEXT, rationale TEXT, body TEXT, token_count INTEGER
);
CREATE TABLE IF NOT EXISTS rule_scope (
  rule_id TEXT, pattern TEXT, is_negative BOOLEAN, order_idx INTEGER
);
CREATE TABLE IF NOT EXISTS md_table (
  rule_id TEXT, name TEXT, n_cols INTEGER, n_rows INTEGER, source_hash TEXT
);
CREATE TABLE IF NOT EXISTS md_column (
  rule_id TEXT, table_idx INTEGER, col_idx INTEGER, name TEXT, dtype TEXT
);
CREATE TABLE IF NOT EXISTS md_row (
  rule_id TEXT, table_idx INTEGER, row_idx INTEGER, row_json TEXT, text_flat TEXT
);
CREATE TABLE IF NOT EXISTS md_block (
  rule_id TEXT, kind TEXT, block_idx INTEGER, heading TEXT, text_flat TEXT, source_hash TEXT
);
CREATE TABLE IF NOT EXISTS md_block_node (
  rule_id TEXT, block_idx INTEGER, node_id TEXT, label TEXT
);
CREATE TABLE IF NOT EXISTS md_block_edge (
  rule_id TEXT, block_idx INTEGER, src TEXT, dst TEXT, label TEXT
);
CREATE TABLE IF NOT EXISTS rule_embedding (
  rule_id TEXT PRIMARY KEY, model TEXT, dim INTEGER, vector TEXT
);
";

/// Open (and initialize) the index database.
///
/// The index is derived and disposable: when an existing file has an
/// outdated schema (e.g. missing a column added later), all tables are
/// dropped and recreated; `rebuild` repopulates them.
pub fn open(path: &Path) -> Result<Connection, CordelError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let connection = Connection::open(path)?;
    if schema_outdated(&connection)? {
        connection.execute_batch(
            "DROP TABLE IF EXISTS rule;
             DROP TABLE IF EXISTS rule_scope;
             DROP TABLE IF EXISTS md_table;
             DROP TABLE IF EXISTS md_column;
             DROP TABLE IF EXISTS md_row;
             DROP TABLE IF EXISTS md_block;
             DROP TABLE IF EXISTS md_block_node;
             DROP TABLE IF EXISTS md_block_edge;
             DROP TABLE IF EXISTS rule_embedding;
             DROP TABLE IF EXISTS source_file;",
        )?;
    }
    connection.execute_batch(DDL)?;
    Ok(connection)
}

/// True when the `rule` table exists but lacks a required column.
fn schema_outdated(connection: &Connection) -> Result<bool, CordelError> {
    let exists = connection
        .query_row(
            "SELECT count(*) FROM duckdb_tables() WHERE table_name = 'rule'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .unwrap_or(false);
    if !exists {
        return Ok(false);
    }
    let has_kind = connection
        .query_row(
            "SELECT count(*) FROM duckdb_columns() WHERE table_name = 'rule' AND column_name = 'kind'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .unwrap_or(false);
    Ok(!has_kind)
}

/// Truncate all derived tables for a clean rebuild.
pub fn truncate(connection: &Connection) -> Result<(), CordelError> {
    connection.execute_batch(
        "DELETE FROM rule;
         DELETE FROM rule_scope;
         DELETE FROM md_table;
         DELETE FROM md_column;
         DELETE FROM md_row;
         DELETE FROM md_block;
         DELETE FROM md_block_node;
         DELETE FROM md_block_edge;
         DELETE FROM source_file;",
    )?;
    Ok(())
}

/// One rule ready to be written to the index.
#[derive(Debug, Clone)]
pub struct RuleRecord {
    pub id: String,
    pub source_path: String,
    pub hash: String,
    pub priority: String,
    pub status: String,
    pub kind: String,
    pub tags: Vec<String>,
    pub rationale: String,
    pub body: String,
    pub token_count: usize,
    pub scopes: Vec<String>,
}

/// Insert one rule and its scopes/tables/blocks.
pub fn insert_rule(
    connection: &Connection,
    record: &RuleRecord,
    tables: &[crate::md::TableData],
    blocks: &[crate::md::BlockData],
    images: &[crate::md::ImageData],
) -> Result<(), CordelError> {
    let mut statement = connection.prepare(
        "INSERT INTO rule (id, source_path, hash, priority, status, kind, tags, rationale, body, token_count)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    statement.execute(duckdb::params![
        record.id,
        record.source_path,
        record.hash,
        record.priority,
        record.status,
        record.kind,
        serde_json::to_string(&record.tags).unwrap_or_else(|_| "[]".to_string()),
        record.rationale,
        record.body,
        record.token_count as i64,
    ])?;

    for (order, pattern) in record.scopes.iter().enumerate() {
        let negative = pattern.trim_start().starts_with('!');
        let mut scope_statement = connection.prepare(
            "INSERT INTO rule_scope (rule_id, pattern, is_negative, order_idx) VALUES (?, ?, ?, ?)",
        )?;
        scope_statement.execute(duckdb::params![record.id, pattern, negative, order as i64])?;
    }

    for (table_idx, table) in tables.iter().enumerate() {
        let mut table_statement = connection.prepare(
            "INSERT INTO md_table (rule_id, name, n_cols, n_rows, source_hash) VALUES (?, ?, ?, ?, ?)",
        )?;
        table_statement.execute(duckdb::params![
            record.id,
            table.name,
            table.cols.len() as i64,
            table.rows.len() as i64,
            record.hash,
        ])?;
        for (col_idx, column) in table.cols.iter().enumerate() {
            let mut col_statement = connection.prepare(
                "INSERT INTO md_column (rule_id, table_idx, col_idx, name, dtype) VALUES (?, ?, ?, ?, ?)",
            )?;
            col_statement.execute(duckdb::params![
                record.id,
                table_idx as i64,
                col_idx as i64,
                column,
                "text"
            ])?;
        }
        for (row_idx, row) in table.rows.iter().enumerate() {
            let row_json = crate::md::row_json(table, row);
            let text_flat = row.join(" ");
            let mut row_statement = connection.prepare(
                "INSERT INTO md_row (rule_id, table_idx, row_idx, row_json, text_flat) VALUES (?, ?, ?, ?, ?)",
            )?;
            row_statement.execute(duckdb::params![
                record.id,
                table_idx as i64,
                row_idx as i64,
                row_json,
                text_flat,
            ])?;
        }
    }

    for (block_idx, block) in blocks.iter().enumerate() {
        let mut block_statement = connection.prepare(
            "INSERT INTO md_block (rule_id, kind, block_idx, heading, text_flat, source_hash) VALUES (?, ?, ?, ?, ?, ?)",
        )?;
        block_statement.execute(duckdb::params![
            record.id,
            block.kind,
            block_idx as i64,
            block.heading,
            crate::md::block_text_flat(block),
            record.hash,
        ])?;
    }

    // Images store the pointer only: url/alt/heading, no binary.
    for (block_idx, image) in images.iter().enumerate() {
        let mut image_statement = connection.prepare(
            "INSERT INTO md_block (rule_id, kind, block_idx, heading, text_flat, source_hash) VALUES (?, ?, ?, ?, ?, ?)",
        )?;
        image_statement.execute(duckdb::params![
            record.id,
            format!("image:{}", image.url),
            block_idx as i64,
            image.heading,
            format!("{} {}", image.alt, image.title),
            record.hash,
        ])?;
    }

    // Mermaid graph nodes and edges (design 5.3, pós-MVP extraction).
    for (block_idx, block) in blocks.iter().enumerate() {
        for node in &block.nodes {
            let mut node_statement = connection.prepare(
                "INSERT INTO md_block_node (rule_id, block_idx, node_id, label) VALUES (?, ?, ?, ?)",
            )?;
            node_statement.execute(duckdb::params![
                record.id,
                block_idx as i64,
                node.id,
                node.label,
            ])?;
        }
        for edge in &block.edges {
            let mut edge_statement = connection.prepare(
                "INSERT INTO md_block_edge (rule_id, block_idx, src, dst, label) VALUES (?, ?, ?, ?, ?)",
            )?;
            edge_statement.execute(duckdb::params![
                record.id,
                block_idx as i64,
                edge.src,
                edge.dst,
                edge.label,
            ])?;
        }
    }
    Ok(())
}

/// Load active rules; `include_reference` false keeps only injectable ones
/// (kind = rule). Search/list/embed pass true: reference docs are
/// searchable but never injected (design 18).
pub fn load_rules(
    connection: &Connection,
    include_reference: bool,
) -> Result<Vec<RuleRow>, CordelError> {
    let kind_filter = if include_reference {
        ""
    } else {
        " AND kind != 'reference'"
    };
    let sql = format!(
        "SELECT id, source_path, priority, status, kind, tags, rationale, body, token_count
         FROM rule WHERE status = 'active'{kind_filter}
         ORDER BY CASE WHEN priority = 'hard' THEN 0 ELSE 1 END, id"
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, i64>(8)?,
        ))
    })?;

    let mut rules = Vec::new();
    for row in rows {
        let (id, source_path, priority, status, kind, tags_json, rationale, body, token_count) =
            row?;
        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let scopes = load_scopes(connection, &id)?;
        rules.push(RuleRow {
            id,
            source_path,
            priority,
            status,
            kind,
            tags,
            rationale,
            body,
            token_count: token_count.max(0) as usize,
            scopes,
        });
    }
    Ok(rules)
}

fn load_scopes(connection: &Connection, rule_id: &str) -> Result<Vec<String>, CordelError> {
    let mut statement = connection
        .prepare("SELECT pattern FROM rule_scope WHERE rule_id = ? ORDER BY order_idx")?;
    let rows = statement.query_map([rule_id], |row| row.get::<_, String>(0))?;
    let mut scopes = Vec::new();
    for row in rows {
        scopes.push(row?);
    }
    Ok(scopes)
}

/// Rules that carry at least one artifact of the given kind.
pub fn rules_with_artifact(
    connection: &Connection,
    kind: &str,
) -> Result<Vec<String>, CordelError> {
    let sql = match kind {
        "table" => "SELECT DISTINCT rule_id FROM md_table",
        "diagram" => "SELECT DISTINCT rule_id FROM md_block WHERE kind IN ('mermaid', 'plantuml')",
        "image" => "SELECT DISTINCT rule_id FROM md_block WHERE kind LIKE 'image:%'",
        _ => return Ok(Vec::new()),
    };
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(row?);
    }
    Ok(ids)
}

/// Artifact hits for lexical search over tables, diagrams and images.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtifactHit {
    pub kind: String,
    pub source_path: String,
    pub heading: String,
    pub text: String,
}

/// Search artifact flat text for query words; rank by hit count.
pub fn search_artifacts(
    connection: &Connection,
    words: &[String],
) -> Result<Vec<ArtifactHit>, CordelError> {
    let mut statement = connection.prepare(
        "SELECT 'table', r.source_path, t.name, m.text_flat
         FROM md_row m JOIN rule r ON r.id = m.rule_id
         JOIN md_table t ON t.rule_id = m.rule_id
         UNION ALL
         SELECT 'diagram', r.source_path, b.heading, b.text_flat
         FROM md_block b JOIN rule r ON r.id = b.rule_id
         WHERE b.kind IN ('mermaid', 'plantuml')",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;

    let mut hits = Vec::new();
    for row in rows {
        let (kind, source_path, heading, text) = row?;
        let lowered = text.to_ascii_lowercase();
        let score = words
            .iter()
            .filter(|word| lowered.contains(word.as_str()))
            .count();
        if score > 0 {
            hits.push(ArtifactHit {
                kind: kind.to_string(),
                source_path,
                heading,
                text,
            });
        }
    }
    hits.sort_by(|a, b| b.heading.cmp(&a.heading));
    Ok(hits)
}

/// Store one rule embedding (JSON float array; model is local by contract).
pub fn store_embedding(
    connection: &Connection,
    rule_id: &str,
    model: &str,
    dim: usize,
    vector: &[f32],
) -> Result<(), CordelError> {
    let json = serde_json::to_string(vector).unwrap_or_else(|_| "[]".to_string());
    connection.execute(
        "INSERT OR REPLACE INTO rule_embedding (rule_id, model, dim, vector) VALUES (?, ?, ?, ?)",
        duckdb::params![rule_id, model, dim as i64, json],
    )?;
    Ok(())
}

/// One stored embedding for cosine ranking.
#[derive(Debug, Clone)]
pub struct Embedding {
    pub rule_id: String,
    pub model: String,
    pub vector: Vec<f32>,
}

/// Load all embeddings for a model.
pub fn load_embeddings(
    connection: &Connection,
    model: &str,
) -> Result<Vec<Embedding>, CordelError> {
    let mut statement =
        connection.prepare("SELECT rule_id, model, vector FROM rule_embedding WHERE model = ?")?;
    let rows = statement.query_map([model], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (rule_id, model, json) = row?;
        let vector: Vec<f32> = serde_json::from_str(&json).unwrap_or_default();
        out.push(Embedding {
            rule_id,
            model,
            vector,
        });
    }
    Ok(out)
}
