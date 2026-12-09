//! Where a daemon lives: the socket clients connect to, and where it keeps its state
//! and logs.
//!
//! Clients and the daemon must agree on these places, so they're defined here, once,
//! beside the messages that travel over the socket.

use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// The longest socket path macOS can bind or connect to, in bytes: `sockaddr_un`'s
/// `sun_path` holds 104 bytes, one of which is the terminating NUL.
const MAX_SOCKET_PATH: usize = 103;

/// The socket's file name, in the state directory.
const SOCKET_NAME: &str = "shojid.sock";

/// Which installation a daemon belongs to.
///
/// Each channel has its own daemon, state directory, socket and logs, so a dev build
/// never attaches to, or replaces, the daemon holding the user's real shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Builds made while working on shoji.
    Dev,
    /// The installation used day to day.
    Release,
}

impl Channel {
    /// The channel's name, as `shojid --channel` and `shoji --channel` take it: `dev` or
    /// `release`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = UnknownChannel;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "dev" => Ok(Self::Dev),
            "release" => Ok(Self::Release),
            _ => Err(UnknownChannel(name.to_owned())),
        }
    }
}

/// A channel name that is neither `dev` nor `release`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown channel '{0}': expected 'dev' or 'release'")]
pub struct UnknownChannel(pub String);

/// The places one daemon uses: a private state directory holding its lock file and
/// socket, and a log directory.
///
/// Every path is known to be usable when a value exists: in particular the socket path
/// fits macOS's limit, so a daemon never starts with a socket no client could reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonPaths {
    state_dir: PathBuf,
    log_dir: PathBuf,
    socket: PathBuf,
}

impl DaemonPaths {
    /// The standard places for `channel`'s daemon, in the current user's home:
    /// `~/Library/Application Support/shoji/<channel>/` for state and
    /// `~/Library/Logs/shoji/<channel>/` for logs.
    ///
    /// # Errors
    ///
    /// Returns [`PathsError::NoHomeDirectory`] if the user has no home directory, or
    /// [`PathsError::SocketPathTooLong`] if the home directory's path is so long that the
    /// socket's exceeds macOS's limit.
    pub fn for_channel(channel: Channel) -> Result<Self, PathsError> {
        let home = std::env::home_dir().ok_or(PathsError::NoHomeDirectory)?;
        let library = home.join("Library");
        Self::new(
            library
                .join("Application Support/shoji")
                .join(channel.as_str()),
            library.join("Logs/shoji").join(channel.as_str()),
        )
    }

    /// Places rooted wherever the caller says, such as a test's temporary directory.
    ///
    /// # Errors
    ///
    /// Returns [`PathsError::SocketPathTooLong`] if the socket inside `state_dir` would
    /// exceed macOS's limit.
    pub fn new(state_dir: PathBuf, log_dir: PathBuf) -> Result<Self, PathsError> {
        let socket = state_dir.join(SOCKET_NAME);
        let len = socket.as_os_str().as_bytes().len();
        if len > MAX_SOCKET_PATH {
            return Err(PathsError::SocketPathTooLong {
                path: socket,
                len,
                max: MAX_SOCKET_PATH,
            });
        }
        Ok(Self {
            state_dir,
            log_dir,
            socket,
        })
    }

    /// The directory, private to the user, that holds the lock file and the socket.
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// The directory the daemon's log files go in.
    #[must_use]
    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    /// Where the daemon's socket lives, for clients to connect to. Always within macOS's
    /// length limit.
    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

/// Why a daemon's paths can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PathsError {
    /// Neither `$HOME` nor the user database names a home directory.
    #[error("the current user has no home directory")]
    NoHomeDirectory,

    /// The socket's path is longer than macOS lets a socket path be.
    #[error("socket path {path:?} is {len} bytes long; macOS allows at most {max}")]
    SocketPathTooLong {
        /// The path that is too long.
        path: PathBuf,
        /// Its length in bytes.
        len: usize,
        /// The longest a socket path can be.
        max: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_names_round_trip() {
        for channel in [Channel::Dev, Channel::Release] {
            assert_eq!(channel.as_str().parse(), Ok(channel));
        }
        assert!("beta".parse::<Channel>().is_err());
    }

    #[test]
    fn channels_never_share_a_directory() {
        let dev = DaemonPaths::for_channel(Channel::Dev).expect("tests run with a home");
        let release = DaemonPaths::for_channel(Channel::Release).expect("tests run with a home");
        assert_ne!(dev.state_dir(), release.state_dir());
        assert_ne!(dev.log_dir(), release.log_dir());
        assert_ne!(dev.socket(), release.socket());
    }

    #[test]
    fn socket_path_at_the_limit_is_accepted() {
        // The directory's name and its two slashes leave room for the socket's name.
        let state_dir = PathBuf::from(format!(
            "/{}",
            "s".repeat(MAX_SOCKET_PATH - SOCKET_NAME.len() - 2)
        ));
        let paths = DaemonPaths::new(state_dir, PathBuf::from("/logs")).expect("fits");
        assert_eq!(paths.socket().as_os_str().len(), MAX_SOCKET_PATH);
    }

    #[test]
    fn socket_path_over_the_limit_is_refused() {
        let state_dir = PathBuf::from(format!(
            "/{}",
            "s".repeat(MAX_SOCKET_PATH - SOCKET_NAME.len() - 1)
        ));
        let error = DaemonPaths::new(state_dir, PathBuf::from("/logs")).expect_err("too long");
        assert!(matches!(
            error,
            PathsError::SocketPathTooLong { len, .. } if len == MAX_SOCKET_PATH + 1
        ));
    }
}
