//! kd-shell seen from outside: the `kd` command line, and the environment that a program started
//! by the login shell prints.
//!
//! Apart from `shell`: a program that starts holds the open files of this process, its locks
//! too, until it runs.

mod kd_cli;
mod print_env;
