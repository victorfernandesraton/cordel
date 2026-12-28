//! `cordel` — normative corpus CLI for AI agents.
//!
//! Scope-based selective injection of `.md` rules with token measurement.
//! All code-facing strings are English (design section 17.2); repository
//! documentation is PT-BR.

pub mod cli;
pub mod config;
pub mod context;
pub mod count;
pub mod err;
pub mod frontmatter;
pub mod index;
pub mod lint;
pub mod md;
pub mod rebuild;
pub mod scope;
pub mod tokens;

use std::process::ExitCode;

use crate::err::CordelError;

/// Exit codes fixed by the design (section 17.3).
pub mod exit {
    pub const OK: i32 = 0;
    pub const GENERAL_ERROR: i32 = 1;
    pub const LINT_FAILED: i32 = 2;
    pub const BUDGET_EXCEEDED: i32 = 3;
}

/// Dispatch a parsed command and return the process exit code.
pub fn run(cli: cli::Cli) -> ExitCode {
    let code = match cli.command {
        cli::Cmd::Rebuild(args) => match rebuild::run(&args) {
            Ok(()) => exit::OK,
            Err(e) => fail(&e),
        },
        cli::Cmd::Context(args) => {
            let out = context::run(&args);
            print!("{}", out.stdout);
            eprint!("{}", out.stderr);
            out.exit
        }
        cli::Cmd::Lint(args) => match lint::run(&args) {
            Ok(code) => code,
            Err(e) => fail(&e),
        },
        cli::Cmd::Count(args) => match count::run(&args) {
            Ok(()) => exit::OK,
            Err(e) => fail(&e),
        },
    };
    ExitCode::from(code as u8)
}

fn fail(e: &CordelError) -> i32 {
    eprintln!("error: {e}");
    exit::GENERAL_ERROR
}
