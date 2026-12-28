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
  status TEXT, tags TEXT, rationale TEXT, body TEXT, token_count INTEGER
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
";

/// Open (and initialize) the index database.
pub fn open(path: &Path) -> Result<Connection, CordelError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let connection = Connection::open(path)?;
    connection.execute_batch(DDL)?;
    Ok(connection)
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
        "INSERT INTO rule (id, source_path, hash, priority, status, tags, rationale, body, token_count)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    statement.execute(duckdb::params![
        record.id,
        record.source_path,
        record.hash,
        record.priority,
        record.status,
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
    Ok(())
}

/// Load all injectable rules (status = active) with their scopes.
pub fn load_rules(connection: &Connection) -> Result<Vec<RuleRow>, CordelError> {
    let mut statement = connection.prepare(
        "SELECT id, source_path, priority, status, tags, rationale, body, token_count
         FROM rule WHERE status = 'active'
         ORDER BY CASE WHEN priority = 'hard' THEN 0 ELSE 1 END, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, i64>(7)?,
        ))
    })?;

    let mut rules = Vec::new();
    for row in rows {
        let (id, source_path, priority, status, tags_json, rationale, body, token_count) = row?;
        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let scopes = load_scopes(connection, &id)?;
        rules.push(RuleRow {
            id,
            source_path,
            priority,
            status,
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
