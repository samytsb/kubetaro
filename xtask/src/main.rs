//! `cargo xtask`: workspace automation for Kubetaro.
//!
//! `cargo xtask bundle [--install]` builds a local `Kubetaro.app`. std only: it has
//! to build on a bare toolchain.

mod bundle;
mod cli;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(cli::Command::Help) => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(cli::Command::Bundle(opts)) => bundle::run_cli(&opts),
        Err(message) => {
            eprintln!("error: {message}\n\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}
