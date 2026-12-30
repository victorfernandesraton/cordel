//! Binary entry point: thin dispatch, error mapping, nothing else.
//!
//! SIGPIPE reset: CLI pipelines (`cordel search ... | head`) die silently
//! on closed stdout (default Unix behavior) instead of panicking with
//! "failed printing to stdout: Broken pipe".

use clap::Parser;

fn main() -> std::process::ExitCode {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = cordel_cli::cli::Cli::parse();
    cordel_cli::run(cli)
}
