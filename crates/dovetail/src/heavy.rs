//! `dovetail heavy -- <command>`: a heavy check, when it is its turn (`dovetail_core::heavy`).

use std::ffi::OsString;

use anyhow::Result;

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// The command, after `--`.
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<OsString>,
}

/// Ends with the command's own exit code.
pub(crate) fn run(args: &Args) -> Result<()> {
    std::process::exit(dovetail_core::heavy::run(&args.command)?)
}
