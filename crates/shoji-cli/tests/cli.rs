//! The `shoji` binary against a real daemon.
//!
//! Each test gets a home directory of its own, so the CLI starts a daemon of its own
//! there, as it would for a user with none running. The daemon is the `shojid` beside
//! the `shoji` under test, so the workspace's binaries must be built, as
//! `cargo xtask test` does.

use std::fs::{self, File, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};
use serde_json::Value;
use tempfile::TempDir;

const SHOJI: &str = env!("CARGO_BIN_EXE_shoji");

/// The `PATH` the CLI runs with, which new sessions should get.
const TEST_PATH: &str = "/usr/bin:/bin:/shoji-test/bin";

/// How long a condition the tests wait for may take.
const WAIT: Duration = Duration::from_secs(10);

/// A home directory with, once a command has run, a daemon of its own. Dropping it
/// stops the daemon.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        assert!(
            Path::new(SHOJI).with_file_name("shojid").exists(),
            "shojid isn't built beside shoji; run the tests with `cargo xtask test`"
        );
        // Under /tmp: the socket's path must fit macOS's 103-byte limit.
        let dir = tempfile::Builder::new()
            .prefix("shoji")
            .tempdir_in("/tmp")
            .expect("a temporary home");
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn state_dir(&self) -> PathBuf {
        self.path().join("Library/Application Support/shoji/dev")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(SHOJI);
        command
            .args(args)
            .current_dir(self.path())
            .env_clear()
            .env("HOME", self.path())
            .env("PATH", TEST_PATH);
        command
    }

    /// Runs `shoji` with `args`.
    fn run(&self, args: &[&str]) -> Output {
        self.command(args)
            .stdin(Stdio::null())
            .output()
            .expect("runs shoji")
    }

    /// Runs `shoji` with `args` and `input` on standard input.
    fn run_with_input(&self, args: &[&str], input: &str) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("runs shoji");
        child
            .stdin
            .take()
            .expect("piped")
            .write_all(input.as_bytes())
            .expect("writes the input");
        child.wait_with_output().expect("shoji finishes")
    }

    /// Runs `shoji` with `args`, expects it to succeed, and returns its standard output.
    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "shoji {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("UTF-8 output")
    }

    /// Runs `shoji --json` with `args`, expects it to succeed, and returns its result.
    fn json(&self, args: &[&str]) -> Value {
        let output = self.ok(&[&["--json"], args].concat());
        serde_json::from_str(&output).expect("JSON output")
    }

    /// Waits until `pane`'s text contains `expected`, and returns the text.
    ///
    /// Output arrives in chunks, so text after `expected`, even the rest of its line,
    /// may not have arrived yet. To read all of a program's output, end it with a
    /// marker that has no newline after it, such as `printf end`, and wait for that.
    fn wait_for_text(&self, pane: &str, expected: &str) -> String {
        let mut text = String::new();
        wait_until(&format!("pane {pane} to show {expected:?}"), || {
            text = self.ok(&["capture", pane]);
            text.contains(expected)
        });
        text
    }

    /// The running daemon's process id, if one runs.
    fn daemon(&self) -> Option<Pid> {
        let path = self.state_dir().join("shojid.lock");
        let lock = File::open(&path).ok()?;
        match lock.try_lock_shared() {
            // Nobody holds the lock, so whatever pid it holds is stale.
            Ok(()) => None,
            Err(TryLockError::WouldBlock) => {
                let pid = fs::read_to_string(&path).expect("reads the lock file");
                Pid::from_raw(pid.trim().parse().expect("the lock holds a pid"))
            }
            Err(TryLockError::Error(error)) => panic!("can't check the lock: {error}"),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Some(pid) = self.daemon() {
            let _ = rustix::process::kill_process(pid, Signal::TERM);
            wait_until("the daemon to stop", || {
                rustix::process::test_kill_process(pid).is_err()
            });
        }
    }
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_command_starts_the_daemon_when_none_is_running() {
    let home = Home::new();
    assert!(home.daemon().is_none());
    assert_eq!(home.ok(&["ls"]), "", "a new daemon has no sessions");
    assert!(home.daemon().is_some());
}

#[test]
fn clients_racing_to_start_a_daemon_all_reach_the_same_one() {
    let home = Home::new();
    let clients: Vec<_> = (0..6)
        .map(|_| {
            home.command(&["new-session", "--", "/bin/cat"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("runs shoji")
        })
        .collect();
    for client in clients {
        let output = client.wait_with_output().expect("shoji finishes");
        assert!(output.status.success(), "{}", stderr(&output));
    }
    let sessions = home.json(&["ls"]);
    assert_eq!(sessions["sessions"].as_array().map(Vec::len), Some(6));
}

#[test]
fn a_session_starts_here_with_this_path() {
    let home = Home::new();
    home.ok(&[
        "new-session",
        "-e",
        "GREETING=hello there",
        "--",
        "/bin/sh",
        "-c",
        r#"pwd; echo "path=$PATH"; echo "greeting=$GREETING"; printf end; exec cat"#,
    ]);
    let text = home.wait_for_text("1", "end");
    let here = fs::canonicalize(home.path()).expect("the home exists");
    assert!(text.contains(&format!("{}\n", here.display())), "{text}");
    assert!(text.contains(&format!("path={TEST_PATH}\n")), "{text}");
    assert!(text.contains("greeting=hello there\n"), "{text}");
}

#[test]
fn sent_text_and_pastes_reach_the_program() {
    let home = Home::new();
    home.ok(&["new-session", "--", "/bin/cat"]);
    home.ok(&["send", "1", "typed", "--key", "Enter"]);
    home.ok(&["send", "1", "--paste", "pasted\r"]);
    let output = home.run_with_input(&["send", "1"], "piped\r");
    assert!(output.status.success(), "{}", stderr(&output));
    // The terminal echoes each line, then cat prints it.
    home.wait_for_text("1", "typed\ntyped\npasted\npasted\npiped\npiped");
}

#[test]
fn keys_reach_the_program() {
    let home = Home::new();
    home.ok(&["new-session", "--", "/bin/cat"]);
    home.ok(&["send", "1", "--key", "ctrl+KeyC"]);
    wait_until("cat to end", || {
        home.json(&["ls"])["sessions"][0]["panes"][0]["exitStatus"]["signal"] == 2
    });
}

#[test]
fn capture_reaches_into_the_scrollback_on_request() {
    let home = Home::new();
    home.ok(&[
        "new-session",
        "--size",
        "40x5",
        "--",
        "/bin/sh",
        "-c",
        "seq 1 20; printf end; exec cat",
    ]);
    let screen = home.wait_for_text("1", "end");
    assert!(!screen.contains("\n1\n"), "only the screen: {screen}");
    let everything = home.ok(&["capture", "1", "--scrollback", "all"]);
    assert!(everything.starts_with("1\n2\n3\n"), "{everything}");
    let some = home.ok(&["capture", "1", "--scrollback", "2"]);
    assert_eq!(some.lines().count(), screen.lines().count() + 2, "{some}");
}

#[test]
fn panes_are_resized_and_killed() {
    let home = Home::new();
    home.ok(&["new-session", "--", "/bin/cat"]);
    home.ok(&["resize-pane", "1", "100x30"]);
    let sessions = home.json(&["ls"]);
    assert_eq!(
        sessions["sessions"][0]["panes"][0]["size"],
        serde_json::json!({"rows": 30, "columns": 100})
    );
    home.ok(&["kill-pane", "1"]);
    assert_eq!(home.ok(&["ls"]), "", "a session ends with its last pane");
    home.ok(&["new-session", "--", "/bin/cat"]);
    home.ok(&["kill-session", "2"]);
    assert_eq!(home.ok(&["ls"]), "");
}

#[test]
fn a_failure_says_why_on_standard_error() {
    let home = Home::new();
    let output = home.run(&["capture", "99"]);
    assert!(!output.status.success());
    assert_eq!(output.stdout, b"");
    assert_eq!(stderr(&output), "shoji: pane 99 not found\n");

    let output = home.run(&["--json", "kill-session", "7"]);
    assert!(!output.status.success());
    assert_eq!(output.stdout, b"");
    let error: Value = serde_json::from_slice(&output.stderr).expect("a JSON error");
    assert_eq!(error["code"], "ERROR_CODE_SESSION_NOT_FOUND");
}

#[test]
fn a_daemon_that_cant_start_is_reported_with_its_reason() {
    let home = Home::new();
    // A file where the daemon's log directory should go.
    let logs = home.path().join("Library/Logs");
    fs::create_dir_all(&logs).expect("creates Library/Logs");
    fs::write(logs.join("shoji"), "").expect("blocks the log directory");
    let started = Instant::now();
    let output = home.run(&["ls"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.starts_with("shoji: the daemon didn't start ("),
        "{message}"
    );
    assert!(message.contains("its logs are in"), "{message}");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "reported promptly"
    );
}

#[test]
fn json_results_are_the_protocol_messages() {
    let home = Home::new();
    let created = home.ok(&["--json", "new-session", "-n", "work", "--", "/bin/cat"]);
    insta::assert_snapshot!("new_session_json", created);
    insta::assert_snapshot!("ls_json", home.ok(&["--json", "ls"]));
    insta::assert_snapshot!("send_json", home.ok(&["--json", "send", "1", "x"]));
}

#[test]
fn debug_stats_count_every_pane_and_the_client_asking() {
    let home = Home::new();
    home.ok(&["new-session", "--", "/bin/cat"]);
    home.ok(&["send", "1", "hi"]);
    let json = home.ok(&["--json", "debug", "stats"]);
    let stats: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(stats["panes"][0]["paneId"], "1", "{json}");
    assert_eq!(stats["panes"][0]["inputBytes"], "2", "{json}");
    assert_eq!(stats["clients"][0]["clientName"], "shoji-cli", "{json}");
    let table = home.ok(&["debug", "stats"]);
    assert!(
        table.starts_with("PANE ") && table.contains("\nCLIENT "),
        "{table}"
    );
}

#[test]
fn help_describes_every_command() {
    let home = Home::new();
    insta::assert_snapshot!("help", home.ok(&["--help"]));
    for command in [
        "ls",
        "new-session",
        "kill-session",
        "kill-pane",
        "resize-pane",
        "send",
        "capture",
        "debug",
        "debug stats",
    ] {
        let mut args: Vec<&str> = command.split(' ').collect();
        args.push("--help");
        insta::assert_snapshot!(
            format!("help_{}", command.replace(' ', "_")),
            home.ok(&args)
        );
    }
    assert!(home.daemon().is_none(), "help needs no daemon");
}
