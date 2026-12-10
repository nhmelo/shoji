//! The one error type every task returns.

use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

/// Why a task stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A prerequisite is missing or the wrong version. The diagnosis printed before this
    /// error says which, and how to fix it.
    #[error("prerequisites are missing or out of date; see the fixes above")]
    Prerequisites,

    /// An external program couldn't be started at all.
    #[error("could not start `{program}`")]
    Spawn {
        /// The program that failed to start.
        program: String,
        /// Why it failed to start.
        #[source]
        source: io::Error,
    },

    /// An external program started, but looking after it failed: waiting for it,
    /// stopping it, or writing its input.
    #[error("could not {action} `{program}`")]
    Supervise {
        /// The program being looked after.
        program: String,
        /// What failed, as a verb phrase: "wait for", "stop" or "write input to".
        action: &'static str,
        /// Why it failed.
        #[source]
        source: io::Error,
    },

    /// An external program ran and reported failure. Its own output says why.
    #[error("`{command}` failed ({status})")]
    CommandFailed {
        /// The full command line.
        command: String,
        /// How the program exited.
        status: ExitStatus,
    },

    /// An external program was still running when its time limit passed, so it was
    /// stopped. Its output so far shows where it got to.
    #[error("`{command}` was stopped after running for {limit:?}")]
    TimedOut {
        /// The full command line.
        command: String,
        /// How long it was allowed to run.
        limit: Duration,
    },

    /// An external program succeeded but printed something we couldn't interpret.
    #[error("unexpected output from `{command}`: {detail}")]
    UnexpectedOutput {
        /// The full command line.
        command: String,
        /// What was wrong with the output.
        detail: String,
    },

    /// A download isn't the pinned file: its checksum differs from the pinned one.
    #[error("{url} has SHA-256 {actual}, but {expected} is pinned")]
    ChecksumMismatch {
        /// Where it was downloaded from.
        url: String,
        /// The pinned checksum.
        expected: String,
        /// The checksum of what was downloaded.
        actual: String,
    },

    /// A generator rejected its input, such as a protocol schema with a syntax error.
    #[error("could not generate {}: {detail}", path.display())]
    Generator {
        /// The file being generated.
        path: PathBuf,
        /// What the generator reported.
        detail: String,
    },

    /// A generated file differs from what its generator produces now.
    #[error("{} is out of date; run `cargo xtask codegen`", path.display())]
    StaleGeneratedCode {
        /// The committed file.
        path: PathBuf,
    },

    /// A file system operation failed.
    #[error("{action} {}", path.display())]
    Io {
        /// What was being done, as a present participle: "creating", "writing".
        action: &'static str,
        /// The path it was being done to.
        path: PathBuf,
        /// The underlying failure.
        #[source]
        source: io::Error,
    },
}
