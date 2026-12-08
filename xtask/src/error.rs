//! The one error type every task returns.

use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;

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

    /// An external program ran and reported failure. Its own output says why.
    #[error("`{command}` failed ({status})")]
    CommandFailed {
        /// The full command line.
        command: String,
        /// How the program exited.
        status: ExitStatus,
    },

    /// An external program succeeded but printed something we couldn't interpret.
    #[error("unexpected output from `{command}`: {detail}")]
    UnexpectedOutput {
        /// The full command line.
        command: String,
        /// What was wrong with the output.
        detail: String,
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
