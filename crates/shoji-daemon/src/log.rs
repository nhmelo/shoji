//! The daemon's log: persistent, bounded, and never in the way of the work it records.
//!
//! When the daemon misbehaves no terminal may be watching, so its `tracing` output goes
//! to `shojid.log` in the log directory. The file is rotated by size: once it would grow
//! past [`MAX_LOG_BYTES`] it becomes `shojid.log.1`, older files shift up, and the oldest
//! beyond [`KEPT_LOGS`] is deleted.
//!
//! Writing a file can block, and the daemon's tasks must never block, so log lines go
//! through a bounded queue to a dedicated thread that does the writing. If the queue is
//! full the line is dropped and counted; the next line written says how many were lost.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;

use shoji_protocol::DaemonPaths;

use crate::private_dir::create_private_dir;

/// The size past which the log is rotated.
const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;

/// How many rotated logs are kept besides the current one, so the logs never take more
/// than `(KEPT_LOGS + 1) * MAX_LOG_BYTES`.
const KEPT_LOGS: u32 = 3;

/// How many lines can wait for the writer thread before new ones are dropped.
const QUEUE_LINES: usize = 4096;

/// Sends the process's `tracing` output at `level` and above to the daemon's log in
/// `paths`' log directory, which is created private to the user (mode `0700`) if
/// needed. Panics are logged there too, before the usual panic message.
///
/// Call it once, early, before starting the async runtime: it does blocking file I/O.
///
/// # Errors
///
/// Returns [`LogError::AlreadySet`] if the process already has a global `tracing`
/// subscriber, or [`LogError::Io`] if the log directory or file can't be set up.
pub fn init_logging(paths: &DaemonPaths, level: LevelFilter) -> Result<LogGuard, LogError> {
    let dir = paths.log_dir();
    let io_error = |source| LogError::Io {
        path: dir.to_owned(),
        source,
    };
    create_private_dir(dir).map_err(io_error)?;
    let file =
        RotatingFile::open(&dir.join("shojid.log"), MAX_LOG_BYTES, KEPT_LOGS).map_err(io_error)?;

    let (queue, lines) = mpsc::sync_channel(QUEUE_LINES);
    let dropped = Arc::new(AtomicU64::new(0));
    let writer = thread::Builder::new()
        .name("shojid-log".to_owned())
        .spawn({
            let dropped = Arc::clone(&dropped);
            move || write_lines(&lines, file, &dropped)
        })
        .map_err(io_error)?;
    let guard = LogGuard {
        queue: queue.clone(),
        writer: Some(writer),
    };

    let subscriber = tracing_subscriber::fmt()
        .with_writer(LogQueue { queue, dropped })
        .with_ansi(false)
        .with_max_level(level)
        .finish();
    tracing::subscriber::set_global_default(subscriber).map_err(|_| LogError::AlreadySet)?;

    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tracing::error!(%panic, "panicked");
        report(panic);
    }));
    Ok(guard)
}

/// Keeps the log writer running. Dropping it writes out every line already queued and
/// stops the writer; anything logged after that is lost.
#[derive(Debug)]
pub struct LogGuard {
    queue: SyncSender<Message>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        // The writer handles the queue in order, so it stops after every earlier line.
        if self.queue.send(Message::Stop).is_ok()
            && let Some(writer) = self.writer.take()
        {
            // A panic in the writer can't be reported anywhere but the log it broke.
            let _ = writer.join();
        }
    }
}

/// Why the daemon's log couldn't be set up.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LogError {
    /// Something else already set the process's `tracing` subscriber.
    #[error("the process already has a global tracing subscriber")]
    AlreadySet,

    /// The log directory or file couldn't be created or opened.
    #[error("can't write logs in {path:?}")]
    Io {
        /// The log directory.
        path: PathBuf,
        /// What went wrong.
        #[source]
        source: io::Error,
    },
}

enum Message {
    Line(Vec<u8>),
    Stop,
}

/// The `tracing` side of the queue: hands each formatted event to the writer thread.
struct LogQueue {
    queue: SyncSender<Message>,
    /// Lines dropped because the queue was full, not yet reported in the log.
    dropped: Arc<AtomicU64>,
}

impl<'a> MakeWriter<'a> for LogQueue {
    type Writer = &'a Self;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

impl Write for &LogQueue {
    /// Queues `line`, one formatted event: the formatter writes each event in one call.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        match self.queue.try_send(Message::Line(line.to_vec())) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            // Relaxed: the count is a statistic, ordered with nothing else.
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The writer thread: writes queued lines until told to stop.
fn write_lines(lines: &Receiver<Message>, mut file: RotatingFile, dropped: &AtomicU64) {
    while let Ok(Message::Line(line)) = lines.recv() {
        // Relaxed: see `LogQueue::write`.
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            let notice = format!("shojid: the log queue was full; {lost} lines were dropped\n");
            file.write_line(notice.as_bytes());
        }
        file.write_line(&line);
    }
}

/// A log file that rotates itself by size.
struct RotatingFile {
    path: PathBuf,
    file: File,
    /// The current file's size in bytes.
    len: u64,
    max_bytes: u64,
    /// How many rotated files to keep; at least one.
    kept: u32,
}

impl RotatingFile {
    /// Opens `path` to append to, creating it private to the user if needed.
    fn open(path: &Path, max_bytes: u64, kept: u32) -> io::Result<Self> {
        let file = Self::open_file(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            path: path.to_owned(),
            file,
            len,
            max_bytes,
            kept,
        })
    }

    fn open_file(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)
    }

    /// Appends `line`, rotating first if it would take the file past its limit.
    ///
    /// Failures are dropped: a log has nowhere to report its own trouble, and the next
    /// line tries again.
    fn write_line(&mut self, line: &[u8]) {
        let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        if self.len > 0 && self.len.saturating_add(len) > self.max_bytes {
            let _ = self.rotate();
        }
        if self.file.write_all(line).is_ok() {
            self.len = self.len.saturating_add(len);
        }
    }

    /// Shifts `<path>.N` to `<path>.N+1`, dropping the oldest, moves the current file to
    /// `<path>.1`, and starts an empty one.
    ///
    /// The empty file is made first, under a temporary name, so a failure to make it
    /// (such as running out of descriptors) leaves every file as it was and the current
    /// one still being written.
    fn rotate(&mut self) -> io::Result<()> {
        let mut fresh_path = self.path.clone().into_os_string();
        fresh_path.push(".new");
        let fresh_path = PathBuf::from(fresh_path);
        let fresh = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&fresh_path)?;
        for n in (1..self.kept).rev() {
            match fs::rename(self.rotated(n), self.rotated(n + 1)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        fs::rename(&self.path, self.rotated(1))?;
        fs::rename(&fresh_path, &self.path)?;
        self.file = fresh;
        self.len = 0;
        Ok(())
    }

    fn rotated(&self, n: u32) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(format!(".{n}"));
        PathBuf::from(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn file_rotates_once_full_and_keeps_only_the_newest() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let path = temp.path().join("shojid.log");
        let mut log = RotatingFile::open(&path, 10, 2).expect("opens the log");
        for line in [
            "aaaa\n", "bbbb\n", "cccc\n", "dddd\n", "eeee\n", "ffff\n", "gggg\n",
        ] {
            log.write_line(line.as_bytes());
        }
        assert_eq!(read(&path), "gggg\n");
        assert_eq!(read(&temp.path().join("shojid.log.1")), "eeee\nffff\n");
        assert_eq!(read(&temp.path().join("shojid.log.2")), "cccc\ndddd\n");
        assert!(!temp.path().join("shojid.log.3").exists());
    }

    #[test]
    fn a_rotation_that_cant_start_a_new_file_keeps_writing_the_old_one() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let path = temp.path().join("shojid.log");
        // A directory where the new file would be made stops it being made.
        fs::create_dir(temp.path().join("shojid.log.new")).expect("makes the blocker");
        let mut log = RotatingFile::open(&path, 10, 2).expect("opens the log");
        for line in ["aaaa\n", "bbbb\n", "cccc\n", "dddd\n", "eeee\n"] {
            log.write_line(line.as_bytes());
        }
        assert_eq!(read(&path), "aaaa\nbbbb\ncccc\ndddd\neeee\n");
        assert!(!temp.path().join("shojid.log.1").exists());
    }

    #[test]
    fn reopened_file_counts_what_it_already_holds() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let path = temp.path().join("shojid.log");
        fs::write(&path, "aaaaaaaa\n").expect("writes a log");
        let mut log = RotatingFile::open(&path, 10, 1).expect("opens the log");
        log.write_line(b"bbbb\n");
        assert_eq!(read(&path), "bbbb\n");
        assert_eq!(read(&temp.path().join("shojid.log.1")), "aaaaaaaa\n");
    }

    #[test]
    fn a_line_longer_than_the_limit_is_still_written() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let path = temp.path().join("shojid.log");
        let mut log = RotatingFile::open(&path, 4, 1).expect("opens the log");
        log.write_line(b"a long line\n");
        assert_eq!(read(&path), "a long line\n");
    }
}
