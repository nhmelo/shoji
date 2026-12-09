//! One daemon per user and channel.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use shoji_protocol::DaemonPaths;

use crate::private_dir::create_private_dir;

/// Proof that this process is the only daemon for its user and channel.
///
/// The lock is an exclusive `flock` on `shojid.lock` in the state directory, so the
/// kernel releases it when the daemon exits, however it exits: a crashed daemon never
/// leaves a stale lock behind. The file holds the owner's process id, to help whoever
/// is investigating. Dropping the value releases the lock.
#[derive(Debug)]
pub struct DaemonLock {
    /// Holds the lock while open.
    _file: File,
}

impl DaemonLock {
    /// Creates the state directory if needed (private to the user, mode `0700`) and
    /// takes the lock in it.
    ///
    /// This does blocking file I/O: call it before starting the async runtime.
    ///
    /// # Errors
    ///
    /// Returns [`LockError::AlreadyRunning`] if another process holds the lock, or
    /// another [`LockError`] if the state directory or lock file can't be set up.
    pub fn acquire(paths: &DaemonPaths) -> Result<Self, LockError> {
        create_private_dir(paths.state_dir()).map_err(|source| LockError::StateDir {
            path: paths.state_dir().to_owned(),
            source,
        })?;
        let path = paths.state_dir().join("shojid.lock");
        let lock_error = |source| LockError::LockFile {
            path: path.clone(),
            source,
        };
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(lock_error)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(LockError::AlreadyRunning { path }),
            Err(TryLockError::Error(source)) => return Err(lock_error(source)),
        }
        // Only the lock's owner writes, so the pid is never a mix of two daemons'.
        file.set_len(0).map_err(lock_error)?;
        writeln!(file, "{}", std::process::id()).map_err(lock_error)?;
        Ok(Self { _file: file })
    }
}

/// Why a daemon couldn't take its lock.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LockError {
    /// Another daemon for the same user and channel holds the lock. Its process id is
    /// in the lock file.
    #[error("another shojid is already running (it holds {path:?})")]
    AlreadyRunning {
        /// The lock file.
        path: PathBuf,
    },

    /// The state directory couldn't be created, or isn't private to the user.
    #[error("can't use the state directory {path:?}")]
    StateDir {
        /// The state directory.
        path: PathBuf,
        /// What went wrong.
        #[source]
        source: io::Error,
    },

    /// The lock file couldn't be opened, locked or written.
    #[error("can't use the lock file {path:?}")]
    LockFile {
        /// The lock file.
        path: PathBuf,
        /// What went wrong.
        #[source]
        source: io::Error,
    },
}
