//! `cargo xtask`: workspace automation for Kubetaro.
//!
//! `cargo xtask bundle [--install]` builds a local `Kubetaro.app`; `cargo xtask release`
//! cuts a version and `cargo xtask release-notes <tag>` prints its notes. std only: it has
//! to build on a bare toolchain.

mod bundle;
mod cli;
mod release;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(cli::Command::Help) => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(cli::Command::Bundle(opts)) => bundle::run_cli(&opts),
        Ok(cli::Command::Release(opts)) => release::run_cli(&opts),
        Ok(cli::Command::ReleaseNotes(tag)) => release::run_notes_cli(&tag),
        Err(message) => {
            eprintln!("error: {message}\n\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}
