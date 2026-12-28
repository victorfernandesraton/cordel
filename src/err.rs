//! Domain errors mapped to exit codes in [`crate::run`].

#[derive(Debug, thiserror::Error)]
pub enum CordelError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("config error: {0}")]
    Config(String),

    #[error("rule error: {0}")]
    Rule(String),

    #[error("index error: {0}")]
    Index(String),

    #[error("database error: {0}")]
    Db(#[from] duckdb::Error),

    #[error("not initialized: no .cordel/config.toml found above the current directory")]
    NotInitialized,

    #[error("index missing: run `cordel rebuild` before this command")]
    IndexMissing,
}
