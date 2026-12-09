//! `shoji`, the shoji command-line client.

use std::process::ExitCode;

use clap::Parser;
use shoji_cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_max_level(cli.log_level())
        .with_writer(std::io::stderr)
        .without_time()
        .init();
    shoji_cli::run(&cli)
}
