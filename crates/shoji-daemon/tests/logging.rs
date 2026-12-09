//! The daemon's log file. In a file of its own because it sets the process's global
//! `tracing` subscriber.

use std::fs;
use std::os::unix::fs::MetadataExt;

use shoji_daemon::{LogError, init_logging};
use shoji_protocol::DaemonPaths;
use tracing::level_filters::LevelFilter;

#[test]
fn events_at_the_level_and_above_go_to_a_private_log_file() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let paths = DaemonPaths::new(temp.path().join("state"), temp.path().join("logs"))
        .expect("temporary paths are short");
    let guard = init_logging(&paths, LevelFilter::INFO).expect("sets up logging");
    tracing::info!(pane = 3, "pane started");
    tracing::debug!("too detailed to keep");
    let second = init_logging(&paths, LevelFilter::INFO).expect_err("only one subscriber");
    assert!(matches!(second, LogError::AlreadySet), "{second:?}");
    drop(guard);

    let log_dir = fs::metadata(paths.log_dir()).expect("the log directory exists");
    assert_eq!(log_dir.mode() & 0o777, 0o700);
    let log_file = paths.log_dir().join("shojid.log");
    assert_eq!(
        fs::metadata(&log_file).expect("exists").mode() & 0o777,
        0o600
    );
    let log = fs::read_to_string(&log_file).expect("reads the log");
    assert!(
        log.contains("pane started") && log.contains("pane=3"),
        "log: {log}"
    );
    assert!(!log.contains("too detailed"), "log: {log}");
}
