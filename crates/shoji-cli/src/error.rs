//! Why a command failed.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use shoji_protocol::PathsError;

/// Why a command failed. Every variant is something the user can act on; its message
/// says what happened and, where it helps, where to look.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    /// The daemon answered with an error, or refused the connection.
    #[error("{}", .0.message)]
    Daemon(shoji_protocol::Error),

    /// The daemon's socket can't be placed: no home directory, or too long a path.
    #[error(transparent)]
    Paths(#[from] PathsError),

    /// Connecting to the socket failed for a reason starting a daemon can't fix.
    #[error("can't connect to the daemon's socket {}: {source}", socket.display())]
    Connect {
        /// The socket.
        socket: PathBuf,
        /// Why connecting failed.
        source: io::Error,
    },

    /// The daemon's executable couldn't be found or started.
    #[error("can't start the daemon {}: {source}", path.display())]
    Spawn {
        /// The executable.
        path: PathBuf,
        /// Why it couldn't be started.
        source: io::Error,
    },

    /// A daemon was started but never answered on its socket.
    #[error("the daemon didn't start{}; its logs are in {}", stderr_suffix(.stderr), log_dir.display())]
    NotStarted {
        /// What the daemon wrote to standard error, if it wrote anything.
        stderr: String,
        /// Where the daemon keeps its logs.
        log_dir: PathBuf,
    },

    /// Reading from or writing to the daemon failed.
    #[error("lost the connection to the daemon: {0}")]
    Io(#[source] io::Error),

    /// The daemon closed the connection before answering.
    #[error("the daemon closed the connection")]
    Disconnected,

    /// The daemon took too long to answer.
    #[error("the daemon didn't answer within {} s", .0.as_secs())]
    NoAnswer(Duration),

    /// The daemon sent something that breaks the protocol. A bug in one side.
    #[error("the daemon sent something unexpected: {0}")]
    Protocol(String),

    /// Standard input couldn't be read, or isn't UTF-8 text.
    #[error("can't read standard input: {0}")]
    Stdin(#[source] io::Error),

    /// The current directory, needed to start a pane in it, is unavailable.
    #[error("can't find the current directory: {0}")]
    CurrentDir(#[source] io::Error),

    /// A result has no JSON form: it holds an enum value this build doesn't know.
    #[error("can't print the result as JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// The error as the protocol's `Error`, for `--json` output. Errors that didn't come
    /// from the daemon have no code, so their JSON form has only a message.
    pub(crate) fn into_wire(self) -> shoji_protocol::Error {
        match self {
            Self::Daemon(error) => error,
            other => shoji_protocol::Error {
                message: other.to_string(),
                ..shoji_protocol::Error::default()
            },
        }
    }
}

fn stderr_suffix(stderr: &str) -> String {
    let stderr = stderr.trim();
    if stderr.is_empty() {
        String::new()
    } else {
        format!(" ({stderr})")
    }
}
