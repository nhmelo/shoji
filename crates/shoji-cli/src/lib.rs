//! The shoji command-line client, `shoji`: people, scripts and agents drive the daemon's
//! sessions with it.
//!
//! Each command becomes one or more protocol requests (see `shoji-protocol`), sent to the
//! daemon of the chosen channel, which is started if it isn't running. Results print
//! for people, or with `--json` in the protocol's JSON form, so agents and scripts read
//! the same shapes the protocol documents.

mod cli;
mod connection;
mod error;
mod output;

use std::process::ExitCode;

pub use cli::Cli;

use crate::connection::Connection;
use crate::error::Error;

/// Carries out the command `cli` describes and prints its result, or why it failed.
///
/// Returns the exit code for the process: success, or failure if the command failed.
pub fn run(cli: &Cli) -> ExitCode {
    match execute(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output::failure(cli.json(), error);
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: &Cli) -> Result<(), Error> {
    let requests = cli.requests()?;
    let mut connection = Connection::open(cli.channel())?;
    let mut result = None;
    for body in requests {
        result = Some(connection.request(body)?);
    }
    let result = result.expect("every command makes at least one request");
    output::result(cli.json(), &result)
}
