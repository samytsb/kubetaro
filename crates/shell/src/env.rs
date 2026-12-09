//! The writer side of `--print-env`. Private: it uses kd-core
//! (`kd_core::live::env_dump`, the format shared with the reader); the public entries
//! are [`crate::cli::print_env`] and [`crate::login_env`].

use std::io::Write;

/// The variable the reader exports as `1` for the rc files of the login shell.
pub(crate) const RESOLVING_ENV_VAR: &str = kd_core::live::RESOLVING_ENV_VAR;

/// Whether `marker` is a valid dump marker (16 to 64 ASCII letters or digits).
pub(crate) fn is_valid_marker(marker: &str) -> bool {
    kd_core::live::env_dump::is_valid_marker(marker)
}

/// Writes the environment of this process (UTF-8 variables only) between the tokens of
/// `marker`, with `kd_core::live::write_env_dump`.
///
/// [`RESOLVING_ENV_VAR`] is left out: it only tells the rc files that the app is
/// reading the environment, and must not reach the exec plugins.
pub(crate) fn print_env(marker: &str, out: &mut impl Write) -> std::io::Result<()> {
    let vars = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| name != RESOLVING_ENV_VAR);
    kd_core::live::write_env_dump(out, marker, vars)
}
