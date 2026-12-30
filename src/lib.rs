//! `cordel` — normative corpus CLI for AI agents.
//!
//! Scope-based selective injection of `.md` rules with token measurement.
//! All code-facing strings are English (design section 17.2); repository
//! documentation is PT-BR.

pub mod cli;
pub mod config;
pub mod context;
pub mod count;
pub mod doctor;
pub mod dupes;
pub mod embed;
pub mod err;
pub mod fmtcmd;
pub mod frontmatter;
pub mod index;
pub mod init;
pub mod lint;
pub mod list;
pub mod md;
pub mod mine;
pub mod mirror;
pub mod proposals;
pub mod propose;
pub mod rebuild;
pub mod scope;
pub mod search;
pub mod stale;
pub mod stats;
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
        cli::Cmd::Rebuild(args) => result_code(rebuild::run(&args)),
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
        cli::Cmd::Count(args) => result_code(count::run(&args)),
        cli::Cmd::List(args) => result_code(list::run(&args)),
        cli::Cmd::Search(args) => result_code(search::run(&args)),
        cli::Cmd::Stale => result_code(stale::run()),
        cli::Cmd::Mirror(args) => result_code(mirror::run(&args)),
        cli::Cmd::Fmt(args) => result_code(fmtcmd::run(&args)),
        cli::Cmd::Doctor(args) => result_code(doctor::run(&args)),
        cli::Cmd::Propose(args) => result_code(propose::run(&args)),
        cli::Cmd::Embed(args) => result_code(embed::run(&args)),
        cli::Cmd::Dupes(args) => result_code(dupes::run(&args)),
        cli::Cmd::Init(args) => result_code(init::run(&args)),
        cli::Cmd::Mine(args) => result_code(mine::run(&args)),
    };
    ExitCode::from(code as u8)
}

fn result_code(result: Result<(), CordelError>) -> i32 {
    match result {
        Ok(()) => exit::OK,
        Err(e) => fail(&e),
    }
}

fn fail(e: &CordelError) -> i32 {
    eprintln!("error: {e}");
    exit::GENERAL_ERROR
}
