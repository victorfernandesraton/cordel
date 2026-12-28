//! `cordel stale` — fail (exit 1) when the index is out of date with the
//! `.md` sources. CI gate against the silent-failure mode (design 11).

use crate::config;
use crate::err::CordelError;
use crate::index;
use crate::rebuild;

/// Run the stale check.
pub fn run() -> Result<(), CordelError> {
    let config = config::load()?;
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let connection = index::open(&config.index_path)?;
    let rules = index::load_rules(&connection, false)?;
    let mut stale = Vec::new();

    for rule in &rules {
        let path = config.repo_root.join(&rule.source_path);
        let content = match std::fs::read_to_string(&path) {
            Ok(content) => content,
            Err(_) => {
                stale.push(format!("{}: source file missing", rule.source_path));
                continue;
            }
        };
        if rebuild::hash_content(&content) != rule_hash(&connection, &rule.id)? {
            stale.push(format!("{}: changed since last rebuild", rule.source_path));
        }
    }
    if stale.is_empty() {
        println!("index is up to date with the sources");
        return Ok(());
    }
    for item in &stale {
        eprintln!("stale: {item}");
    }
    Err(CordelError::Index(format!(
        "{} stale source(s): run `cordel rebuild`",
        stale.len()
    )))
}

/// The stored hash of a rule (source_file content hash at rebuild time).
fn rule_hash(connection: &duckdb::Connection, rule_id: &str) -> Result<String, CordelError> {
    let mut statement = connection.prepare("SELECT hash FROM rule WHERE id = ?")?;
    let hash = statement.query_row([rule_id], |row| row.get::<_, String>(0))?;
    Ok(hash)
}
