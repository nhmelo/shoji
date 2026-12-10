//! Panes: one program on a PTY, and its terminal state.
//!
//! Each pane runs as one task that owns the PTY, the [`Terminal`] and the process. It
//! reads output in chunks and feeds it to the terminal, writes the terminal's replies
//! back, and takes input and requests from [`Pane`], its handle. The task always handles
//! requests and input before reading more output, so a pane flooding output delays
//! neither its own input nor, being a task of its own, any other pane.
//!
//! The screen isn't read on every chunk. A client asks for the rows that changed since
//! the version it last saw, and gets their current contents, however much output came in
//! between: updates coalesce, and nothing queues up for a slow client.
//!
//! A pane counts the bytes it moves and how long input takes to reach the program
//! ([`Pane::stats`]), and each screen update says when the oldest output it shows was
//! read, so a client can time output's way through the daemon.
//!
//! A pane's task is supervised: if it fails or panics, the failure is logged, the pane is
//! marked failed, its process group is killed, and nothing else is affected.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use shoji_vt::{
    Cursor, GridSize, History, KeyEvent, Row, Rows, ScrollbackLimit, Terminal, VtError,
};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tracing::{Instrument, debug, error, info, info_span, warn};

use crate::pty::{self, ExitStatus, Process, Pty};
use crate::stats::{Latencies, LatencySummary};

/// How much output is read from the PTY at a time.
const READ_CHUNK: usize = 64 * 1024;

/// The most bytes of the terminal's replies that wait to be written to the program. A
/// program that asks more than this and doesn't read the answers loses the rest.
const MAX_PENDING_REPLIES: usize = 64 * 1024;

/// How many input messages can wait for a pane before senders wait in turn.
const INPUT_QUEUE: usize = 64;

/// How many requests can wait for a pane before senders wait in turn.
const REQUEST_QUEUE: usize = 16;

/// How many versions that showed new output remember when it was read. A client
/// further behind is told the oldest of them.
const OUTPUT_MARKS: usize = 64;

/// The terminal type panes run as. libghostty emulates xterm, and every system has this
/// terminfo entry.
const TERM: &str = "xterm-256color";

/// What panes tell programs about colors, as `COLORTERM`: they draw 24-bit color, which
/// `TERM` can't say, so tools that check this use it instead of 256 colors.
const COLORTERM: &str = "truecolor";

/// Identifies a pane within the daemon. Its program sees it as `SHOJI_PANE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

impl std::fmt::Display for PaneId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What to run in a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSpec {
    /// The program: a path, or a name to look up in `env`'s `PATH`.
    pub program: OsString,
    /// The name the program sees as its own (`argv[0]`), or `None` for `program`. A
    /// login shell's starts with `-`, such as `-zsh`.
    pub arg0: Option<OsString>,
    /// The program's arguments, not counting its name.
    pub args: Vec<OsString>,
    /// The working directory to start it in.
    pub cwd: PathBuf,
    /// Its environment. Nothing else is inherited from the daemon: the program sees only
    /// these variables, plus `TERM` (`xterm-256color`, the terminal panes emulate),
    /// `COLORTERM` (`truecolor`) and `SHOJI_PANE` (the pane's id), which take precedence.
    pub env: Vec<(OsString, OsString)>,
}

/// Where a pane's program is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneStatus {
    /// The program is running.
    Running,
    /// The program ended. The pane keeps its screen until it's closed, and processes the
    /// program left behind in its group keep running until then.
    Exited(ExitStatus),
    /// The pane's task stopped on an error or a bug, which was logged. The pane has no
    /// terminal any more and its processes were killed; all that's left is to close it.
    Failed,
}

/// A point in a pane's screen history, for asking what changed since.
///
/// The default is the version before anything was shown, so asking for the changes
/// since it returns the whole screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ScreenVersion(u64);

/// What changed on a pane's screen since a client's last update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenUpdate {
    /// The version this update brings the client to. Pass it to the next
    /// [`Pane::screen_update`].
    pub version: ScreenVersion,
    /// The screen's size now.
    pub size: GridSize,
    /// The cursor now.
    pub cursor: Cursor,
    /// Where the screen sits in the pane's history now.
    pub history: History,
    /// Each row that changed since the client's version, with its index and current
    /// contents, top to bottom. After the size changes, every row is listed.
    pub rows: Vec<(u16, Row)>,
    /// The title the program set, if it changed since the client's version.
    pub title: Option<String>,
    /// When the oldest output this update shows was read from the program, or `None`
    /// if it shows none, or is the first update (from the default version), which
    /// shows everything.
    ///
    /// For a client more than a few dozen updates behind, this is the oldest time the
    /// pane remembers, so it understates how far behind the client is.
    pub output_read_at: Option<Instant>,
}

/// Why a pane couldn't be started.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SpawnError {
    /// The terminal couldn't be created.
    #[error("can't create the pane's terminal")]
    Terminal(#[from] VtError),

    /// The PTY couldn't be set up or the program couldn't be started.
    #[error("can't start {program:?}")]
    Process {
        /// The program that was to run.
        program: OsString,
        /// What went wrong.
        #[source]
        source: io::Error,
    },
}

/// What [`Pane::summary`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSummary {
    /// The screen's size.
    pub size: GridSize,
    /// The title the program set, or empty.
    pub title: String,
    /// The name of a job the program started that runs in the foreground, such as `vim`
    /// started from a shell; `None` when the program itself is in the foreground.
    pub foreground_job: Option<String>,
}

/// What a pane has done since it started (see [`Pane::stats`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneStats {
    /// Bytes read from the program and fed to the terminal.
    pub output_bytes: u64,
    /// Bytes written to the program: its input and the terminal's replies.
    pub input_bytes: u64,
    /// From input reaching the pane to its last byte being written to the program.
    pub input_latency: LatencySummary,
}

/// Why a request to a pane failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PaneError {
    /// The pane failed (see [`PaneStatus::Failed`]) and can only be closed.
    #[error("the pane has failed")]
    Failed,

    /// The pane was closed.
    #[error("the pane was closed")]
    Closed,

    /// The terminal couldn't carry out the request.
    #[error("the pane's terminal failed")]
    Terminal(#[from] VtError),

    /// The PTY refused the new size.
    #[error("can't resize the pane's PTY")]
    Resize(#[source] io::Error),

    /// The rows asked for are numbered in a history generation the pane has left.
    #[error("the pane's rows were renumbered (history generation {now})")]
    HistoryChanged {
        /// The pane's generation now.
        now: u64,
    },
}

/// A running pane: the handle to its task.
///
/// Dropping a pane closes it in the background; [`Pane::close`] closes it and waits.
/// Once it's closed, every request fails with [`PaneError::Closed`].
#[derive(Debug)]
pub struct Pane {
    id: PaneId,
    input: mpsc::Sender<(Input, Instant)>,
    requests: mpsc::Sender<Request>,
    counters: Arc<Counters>,
    /// Closed once the pane's task has stopped and its processes are gone.
    status: watch::Receiver<PaneStatus>,
}

impl Pane {
    /// Starts `spec`'s program in a new pane of `size`, keeping up to `scrollback`.
    ///
    /// Must be called from within a multi-threaded tokio runtime, which runs the pane's
    /// task.
    ///
    /// # Errors
    ///
    /// Returns [`SpawnError`] if the terminal or PTY can't be created or the program
    /// can't be started.
    pub fn spawn(
        id: PaneId,
        spec: &PaneSpec,
        size: GridSize,
        scrollback: ScrollbackLimit,
    ) -> Result<Self, SpawnError> {
        let terminal = Terminal::new(size, scrollback)?;
        let mut command = Command::new(&spec.program);
        if let Some(arg0) = &spec.arg0 {
            command.arg0(arg0);
        }
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .env("TERM", TERM)
            .env("COLORTERM", COLORTERM)
            .env("SHOJI_PANE", id.to_string());
        let (pty, process) = pty::spawn(command, size).map_err(|source| SpawnError::Process {
            program: spec.program.clone(),
            source,
        })?;

        let span = info_span!("pane", pane = %id);
        info!(parent: &span, pid = process.id(), %size, "pane started");
        let (input, input_rx) = mpsc::channel(INPUT_QUEUE);
        let (requests, requests_rx) = mpsc::channel(REQUEST_QUEUE);
        let (status_tx, status) = watch::channel(PaneStatus::Running);
        let counters = Arc::new(Counters::default());
        let task = PaneTask {
            terminal,
            pty,
            process,
            status: status_tx.clone(),
            screen: ScreenVersions::default(),
            to_pty: ToPty::default(),
            input_sent: None,
            counters: Arc::clone(&counters),
        };
        let task = tokio::spawn(task.run(input_rx, requests_rx).instrument(span.clone()));
        tokio::spawn(supervise(task, status_tx).instrument(span));
        Ok(Self {
            id,
            input,
            requests,
            counters,
            status,
        })
    }

    /// The pane's id.
    #[must_use]
    pub fn id(&self) -> PaneId {
        self.id
    }

    /// The pane's status now.
    #[must_use]
    pub fn status(&self) -> PaneStatus {
        *self.status.borrow()
    }

    /// A receiver marked changed whenever the pane's screen may have changed, and
    /// whenever its status changes. It is closed once the pane's task has stopped.
    ///
    /// Notifications coalesce like the screen updates they announce: a receiver that
    /// hasn't looked for a while sees one change, not a backlog.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<PaneStatus> {
        self.status.clone()
    }

    /// Sends `bytes` to the program as input, as they are.
    ///
    /// Waits only if the pane has a backlog of input. Input is never delayed by output.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed.
    pub async fn write(&self, bytes: Vec<u8>) -> Result<(), PaneError> {
        self.send_input(Input::Bytes(bytes)).await
    }

    /// Sends a keystroke to the program, encoded for the keyboard modes it asked for.
    ///
    /// Waits only if the pane has a backlog of input. Input is never delayed by output.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed.
    pub async fn send_key(&self, event: KeyEvent) -> Result<(), PaneError> {
        self.send_input(Input::Key(event)).await
    }

    /// Sends pasted text to the program, marked as a paste if it asked for that
    /// (bracketed paste).
    ///
    /// Waits only if the pane has a backlog of input. Input is never delayed by output.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed.
    pub async fn paste(&self, text: String) -> Result<(), PaneError> {
        self.send_input(Input::Paste(text)).await
    }

    async fn send_input(&self, input: Input) -> Result<(), PaneError> {
        match self.input.send((input, Instant::now())).await {
            Ok(()) => Ok(()),
            Err(_) => Err(self.gone()),
        }
    }

    /// Resizes the pane's terminal and PTY. The program in the foreground gets SIGWINCH.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed, or another [`PaneError`] if
    /// the terminal or PTY can't take the new size; both then keep their old one.
    pub async fn resize(&self, size: GridSize) -> Result<(), PaneError> {
        self.request(|reply| Request::Resize { size, reply })
            .await?
    }

    /// The screen's changes since `since`: every row that changed since then, with its
    /// current contents, however many times it changed.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed, or
    /// [`PaneError::Terminal`] if the screen can't be read.
    pub async fn screen_update(&self, since: ScreenVersion) -> Result<ScreenUpdate, PaneError> {
        self.request(|reply| Request::ScreenUpdate { since, reply })
            .await?
            .map_err(PaneError::from)
    }

    /// The rows numbered `rows` in history generation `generation`, leaving out those
    /// the pane doesn't keep (see [`Terminal::read_rows`]).
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::HistoryChanged`] if the pane is in another generation now,
    /// [`PaneError::Failed`] if it has failed, or [`PaneError::Terminal`] if the rows
    /// can't be read.
    pub async fn read_rows(&self, generation: u64, rows: Range<u64>) -> Result<Rows, PaneError> {
        self.request(|reply| Request::ReadRows {
            generation,
            rows,
            reply,
        })
        .await?
    }

    /// The pane's text as a user copying it would get it: up to `scrollback_rows` rows of
    /// scrollback, then the screen (see [`Terminal::capture_text`]).
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed, or
    /// [`PaneError::Terminal`] if the text can't be formatted.
    pub async fn capture_text(&self, scrollback_rows: usize) -> Result<String, PaneError> {
        self.request(|reply| Request::Capture {
            scrollback_rows,
            reply,
        })
        .await?
        .map_err(PaneError::from)
    }

    /// The pane's size, title and foreground job now.
    ///
    /// # Errors
    ///
    /// Returns [`PaneError::Failed`] if the pane has failed.
    pub async fn summary(&self) -> Result<PaneSummary, PaneError> {
        self.request(|reply| Request::Summary { reply }).await
    }

    /// What the pane has done since it started. Counting never waits for the pane, so
    /// this works whatever state it's in.
    #[must_use]
    pub fn stats(&self) -> PaneStats {
        PaneStats {
            output_bytes: self.counters.output_bytes.load(Ordering::Relaxed),
            input_bytes: self.counters.input_bytes.load(Ordering::Relaxed),
            input_latency: self.counters.input_latency.summary(),
        }
    }

    async fn request<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<T>) -> Request,
    ) -> Result<T, PaneError> {
        let (reply, response) = oneshot::channel();
        if self.requests.send(request(reply)).await.is_err() {
            return Err(self.gone());
        }
        response.await.map_err(|_| self.gone())
    }

    /// Why the pane's task no longer takes requests.
    fn gone(&self) -> PaneError {
        match self.status() {
            PaneStatus::Failed => PaneError::Failed,
            PaneStatus::Running | PaneStatus::Exited(_) => PaneError::Closed,
        }
    }

    /// Closes the pane: hangs up its terminal, ends its program's process group, and
    /// returns once they're gone. Closing a closed pane returns at once.
    ///
    /// The group gets SIGHUP, and SIGKILL once the program has exited or after a short
    /// grace period. Processes that left the group, such as those started with `setsid`,
    /// keep running.
    pub async fn close(&self) {
        // A task that already stopped doesn't need telling.
        let _ = self.requests.send(Request::Close).await;
        let mut stopped = self.status.clone();
        while stopped.changed().await.is_ok() {}
    }

    /// Makes the pane's task panic, to test that the failure is contained.
    #[cfg(test)]
    pub(crate) async fn inject_panic(&self) {
        let _ = self.requests.send(Request::Panic).await;
    }
}

/// What a pane's task counts, for [`Pane::stats`].
#[derive(Debug, Default)]
struct Counters {
    output_bytes: AtomicU64,
    input_bytes: AtomicU64,
    input_latency: Latencies,
}

/// Input for the program, in the order it was sent.
enum Input {
    Bytes(Vec<u8>),
    Key(KeyEvent),
    Paste(String),
}

/// A request that gets a reply. These are handled before anything else.
enum Request {
    Resize {
        size: GridSize,
        reply: oneshot::Sender<Result<(), PaneError>>,
    },
    ScreenUpdate {
        since: ScreenVersion,
        reply: oneshot::Sender<Result<ScreenUpdate, VtError>>,
    },
    ReadRows {
        generation: u64,
        rows: Range<u64>,
        reply: oneshot::Sender<Result<Rows, PaneError>>,
    },
    Capture {
        scrollback_rows: usize,
        reply: oneshot::Sender<Result<String, VtError>>,
    },
    Summary {
        reply: oneshot::Sender<PaneSummary>,
    },
    /// Stop: hang up and end the program.
    Close,
    #[cfg(test)]
    Panic,
}

/// Watches a pane's task: logs how it ended and marks the pane failed if it didn't end by
/// being closed.
async fn supervise(task: JoinHandle<Result<(), TaskError>>, status: watch::Sender<PaneStatus>) {
    match task.await {
        Ok(Ok(())) => {
            info!("pane closed");
            return;
        }
        Ok(Err(error)) => error!(error = &error as &dyn std::error::Error, "pane failed"),
        Err(error) if error.is_panic() => error!("pane task panicked"),
        Err(error) => error!(%error, "pane task was cancelled"),
    }
    status.send_replace(PaneStatus::Failed);
}

/// Why a pane's task stopped early.
#[derive(Debug, thiserror::Error)]
enum TaskError {
    #[error("reading the PTY failed")]
    Read(#[source] io::Error),
    #[error("writing to the PTY failed")]
    Write(#[source] io::Error),
    #[error("waiting for the program to exit failed")]
    Wait(#[source] io::Error),
}

/// Everything a pane's task owns.
struct PaneTask {
    terminal: Terminal,
    pty: Pty,
    process: Process,
    status: watch::Sender<PaneStatus>,
    screen: ScreenVersions,
    /// Input and replies to write to the PTY.
    to_pty: ToPty,
    /// When the input in `to_pty` was sent to the pane, if any is there.
    input_sent: Option<Instant>,
    counters: Arc<Counters>,
}

impl PaneTask {
    /// Runs the pane until its handle closes it.
    async fn run(
        mut self,
        mut inputs: mpsc::Receiver<(Input, Instant)>,
        mut requests: mpsc::Receiver<Request>,
    ) -> Result<(), TaskError> {
        let mut buf = vec![0; READ_CHUNK].into_boxed_slice();
        let mut reading = true;
        let mut running = true;
        loop {
            // Biased: requests, then input, then output, so neither requests nor input
            // ever wait behind output.
            tokio::select! {
                biased;
                request = requests.recv() => match request {
                    Some(Request::Close) | None => break,
                    Some(request) => self.handle(request),
                },
                Some((input, sent)) = inputs.recv(), if self.to_pty.is_empty() => {
                    self.queue(input, sent);
                }
                written = self.pty.write(self.to_pty.bytes()), if !self.to_pty.is_empty() => {
                    let written = written.map_err(TaskError::Write)?;
                    self.wrote(written);
                }
                read = self.pty.read(&mut buf), if reading => {
                    match read.map_err(TaskError::Read)? {
                        0 => reading = false,
                        len => self.output(&buf[..len]),
                    }
                }
                status = self.process.exited(), if running => {
                    let status = status.map_err(TaskError::Wait)?;
                    // The program wrote everything before it exited; show all of it
                    // before saying it exited.
                    while reading {
                        match self.pty.read_waiting(&mut buf).map_err(TaskError::Read)? {
                            None => break,
                            Some(0) => reading = false,
                            Some(len) => self.output(&buf[..len]),
                        }
                    }
                    info!(?status, "program exited");
                    self.status.send_replace(PaneStatus::Exited(status));
                    running = false;
                }
            }
        }
        let Self { pty, process, .. } = self;
        drop(pty);
        process.terminate().await;
        Ok(())
    }

    fn handle(&mut self, request: Request) {
        // A requester that stopped waiting doesn't need the reply.
        match request {
            Request::Resize { size, reply } => {
                let _ = reply.send(self.resize(size));
            }
            Request::ScreenUpdate { since, reply } => {
                let _ = reply.send(self.screen.update(&mut self.terminal, since));
            }
            Request::ReadRows {
                generation,
                rows,
                reply,
            } => {
                let _ = reply.send(self.read_rows(generation, rows));
            }
            Request::Capture {
                scrollback_rows,
                reply,
            } => {
                let _ = reply.send(self.terminal.capture_text(scrollback_rows));
            }
            Request::Summary { reply } => {
                let _ = reply.send(PaneSummary {
                    size: self.terminal.size(),
                    title: self.screen.title.clone(),
                    foreground_job: self.pty.foreground_job(&self.process),
                });
            }
            Request::Close => unreachable!("the run loop stops on Close"),
            #[cfg(test)]
            Request::Panic => panic!("a test asked the pane to panic"),
        }
    }

    fn resize(&mut self, size: GridSize) -> Result<(), PaneError> {
        // The PTY first: unlike the terminal's, its resize can be undone. No output is
        // read between the two, so the program's reply to the new size waits for both.
        let old = self.terminal.size();
        self.pty.resize(size).map_err(PaneError::Resize)?;
        if let Err(error) = self.terminal.resize(size) {
            if let Err(undo) = self.pty.resize(old) {
                warn!(%undo, "couldn't give the PTY back its old size");
            }
            return Err(error.into());
        }
        debug!(%size, "resized");
        Ok(())
    }

    fn read_rows(&mut self, generation: u64, rows: Range<u64>) -> Result<Rows, PaneError> {
        let now = self.terminal.history().generation;
        if generation != now {
            return Err(PaneError::HistoryChanged { now });
        }
        Ok(self.terminal.read_rows(rows)?)
    }

    /// Queues `input`, sent to the pane at `sent`, to be written to the program.
    /// Only called while nothing else is queued.
    fn queue(&mut self, input: Input, sent: Instant) {
        let buffer = self.to_pty.input();
        match input {
            Input::Bytes(bytes) => buffer.extend_from_slice(&bytes),
            Input::Key(event) => {
                // Losing one keystroke is better than losing the pane.
                if let Err(error) = self.terminal.encode_key(&event, buffer) {
                    warn!(%error, "dropped a key the terminal couldn't encode");
                }
            }
            Input::Paste(text) => self.terminal.encode_paste(&text, buffer),
        }
        if !self.to_pty.is_empty() {
            self.input_sent = Some(sent);
        }
    }

    /// Takes the `written` bytes the PTY accepted off the queue.
    fn wrote(&mut self, written: usize) {
        self.to_pty.wrote(written);
        self.counters
            .input_bytes
            .fetch_add(written as u64, Ordering::Relaxed);
        if self.to_pty.is_empty()
            && let Some(sent) = self.input_sent.take()
        {
            self.counters.input_latency.record(sent.elapsed());
        }
    }

    /// Feeds program output to the terminal and queues the terminal's replies.
    fn output(&mut self, bytes: &[u8]) {
        self.screen.output_read();
        self.counters
            .output_bytes
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        self.terminal.feed(bytes);
        let replies = self.terminal.take_replies();
        if !replies.is_empty() && !self.to_pty.reply(&replies) {
            debug!(
                bytes = replies.len(),
                "dropped replies the program isn't reading"
            );
        }
        if let Some(title) = self.terminal.take_title_change() {
            self.screen.set_title(displayable_title(&title));
        }
        // Wake clients without changing the status: the screen may have changed.
        self.status.send_modify(|_| {});
    }
}

/// The longest title a program can set, in characters. Longer ones are cut.
const MAX_TITLE_CHARS: usize = 256;

/// `title` as a program set it, made safe to show: without control characters or the
/// invisible characters that reorder text (which could make a title read as something it
/// isn't), and at most [`MAX_TITLE_CHARS`] long.
fn displayable_title(title: &str) -> String {
    let reorders = |c: char| {
        matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
    };
    title
        .chars()
        .filter(|&c| !c.is_control() && !reorders(c))
        .take(MAX_TITLE_CHARS)
        .collect()
}

/// What waits to be written to a pane's program, oldest first: at most one input message,
/// then the terminal's replies to output read since, up to [`MAX_PENDING_REPLIES`].
///
/// Input is only queued once everything before it is written, so the replies are always
/// the last bytes. Replies past the limit are dropped rather than stopping the reading of
/// output: a program echoing a large paste fills its output while its input is written,
/// and must have that output read for the paste to go through.
#[derive(Debug, Default)]
struct ToPty {
    bytes: Vec<u8>,
    /// How many of the last bytes of `bytes` are replies.
    replies: usize,
}

impl ToPty {
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The buffer to put one input message in.
    ///
    /// # Panics
    ///
    /// If anything is still queued: input waits for an empty queue.
    fn input(&mut self) -> &mut Vec<u8> {
        assert!(
            self.is_empty(),
            "input is only queued once the last is written"
        );
        &mut self.bytes
    }

    /// Queues `replies` after everything else, unless the replies waiting would then pass
    /// [`MAX_PENDING_REPLIES`]. Returns whether they were queued.
    fn reply(&mut self, replies: &[u8]) -> bool {
        if self.replies + replies.len() > MAX_PENDING_REPLIES {
            return false;
        }
        self.bytes.extend_from_slice(replies);
        self.replies += replies.len();
        true
    }

    /// Takes the `written` bytes the PTY accepted off the front.
    fn wrote(&mut self, written: usize) {
        self.bytes.drain(..written);
        self.replies = self.replies.min(self.bytes.len());
    }
}

/// When each part of the screen last changed, so any client can be told what changed
/// since the version it has, without the pane keeping anything per client.
///
/// It also remembers when the output in recent versions was read, so a client can be
/// told how long the oldest output it hasn't seen has waited.
#[derive(Default)]
struct ScreenVersions {
    /// The latest version. It advances when an update finds something changed.
    current: u64,
    /// The version in which each row last changed.
    rows: Vec<u64>,
    title: String,
    /// The version in which the title last changed.
    title_version: u64,
    /// Whether the title changed since the last update.
    title_changed: bool,
    /// When the first output since the last update was read.
    unversioned_output: Option<Instant>,
    /// For the latest versions that showed new output, oldest first, when the first of
    /// that output was read.
    output_marks: VecDeque<(u64, Instant)>,
}

impl ScreenVersions {
    /// Notes that output is being read now, unless some already waits for an update.
    fn output_read(&mut self) {
        self.unversioned_output.get_or_insert_with(Instant::now);
    }

    fn set_title(&mut self, title: String) {
        self.title = title;
        self.title_changed = true;
    }

    /// Reads the terminal's screen, records what changed, and returns what changed since
    /// `since`.
    fn update(
        &mut self,
        terminal: &mut Terminal,
        since: ScreenVersion,
    ) -> Result<ScreenUpdate, VtError> {
        let size = terminal.size();
        let history = terminal.history();
        let screen = terminal.update_screen()?;
        let resized = screen.rows().len() != self.rows.len();
        let unversioned_output = self.unversioned_output.take();
        if resized || self.title_changed || !screen.changed_rows().is_empty() {
            self.current += 1;
            if let Some(read_at) = unversioned_output {
                if self.output_marks.len() == OUTPUT_MARKS {
                    self.output_marks.pop_front();
                }
                self.output_marks.push_back((self.current, read_at));
            }
            if resized {
                self.rows.clear();
                self.rows.resize(screen.rows().len(), self.current);
            }
            for &row in screen.changed_rows() {
                if let Some(version) = self.rows.get_mut(usize::from(row)) {
                    *version = self.current;
                }
            }
            if self.title_changed {
                self.title_version = self.current;
                self.title_changed = false;
            }
        }
        let rows = (0..)
            .zip(screen.rows())
            .zip(&self.rows)
            .filter(|&(_, &version)| version > since.0)
            .map(|((index, row), _)| (index, row.clone()))
            .collect();
        Ok(ScreenUpdate {
            version: ScreenVersion(self.current),
            size,
            cursor: screen.cursor(),
            history,
            rows,
            title: (self.title_version > since.0).then(|| self.title.clone()),
            // Output that changed no row, such as a cursor move, has no mark, but this
            // update still shows it.
            output_read_at: (since != ScreenVersion::default())
                .then(|| {
                    self.output_marks
                        .iter()
                        .find(|&&(version, _)| version > since.0)
                        .map(|&(_, read_at)| read_at)
                        .or(unversioned_output)
                })
                .flatten(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn spawn_shell(id: u64, script: &str) -> Pane {
        let spec = PaneSpec {
            program: "/bin/sh".into(),
            arg0: None,
            args: vec!["-c".into(), script.into()],
            cwd: "/".into(),
            env: vec![("PATH".into(), "/bin:/usr/bin".into())],
        };
        let size = GridSize::new(24, 80).expect("nonzero");
        Pane::spawn(PaneId(id), &spec, size, ScrollbackLimit::lines(100)).expect("spawns")
    }

    async fn wait_for_status(pane: &Pane, wanted: impl Fn(PaneStatus) -> bool) -> PaneStatus {
        let mut status = pane.subscribe();
        let found = status.wait_for(|&status| wanted(status));
        *tokio::time::timeout(TIMEOUT, found)
            .await
            .expect("the status arrives in time")
            .expect("the pane is still there")
    }

    #[test]
    fn titles_lose_control_and_reordering_characters_and_are_cut() {
        assert_eq!(displayable_title("vim\u{7}\nnotes.md\u{9b}"), "vimnotes.md");
        assert_eq!(
            displayable_title("invoice\u{202e}fdp.exe\u{2066}"),
            "invoicefdp.exe"
        );
        assert_eq!(
            displayable_title("日本 👩‍💻"),
            "日本 👩‍💻",
            "keeps text and joiners"
        );
        let long = "é".repeat(MAX_TITLE_CHARS + 10);
        assert_eq!(displayable_title(&long).chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn replies_queue_behind_input_up_to_their_limit() {
        let mut to_pty = ToPty::default();
        to_pty.input().extend_from_slice(b"typed");
        assert!(to_pty.reply(b"\x1b[1;1R"));
        assert_eq!(to_pty.bytes(), b"typed\x1b[1;1R");

        let flood = vec![b'r'; MAX_PENDING_REPLIES];
        assert!(!to_pty.reply(&flood), "past the limit, replies are dropped");
        to_pty.wrote(5);
        assert!(
            !to_pty.reply(&flood),
            "the written input made no room for replies"
        );
        to_pty.wrote(6);
        assert!(to_pty.reply(&flood), "writing replies makes room");
        assert_eq!(to_pty.bytes().len(), MAX_PENDING_REPLIES);
    }

    #[test]
    fn input_waits_for_an_empty_queue() {
        let mut to_pty = ToPty::default();
        assert!(to_pty.is_empty());
        to_pty.input().extend_from_slice(b"a");
        to_pty.wrote(1);
        assert!(to_pty.is_empty());
        to_pty.input().extend_from_slice(b"b");
        assert_eq!(to_pty.bytes(), b"b");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn panicking_pane_fails_alone() {
        let doomed = spawn_shell(1, "while :; do sleep 1; done");
        let survivor = spawn_shell(2, "read line; echo \"got:$line\"; sleep 1000");

        doomed.inject_panic().await;
        assert_eq!(
            wait_for_status(&doomed, |s| s == PaneStatus::Failed).await,
            PaneStatus::Failed
        );
        assert!(matches!(
            doomed.screen_update(ScreenVersion::default()).await,
            Err(PaneError::Failed)
        ));

        survivor
            .write(b"still here\r".to_vec())
            .await
            .expect("takes input");
        let mut status = survivor.subscribe();
        let shown = async {
            loop {
                let update = survivor
                    .screen_update(ScreenVersion::default())
                    .await
                    .expect("the survivor still has a screen");
                if update
                    .rows
                    .iter()
                    .any(|(_, row)| row.text().contains("got:still here"))
                {
                    return;
                }
                status
                    .changed()
                    .await
                    .expect("the survivor is still running");
            }
        };
        tokio::time::timeout(TIMEOUT, shown)
            .await
            .expect("the survivor still works");

        doomed.close().await;
        survivor.close().await;
    }
}
