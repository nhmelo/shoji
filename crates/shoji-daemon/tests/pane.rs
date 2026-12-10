//! Panes running real programs on real PTYs.
//!
//! Every program is `/bin/sh -c '…'` or a system tool, with an environment of only
//! `PATH`. Tests wait on conditions (a screen change, a status change, end of file),
//! each with a timeout so a broken pane fails the test instead of hanging it.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use shoji_daemon::{
    ExitStatus, Pane, PaneId, PaneSpec, PaneStatus, ScreenUpdate, ScreenVersion, SpawnError,
    mark_inherited_fds_cloexec,
};
use shoji_vt::{GridSize, KeyAction, KeyEvent, Modifiers, ScrollbackLimit};
use tokio::time::timeout;

/// How long any one condition may take before the test fails.
const TIMEOUT: Duration = Duration::from_secs(10);

fn size(rows: u16, cols: u16) -> GridSize {
    GridSize::new(rows, cols).expect("tests use nonzero sizes")
}

fn spec(program: &str, args: &[&str]) -> PaneSpec {
    PaneSpec {
        program: program.into(),
        arg0: None,
        args: args.iter().map(OsString::from).collect(),
        cwd: "/".into(),
        env: vec![("PATH".into(), "/bin:/usr/bin".into())],
    }
}

/// Starts `/bin/sh -c script`, with `args` as `$0`, `$1`… in a 24×80 pane.
fn shell(id: u64, script: &str, args: &[&str]) -> Pane {
    let mut all = vec!["-c", script];
    all.extend(args);
    spawn(id, &spec("/bin/sh", &all))
}

fn spawn(id: u64, spec: &PaneSpec) -> Pane {
    Pane::spawn(PaneId(id), spec, size(24, 80), ScrollbackLimit::lines(1000))
        .expect("the pane starts")
}

/// A client's copy of a pane's screen, kept current the way a client would: by asking
/// for what changed since its last update.
struct Mirror {
    version: ScreenVersion,
    rows: Vec<String>,
    last: Option<ScreenUpdate>,
}

impl Mirror {
    fn new() -> Self {
        Self {
            version: ScreenVersion::default(),
            rows: Vec::new(),
            last: None,
        }
    }

    async fn refresh(&mut self, pane: &Pane) -> &ScreenUpdate {
        let update = pane
            .screen_update(self.version)
            .await
            .expect("the pane has a screen");
        self.rows
            .resize(usize::from(update.size.rows()), String::new());
        for (index, row) in &update.rows {
            row.text().clone_into(&mut self.rows[usize::from(*index)]);
        }
        self.version = update.version;
        self.last.insert(update)
    }

    fn contains(&self, text: &str) -> bool {
        self.rows.iter().any(|row| row.contains(text))
    }

    /// Refreshes until `done` holds, waiting for the pane's notifications in between.
    async fn wait_until(&mut self, pane: &Pane, done: impl Fn(&Self) -> bool) {
        let mut changes = pane.subscribe();
        let wait = async {
            loop {
                changes.borrow_and_update();
                self.refresh(pane).await;
                if done(self) {
                    return;
                }
                changes.changed().await.expect("the pane is still there");
            }
        };
        timeout(TIMEOUT, wait)
            .await
            .unwrap_or_else(|_| panic!("the screen never got there; it shows {:#?}", self.rows));
    }

    async fn wait_for_text(&mut self, pane: &Pane, text: &str) {
        self.wait_until(pane, |mirror| mirror.contains(text)).await;
    }
}

async fn wait_for_status(pane: &Pane, wanted: impl Fn(PaneStatus) -> bool) -> PaneStatus {
    let mut status = pane.subscribe();
    let found = status.wait_for(|&status| wanted(status));
    *timeout(TIMEOUT, found)
        .await
        .expect("the status arrives in time")
        .expect("the pane is still there")
}

async fn wait_for_exit(pane: &Pane) -> ExitStatus {
    match wait_for_status(pane, |status| matches!(status, PaneStatus::Exited(_))).await {
        PaneStatus::Exited(status) => status,
        other => unreachable!("waited for an exit, got {other:?}"),
    }
}

fn enter() -> KeyEvent {
    KeyEvent {
        key: "Enter".parse().expect("Enter is a key code"),
        action: KeyAction::Press,
        modifiers: Modifiers::NONE,
        consumed_modifiers: Modifiers::NONE,
        text: String::new(),
        unshifted: None,
        composing: false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_reaches_the_terminal() {
    let pane = shell(1, "printf 'hello from the pane'; sleep 1000", &[]);
    Mirror::new()
        .wait_for_text(&pane, "hello from the pane")
        .await;
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typed_bytes_and_keys_reach_the_program() {
    let pane = shell(1, "read line; echo \"got:$line\"; sleep 1000", &[]);
    pane.write(b"hello".to_vec()).await.expect("takes input");
    pane.send_key(enter()).await.expect("takes a key");
    Mirror::new().wait_for_text(&pane, "got:hello").await;
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resize_reaches_the_program_and_the_terminal() {
    let pane = shell(1, "read line; stty size; sleep 1000", &[]);
    pane.resize(size(30, 100)).await.expect("resizes");
    pane.write(b"\r".to_vec()).await.expect("takes input");
    let mut mirror = Mirror::new();
    mirror.wait_for_text(&pane, "30 100").await;
    let update = mirror.refresh(&pane).await;
    assert_eq!(update.size, size(30, 100));
    assert_eq!(mirror.rows.len(), 30);
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exit_code_is_kept_until_the_pane_closes() {
    let pane = shell(1, "exit 3", &[]);
    assert_eq!(wait_for_exit(&pane).await, ExitStatus::Code(3));
    // The pane, its screen and its status outlive the program.
    pane.screen_update(ScreenVersion::default())
        .await
        .expect("the screen is still there");
    assert_eq!(pane.status(), PaneStatus::Exited(ExitStatus::Code(3)));
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exit_by_signal_is_reported() {
    let pane = shell(1, "kill -TERM $$", &[]);
    assert_eq!(wait_for_exit(&pane).await, ExitStatus::Signal(15));
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_output_is_on_screen_by_the_time_the_exit_is() {
    let pane = shell(1, "printf 'last words'; exit 0", &[]);
    wait_for_exit(&pane).await;
    let mut mirror = Mirror::new();
    mirror.refresh(&pane).await;
    assert!(mirror.contains("last words"), "screen: {:#?}", mirror.rows);
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn program_sees_only_its_environment_and_the_pane_id() {
    let script = "echo \"pane=$SHOJI_PANE term=$TERM colors=$COLORTERM home=${HOME-unset} path=$PATH\"; sleep 1000";
    let pane = shell(7, script, &[]);
    Mirror::new()
        .wait_for_text(
            &pane,
            "pane=7 term=xterm-256color colors=truecolor home=unset path=/bin:/usr/bin",
        )
        .await;
    pane.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn program_inherits_no_other_descriptors() {
    // As shojid does at startup: the test harness may have left descriptors open.
    mark_inherited_fds_cloexec().expect("lists descriptors");
    let temp = tempfile::tempdir().expect("a temporary directory");
    let _open_file = std::fs::File::create(temp.path().join("open")).expect("opens a file");
    let neighbour = shell(1, "sleep 1000", &[]);
    // Inside the command substitution, `ls` has the PTY as 0 and 2, the substitution's
    // pipe as 1, and its own listing of /dev/fd as 3. Anything more leaked.
    let pane = shell(
        2,
        "echo \"fds: $(ls /dev/fd)\" | tr '\\n' ' '; sleep 1000",
        &[],
    );
    let mut mirror = Mirror::new();
    mirror.wait_for_text(&pane, "fds:").await;
    assert!(
        mirror.contains("fds: 0 1 2 3 "),
        "screen: {:#?}",
        mirror.rows
    );
    pane.close().await;
    neighbour.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawning_a_missing_program_fails() {
    let error = Pane::spawn(
        PaneId(1),
        &spec("/nonexistent/program", &[]),
        size(24, 80),
        ScrollbackLimit::lines(100),
    )
    .expect_err("there is no such program");
    assert!(matches!(error, SpawnError::Process { .. }), "{error:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_in_the_foreground_is_reported_by_name() {
    // With job control on (`set -m`), the shell gives each job its own process group
    // and the terminal's foreground, as an interactive shell does.
    let pane = shell(1, "set -m; echo ready; read line; sleep 1000", &[]);
    Mirror::new().wait_for_text(&pane, "ready").await;
    let summary = pane.summary().await.expect("the pane runs");
    assert_eq!(
        summary.foreground_job, None,
        "the shell itself is in the foreground"
    );

    pane.write(b"\r".to_vec()).await.expect("takes input");
    timeout(TIMEOUT, async {
        loop {
            let summary = pane.summary().await.expect("the pane runs");
            if summary.foreground_job.as_deref() == Some("sleep") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("sleep is reported in the foreground");
    pane.close().await;
}

/// Starts a pane whose shell and two background processes all hold `fifo` open for
/// writing, with `prelude` run first, and returns once they're running.
async fn pane_with_a_process_group(prelude: &str, fifo: &Path) -> Pane {
    let script = format!("{prelude} exec 3>\"$0\"; sleep 1000 & sleep 1000 & echo ready; wait");
    let fifo = fifo.to_str().expect("temporary paths are UTF-8");
    let pane = shell(1, &script, &[fifo]);
    Mirror::new().wait_for_text(&pane, "ready").await;
    pane
}

/// Makes a FIFO at `path` and opens its reading end, without waiting for a writer.
fn fifo(path: &Path) -> File {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(path)
        .status()
        .expect("runs mkfifo");
    assert!(made.success());
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .expect("opens the FIFO")
}

/// Waits until every process that opened `fifo` for writing is gone: reading it then
/// reaches end of file. Call it only once a writer has opened it.
///
/// The read blocks on a thread of its own, since kqueue doesn't report a FIFO's end of
/// file on macOS.
async fn wait_until_writers_are_gone(mut fifo: File) {
    rustix::fs::fcntl_setfl(&fifo, rustix::fs::OFlags::empty()).expect("makes reads block");
    let (done, finished) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = done.send(fifo.read_to_end(&mut Vec::new()));
    });
    timeout(TIMEOUT, finished)
        .await
        .expect("every process in the group is gone")
        .expect("the reading thread reports back")
        .expect("reads the FIFO");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_ends_the_whole_process_group() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let path = temp.path().join("fifo");
    let reader = fifo(&path);
    let pane = pane_with_a_process_group("", &path).await;
    pane.close().await;
    wait_until_writers_are_gone(reader).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_kills_a_group_that_ignores_hangups() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let path = temp.path().join("fifo");
    let reader = fifo(&path);
    // Ignored signals stay ignored in the background processes too.
    let pane = pane_with_a_process_group("trap '' HUP;", &path).await;
    pane.close().await;
    wait_until_writers_are_gone(reader).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_counts_what_it_moves_and_dates_the_output_it_shows() {
    let pane = shell(
        1,
        "printf ready; read line; printf '%s' \"got:$line\"; sleep 1000",
        &[],
    );
    let mut screen = Mirror::new();
    screen.wait_for_text(&pane, "ready").await;
    let first = Mirror::new().refresh(&pane).await.output_read_at;
    assert_eq!(
        first, None,
        "a first update shows everything, so it's not dated"
    );

    let typed = Instant::now();
    pane.write(b"hi\r".to_vec()).await.expect("takes input");
    screen.wait_for_text(&pane, "got:hi").await;
    let shown = screen
        .last
        .as_ref()
        .and_then(|update| update.output_read_at);
    assert!(
        shown.is_some_and(|read_at| read_at >= typed),
        "the update showing the answer dates it: {shown:?}"
    );

    let stats = pane.stats();
    assert_eq!(stats.input_bytes, 3, "{stats:?}");
    assert!(
        stats.output_bytes >= "readygot:hi".len() as u64,
        "{stats:?}"
    );
    assert_eq!(stats.input_latency.count, 1, "{stats:?}");
    assert!(stats.input_latency.max < TIMEOUT, "{stats:?}");
    pane.close().await;
}

/// Types `count` characters into `pane`, whose terminal echoes them, and returns how
/// long each took to show up on its screen, as a client sees it.
async fn echo_latencies(pane: &Pane, count: usize) -> Vec<Duration> {
    let mut mirror = Mirror::new();
    let mut changes = pane.subscribe();
    mirror.refresh(pane).await;
    let echoed =
        |mirror: &Mirror| -> usize { mirror.rows.iter().map(|row| row.matches('x').count()).sum() };
    let before = echoed(&mirror);
    let mut latencies = Vec::with_capacity(count);
    for typed in 1..=count {
        let start = Instant::now();
        changes.borrow_and_update();
        pane.write(b"x".to_vec()).await.expect("takes input");
        let shown = async {
            loop {
                mirror.refresh(pane).await;
                if echoed(&mirror) == before + typed {
                    return;
                }
                changes.changed().await.expect("the pane is still there");
            }
        };
        timeout(TIMEOUT, shown)
            .await
            .unwrap_or_else(|_| panic!("key {typed} never showed up: {:#?}", mirror.rows));
        latencies.push(start.elapsed());
    }
    latencies
}

fn percentile(latencies: &[Duration], percent: usize) -> Duration {
    let mut sorted = latencies.to_vec();
    sorted.sort();
    sorted[(sorted.len() - 1) * percent / 100]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flooding_pane_does_not_slow_input_to_another() {
    const KEYS: usize = 200;
    let probe = spawn(1, &spec("/bin/cat", &[]));
    let quiet = echo_latencies(&probe, KEYS).await;

    let flood = spawn(2, &spec("/usr/bin/yes", &[]));
    let mut flood_screen = Mirror::new();
    flood_screen.wait_for_text(&flood, "y").await;
    // A client watching the flooding pane, as the app would be.
    let flood_updates = Cell::new(0_u32);
    let viewer = async {
        let mut changes = flood.subscribe();
        loop {
            changes.borrow_and_update();
            flood_screen.refresh(&flood).await;
            flood_updates.set(flood_updates.get() + 1);
            if changes.changed().await.is_err() {
                return;
            }
        }
    };
    let flooded = tokio::select! {
        latencies = echo_latencies(&probe, KEYS) => latencies,
        () = viewer => unreachable!("the flooding pane stopped"),
    };

    let (quiet_p50, quiet_p99) = (percentile(&quiet, 50), percentile(&quiet, 99));
    let (flooded_p50, flooded_p99) = (percentile(&flooded, 50), percentile(&flooded, 99));
    #[expect(clippy::print_stderr, reason = "reports the measurement")]
    {
        eprintln!("echo latency, quiet:   p50 {quiet_p50:?}, p99 {quiet_p99:?}");
        eprintln!("echo latency, flooded: p50 {flooded_p50:?}, p99 {flooded_p99:?}");
        eprintln!(
            "updates of the flooding pane meanwhile: {}",
            flood_updates.get()
        );
    }
    assert!(flood_updates.get() > 1, "the flooding pane kept changing");
    // Far above what a healthy pane takes, far below what a pane queued behind the
    // flood would: tests run in parallel, in debug builds, so the bound is generous.
    assert!(
        flooded_p99 < Duration::from_millis(50),
        "flooded p99 {flooded_p99:?} (quiet p99 {quiet_p99:?})"
    );
    flood.close().await;
    probe.close().await;
}
