//! Everything `cargo xtask` prints for the user.
//!
//! This is the only module that writes to the terminal. Everything goes to standard
//! error, like Cargo's own progress output, so it never mixes with a tool's results.

#![expect(
    clippy::print_stderr,
    reason = "this module is xtask's user-facing output"
)]

use std::error::Error as _;

use crate::Error;
use crate::toolchain::Diagnosis;

/// Announces the start of a stage of work.
pub(crate) fn step(title: &str) {
    eprintln!("\n==> {title}");
}

/// Echoes a command line before it runs.
pub(crate) fn command(line: &str) {
    eprintln!("    $ {line}");
}

/// Reports that a task finished successfully.
pub(crate) fn success(message: &str) {
    eprintln!("\n✓ {message}");
}

/// Prints one line per prerequisite check, with the fix under each failure.
pub(crate) fn diagnosis(diagnosis: &Diagnosis) {
    eprintln!("\nPrerequisites:");
    let width = diagnosis
        .checks()
        .iter()
        .map(|check| check.name.len())
        .max()
        .unwrap_or(0);
    for check in diagnosis.checks() {
        let mark = if check.fix.is_none() { "✓" } else { "✗" };
        eprintln!("  {mark} {:width$}  {}", check.name, check.found);
        if let Some(fix) = &check.fix {
            eprintln!("    {:width$}  fix: {fix}", "");
        }
    }
}

/// Prints why a task failed, with each underlying cause on its own line.
pub fn report_failure(error: &Error) {
    eprintln!("\nerror: {error}");
    let mut cause = error.source();
    while let Some(inner) = cause {
        eprintln!("  caused by: {inner}");
        cause = inner.source();
    }
}
