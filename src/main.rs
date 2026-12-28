//! Binary entry point: thin dispatch, error mapping, nothing else.

use clap::Parser;

fn main() -> std::process::ExitCode {
    let cli = cordel_cli::cli::Cli::parse();
    cordel_cli::run(cli)
}
