//! One daemon per user and channel, in a private state directory.
//!
//! These tests take locks inside one process, so nothing here may start a child: a child
//! shares the parent's lock until it calls `exec`, which would make a released lock look
//! held for a moment. Starting `shojid` itself is tested in `shojid.rs`.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use shoji_daemon::{DaemonLock, LockError};
use shoji_protocol::DaemonPaths;

fn paths(root: &Path) -> DaemonPaths {
    DaemonPaths::new(root.join("state"), root.join("logs")).expect("temporary paths are short")
}

#[test]
fn second_lock_for_the_same_paths_is_refused_until_the_first_is_released() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let paths = paths(temp.path());
    let first = DaemonLock::acquire(&paths).expect("the first daemon gets the lock");
    let second = DaemonLock::acquire(&paths).expect_err("a second daemon must not run");
    assert!(
        matches!(second, LockError::AlreadyRunning { .. }),
        "{second:?}"
    );
    drop(first);
    DaemonLock::acquire(&paths).expect("the lock is free once released");
}

#[test]
fn locks_for_different_paths_are_independent() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let _dev = DaemonLock::acquire(&paths(&temp.path().join("dev"))).expect("locks dev");
    let _release =
        DaemonLock::acquire(&paths(&temp.path().join("release"))).expect("locks release");
}

#[test]
fn state_directory_is_private_and_the_lock_names_its_owner() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let paths = paths(temp.path());
    let _lock = DaemonLock::acquire(&paths).expect("takes the lock");
    let state = fs::metadata(paths.state_dir()).expect("the state directory exists");
    assert_eq!(state.mode() & 0o777, 0o700);
    let lock_file = paths.state_dir().join("shojid.lock");
    assert_eq!(
        fs::metadata(&lock_file).expect("exists").mode() & 0o777,
        0o600
    );
    let pid = fs::read_to_string(&lock_file).expect("reads the lock file");
    assert_eq!(pid.trim(), std::process::id().to_string());
}
