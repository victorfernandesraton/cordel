//! CLI definition (clap derive). Help text and flags are English, always.

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser, Debug)]
#[command(
    name = "cordel",
    version,
    about = "Normative corpus CLI for AI agents: inject only the rules that apply to the current task",
    after_help = "Source of truth stays in .md files; the DuckDB index is derived and disposable."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Rebuild the DuckDB index from the configured rule sources.
    Rebuild(RebuildArgs),
    /// Inject only the rules applicable to the task and target paths.
    Context(ContextArgs),
    /// Validate config and rules; exit 2 on failures.
    Lint(LintArgs),
    /// Count tokens of a file or stdin ("-").
    Count(CountArgs),
}

#[derive(clap::Args, Debug)]
pub struct RebuildArgs {
    /// Show the expanded source file list instead of indexing.
    #[arg(long)]
    pub list: bool,
}

#[derive(clap::Args, Debug)]
pub struct ContextArgs {
    /// Task description used for heuristic matching when no path is given.
    pub task: String,
    /// Target paths to match rule scopes against (repeatable).
    #[arg(long = "path")]
    pub paths: Vec<String>,
    /// Token budget for the injection (0 = unlimited).
    #[arg(long)]
    pub budget: Option<usize>,
    /// Report injection vs baseline economics to stderr.
    #[arg(long)]
    pub measure: bool,
    /// Explain why each rule was included or excluded (stderr).
    #[arg(long)]
    pub explain: bool,
    /// Output format of the injection (default: text).
    #[arg(long, value_enum, default_value = "text")]
    pub format: Format,
    /// What to do when the budget is exceeded.
    #[arg(long, value_enum, default_value = "warn")]
    pub on_exceed: OnExceed,
    /// Baseline for --measure: "realistic" (default) or "full".
    #[arg(long, default_value = "realistic")]
    pub baseline: String,
}

#[derive(clap::Args, Debug)]
pub struct LintArgs {
    /// Validate only the config file.
    #[arg(long)]
    pub config: bool,
    /// Treat warnings as errors.
    #[arg(long)]
    pub strict: bool,
}

#[derive(clap::Args, Debug)]
pub struct CountArgs {
    /// File to count, or "-" for stdin.
    pub file: Option<String>,
    /// Force a tokenizer model (default: env CORDEL_MODEL or config).
    #[arg(long)]
    pub model: Option<String>,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Text,
    Md,
    Json,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum OnExceed {
    Warn,
    Fail,
}
