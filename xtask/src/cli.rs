//! Argument parsing (std only, no clap: xtask builds on a bare toolchain).

use crate::bundle::BundleOptions;

pub const USAGE: &str = "\
cargo xtask: workspace automation (std only, no dependencies).

USAGE:
    cargo xtask bundle [--install]
    cargo xtask help

bundle builds kd-dioxus in release and writes target/bundle/Kubetaro.app, a
local unsigned app for this Mac that opens the context picker on the first launch,
then the current context of the kubeconfig; --install copies it to ~/Applications.
It is not a signed release build.
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Bundle(BundleOptions),
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut it = args.iter().map(String::as_str);
    match it.next() {
        None => Err("missing command".to_string()),
        Some("help" | "-h" | "--help") => Ok(Command::Help),
        Some("bundle") => parse_bundle(it),
        Some(other) => Err(format!("unknown command `{other}`")),
    }
}

fn parse_bundle<'a>(it: impl Iterator<Item = &'a str>) -> Result<Command, String> {
    let mut install = false;
    for arg in it {
        match arg {
            "-h" | "--help" => return Ok(Command::Help),
            "--install" => install = true,
            _ => return Err(format!("unknown option `{arg}`")),
        }
    }
    Ok(Command::Bundle(BundleOptions { install }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["deploy"])).is_err());
        assert!(parse(&args(&["doctor"])).is_err());
    }

    #[test]
    fn help_everywhere() {
        assert_eq!(parse(&args(&["help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["bundle", "-h"])), Ok(Command::Help));
    }

    #[test]
    fn bundle_takes_install_only() {
        assert_eq!(
            parse(&args(&["bundle"])),
            Ok(Command::Bundle(BundleOptions { install: false }))
        );
        assert_eq!(
            parse(&args(&["bundle", "--install"])),
            Ok(Command::Bundle(BundleOptions { install: true }))
        );
        assert!(parse(&args(&["bundle", "--sign"])).is_err());
    }
}
