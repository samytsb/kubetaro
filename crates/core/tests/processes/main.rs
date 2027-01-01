//! What kd-core does with real programs: exec plugins, the login shell, `kubectl port-forward`,
//! all played by `/bin/sh` scripts.
//!
//! Apart from `engine`: some of these programs have a few hundred milliseconds to answer, which
//! the other tests would take from them.
#![cfg(unix)]

mod auth_support;

mod auth_exec;
mod auth_login_env;
mod auth_static;
mod port_forward;
