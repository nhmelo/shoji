//! The `shojid` binary.

use std::path::Path;
use std::process::Command;

use shoji_daemon::DaemonLock;
use shoji_protocol::DaemonPaths;

fn paths(root: &Path) -> DaemonPaths {
    DaemonPaths::new(root.join("state"), root.join("logs")).expect("temporary paths are short")
}

#[test]
fn shojid_refuses_to_start_beside_another_daemon() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let paths = paths(temp.path());
    let _running = DaemonLock::acquire(&paths).expect("takes the lock");
    let output = Command::new(env!("CARGO_BIN_EXE_shojid"))
        .arg("--state-dir")
        .arg(paths.state_dir())
        .arg("--log-dir")
        .arg(paths.log_dir())
        .output()
        .expect("runs shojid");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("already running"), "stderr: {stderr}");
    assert!(
        !paths.log_dir().exists(),
        "a daemon that doesn't run doesn't log"
    );
}
