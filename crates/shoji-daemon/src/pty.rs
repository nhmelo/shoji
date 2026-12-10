//! Pseudo-terminals, and the processes that run in them.
//!
//! A pane's program runs on a new PTY as the leader of a new session, with the PTY as
//! its controlling terminal, so it and everything it starts form one process group that
//! the daemon can signal as a whole. The program inherits the PTY as its standard
//! input, output and error and no other descriptor: [`mark_inherited_fds_cloexec`]
//! covers what the daemon inherited, and the child closes any other descriptor not
//! marked close-on-exec before running the program. On macOS some are, for a moment,
//! after they're made: there's no `pipe2` or `accept4`, so std's pipes and accepted
//! sockets get the flag in a second call, and a fork on another thread in between would
//! hand them on. One that std's `spawn` uses to learn whether `exec` worked would keep
//! that `spawn` waiting until the unrelated program exited.
//!
//! This is the one module in the daemon allowed `unsafe` code: setting up the child
//! between `fork` and `exec`, setting flags on inherited descriptors, and reading a
//! process's name. Each block carries its safety argument.

#![allow(
    unsafe_code,
    reason = "process setup between fork and exec, descriptor flags and process names; each block has a safety argument"
)]

use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::process::Stdio;
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};
use rustix::termios::{self, InputModes, OptionalActions, Winsize};
use shoji_vt::GridSize;
use tokio::io::unix::AsyncFd;
use tokio::process::{Child, Command};
use tokio::signal::unix::{self as signal, SignalKind};
use tokio::time;
use tracing::{debug, warn};

/// How long a closing pane's program gets to exit after SIGHUP before its process
/// group is killed.
const CLOSE_GRACE: Duration = Duration::from_secs(1);

/// How long to wait for a killed program to be reaped before leaving it to tokio's
/// background reaper. SIGKILL can't be caught, so only a process stuck in the kernel
/// takes longer.
const REAP_TIMEOUT: Duration = Duration::from_secs(5);

/// How a pane's program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExitStatus {
    /// It exited with this status code.
    Code(i32),
    /// This signal killed it.
    Signal(i32),
}

/// Marks every file descriptor above standard error close-on-exec, so programs the
/// daemon starts can't inherit them.
///
/// The daemon opens all of its own descriptors close-on-exec, but whoever started it may
/// have left some open without the flag. Call this once at startup.
///
/// # Errors
///
/// Returns an error if the process's descriptors can't be listed.
pub fn mark_inherited_fds_cloexec() -> io::Result<()> {
    for fd in open_fds()? {
        // SAFETY: `fcntl(F_SETFD)` accepts any integer. On one that isn't an open
        // descriptor, such as the directory listing's (closed by now), it fails with
        // EBADF and changes nothing. On an open one it sets only the close-on-exec flag,
        // which changes nothing in this process, only what a later `exec` keeps; every
        // descriptor the daemon's own code uses is close-on-exec already.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok(())
}

/// The process's open file descriptors above standard error, but for the directory
/// listing's own.
fn open_fds() -> io::Result<Vec<i32>> {
    Ok(fs::read_dir("/dev/fd")?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect())
}

/// How far past the highest descriptor open before a fork the child looks for ones it
/// shouldn't have. New descriptors take the lowest free number, so one made while
/// spawning is numbered past this only if this many were made in that moment.
const LEAK_MARGIN: i32 = 1024;

/// Starts `command` on a new PTY of `size`, as the leader of a new session whose
/// controlling terminal is the PTY.
///
/// `command` should already say what to run, where, and with which environment; this
/// sets its standard input, output and error to the PTY.
///
/// Must be called from within a tokio runtime.
///
/// # Errors
///
/// Returns an error if the PTY can't be set up or the program can't be started, for
/// example because it doesn't exist or its working directory doesn't.
pub(crate) fn spawn(mut command: Command, size: GridSize) -> io::Result<(Pty, Process)> {
    let (master, tty) = open_terminal_pair()?;
    termios::tcsetwinsize(&tty, winsize(size))?;
    // Lets the line editor erase a whole UTF-8 character, as programs expect today.
    let mut modes = termios::tcgetattr(&tty)?;
    modes.input_modes |= InputModes::IUTF8;
    termios::tcsetattr(&tty, OptionalActions::Now, &modes)?;

    // SAFETY: `register` requires the descriptor to stay open, and be the same one, for
    // as long as the `AsyncFd` lives. `master` is an `OwnedFd`, which closes its
    // descriptor only when dropped and always reports the same number, and the `AsyncFd`
    // owns it from here until it is dropped.
    let master = unsafe { AsyncFd::register(master) }?;
    // Listening before the child exists means its exit can't be missed.
    let sigchld = signal::signal(SignalKind::child())?;
    let leader_tty = tty.try_clone()?;
    let highest_fd = open_fds()?.into_iter().max().unwrap_or(2) + LEAK_MARGIN;
    command
        .stdin(Stdio::from(tty.try_clone()?))
        .stdout(Stdio::from(tty.try_clone()?))
        .stderr(Stdio::from(tty));
    // SAFETY: `pre_exec` requires the closure to be safe to run in the forked child,
    // where other threads' locks may be held forever: it may only make
    // async-signal-safe calls. `become_session_leader` makes two system calls through
    // rustix, which neither allocates nor locks, and converts their errors to
    // `io::Error`, which stores the error number without allocating.
    // `close_leaked_fds` makes only `fcntl` and `close` calls.
    unsafe {
        command.pre_exec(move || {
            become_session_leader(&leader_tty)?;
            close_leaked_fds(highest_fd);
            Ok(())
        });
    }
    // Nothing after this can fail, so a started program is never left without an owner.
    let child = command.spawn()?;
    // `command` holds the daemon's copies of the tty, which must close so that reading
    // the master ends once the last process using the tty is gone.
    drop(command);
    let pid = child
        .id()
        .and_then(|id| Pid::from_raw(i32::try_from(id).ok()?))
        .expect("a child that was never waited on has a valid process id");

    let pty = Pty { master };
    let process = Process {
        child,
        pid,
        sigchld,
        status: None,
        reaped: false,
    };
    Ok((pty, process))
}

/// Closes every descriptor from 3 to `highest` that isn't close-on-exec, in a freshly
/// forked child, so the program it's about to run doesn't inherit it. Everything the
/// child and std still need is close-on-exec by the time of the fork: std's pipe for
/// reporting a failed `exec`, and the descriptors `pre_exec` closures borrow.
fn close_leaked_fds(highest: i32) {
    for fd in 3..=highest {
        // SAFETY: `fcntl(F_GETFD)` is async-signal-safe and accepts any integer: on one
        // that isn't an open descriptor it fails with EBADF.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
            // SAFETY: `close` is async-signal-safe. `fd` is open and not close-on-exec,
            // so `exec` would hand it on; nothing in the child uses it before then.
            unsafe { libc::close(fd) };
        }
    }
}

/// Makes the calling process, a freshly forked child, the leader of a new session with
/// `tty` as its controlling terminal. Runs between `fork` and `exec`, so it makes only
/// async-signal-safe calls.
fn become_session_leader(tty: &OwnedFd) -> io::Result<()> {
    rustix::process::setsid()?;
    rustix::process::ioctl_tiocsctty(tty)?;
    Ok(())
}

fn winsize(size: GridSize) -> Winsize {
    Winsize {
        ws_row: size.rows(),
        ws_col: size.cols(),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// The daemon's end of a PTY: it reads what the program writes and writes what the
/// program reads. Dropping it hangs up the terminal.
pub(crate) struct Pty {
    master: AsyncFd<OwnedFd>,
}

impl Pty {
    /// Waits for output and reads as much as fits in `buf`. Returns 0 once no process
    /// has the terminal open any more.
    ///
    /// Cancel safe: if dropped before it completes, nothing was read.
    pub(crate) async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut ready = self.master.readable().await?;
            if let Ok(result) = ready.try_io(|master| read(master.get_ref(), buf)) {
                return result;
            }
        }
    }

    /// Reads output that is already waiting, without waiting for more. Returns `None` if
    /// none is, and `Some(0)` once no process has the terminal open any more.
    pub(crate) fn read_waiting(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match read(self.master.get_ref(), buf) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            result => result.map(Some),
        }
    }

    /// Waits until the program's input can take more, and writes as much of `bytes` as it
    /// takes, returning how much that was. Once no process has the terminal open, input
    /// has no reader: it's dropped, and reported as written.
    ///
    /// Cancel safe: if dropped before it completes, nothing was written.
    pub(crate) async fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            let mut ready = self.master.writable().await?;
            if let Ok(result) = ready.try_io(|master| write(master.get_ref(), bytes)) {
                return result;
            }
        }
    }

    /// Tells the terminal its new size. The kernel sends SIGWINCH to the program in the
    /// foreground.
    pub(crate) fn resize(&self, size: GridSize) -> io::Result<()> {
        Ok(termios::tcsetwinsize(self.master.get_ref(), winsize(size))?)
    }

    /// The name of the job in the terminal's foreground, if it isn't `program`'s own
    /// process group: a program that a shell started and waits on, such as `vim`. `None`
    /// also when the terminal has no foreground group, or its leader has exited.
    pub(crate) fn foreground_job(&self, program: &Process) -> Option<String> {
        let group = termios::tcgetpgrp(self.master.get_ref()).ok()?;
        if group == program.pid {
            return None;
        }
        process_name(group)
    }
}

/// The name of process `pid`, as `ps -c` shows it, or `None` if there's no such process.
fn process_name(pid: Pid) -> Option<String> {
    // MAXCOMLEN is 16; `proc_name` returns up to twice that for long names.
    let mut name = [0_u8; 64];
    let capacity = u32::try_from(name.len()).expect("the buffer is 64 bytes");
    // SAFETY: `name` is a live, writable buffer of `capacity` bytes, and `proc_name`
    // writes at most `capacity` bytes into it. It returns how many it wrote, or 0 on
    // failure; it keeps no pointer to the buffer.
    let written = unsafe {
        libc::proc_name(
            pid.as_raw_nonzero().get(),
            name.as_mut_ptr().cast(),
            capacity,
        )
    };
    let written = usize::try_from(written)
        .ok()
        .filter(|&len| len > 0 && len <= name.len())?;
    Some(String::from_utf8_lossy(&name[..written]).into_owned())
}

/// Reads from a PTY master, treating EIO, which macOS returns once the other end is
/// closed, as the end of output.
fn read(master: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    match rustix::io::read(master, buf) {
        Err(Errno::IO) => Ok(0),
        result => Ok(result?),
    }
}

/// Writes to a PTY master, dropping the bytes on EIO, which macOS returns once the other
/// end is closed.
fn write(master: &OwnedFd, bytes: &[u8]) -> io::Result<usize> {
    match rustix::io::write(master, bytes) {
        Err(Errno::IO) => Ok(bytes.len()),
        result => Ok(result?),
    }
}

/// A program running on a PTY, as the leader of its own session and process group.
///
/// The program is reaped only when the process is terminated: until then its process
/// id, which is also its group's id, can't be reused, so signalling the group can never
/// reach an unrelated process. Dropping a process without terminating it kills its
/// group; tokio then reaps the program in the background.
pub(crate) struct Process {
    child: Child,
    pid: Pid,
    /// Notified of every SIGCHLD the daemon receives, from any child.
    sigchld: signal::Signal,
    /// How the program ended, once known.
    status: Option<ExitStatus>,
    reaped: bool,
}

impl Process {
    /// The program's process id.
    pub(crate) fn id(&self) -> i32 {
        self.pid.as_raw_nonzero().get()
    }

    /// Waits for the program to exit and says how it did. Other processes in its group
    /// may still be running.
    ///
    /// Cancel safe.
    pub(crate) async fn exited(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.status {
                return Ok(status);
            }
            // Every SIGCHLD after `spawn` is remembered until received here, so an exit
            // can't slip between this wait and the check below.
            self.sigchld
                .recv()
                .await
                .ok_or_else(|| io::Error::other("the runtime stopped delivering signals"))?;
            self.status = self.poll_status()?;
        }
    }

    /// Checks whether the program has exited, leaving it unreaped.
    fn poll_status(&self) -> io::Result<Option<ExitStatus>> {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let Some(status) = rustix::process::waitid(WaitId::Pid(self.pid), options)? else {
            return Ok(None);
        };
        Ok(status
            .exit_status()
            .map(ExitStatus::Code)
            .or_else(|| status.terminating_signal().map(ExitStatus::Signal)))
    }

    /// Ends the program and every process in its group, and reaps the program.
    ///
    /// The group gets SIGHUP, as from a terminal that hung up, and SIGCONT so that
    /// stopped processes see it. Once the program has exited, or after a grace period
    /// if it hasn't, whatever is left of the group gets SIGKILL.
    pub(crate) async fn terminate(mut self) {
        self.signal_group(Signal::HUP);
        self.signal_group(Signal::CONT);
        // An error or a timeout ends the wait just the same: SIGKILL follows anyway.
        let exited = matches!(time::timeout(CLOSE_GRACE, self.exited()).await, Ok(Ok(_)));
        self.signal_group(Signal::KILL);
        debug!(exited_on_hangup = exited, "killed the process group");
        match time::timeout(REAP_TIMEOUT, self.child.wait()).await {
            Ok(Ok(_)) => self.reaped = true,
            Ok(Err(error)) => warn!(%error, "can't reap the program"),
            Err(_) => {
                warn!("the program wasn't reaped in time; leaving it to the background reaper");
            }
        }
    }

    /// Sends `signal` to every process in the program's group.
    fn signal_group(&self, signal: Signal) {
        match rustix::process::kill_process_group(self.pid, signal) {
            // ESRCH: the whole group is gone already.
            Ok(()) | Err(Errno::SRCH) => {}
            // EPERM: no process in the group took the signal. After the program exited,
            // that's macOS's answer when all that's left is exited processes not yet
            // reaped, the program among them, or processes the daemon may not signal
            // (another user's), which nothing here could end anyway.
            Err(Errno::PERM) if self.status.is_some() => {}
            Err(error) => warn!(%error, ?signal, "can't signal the process group"),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal_group(Signal::KILL);
        }
    }
}

/// The error macOS's kernel uses inside `open` to mean "start the open again"
/// (`EREDRIVEOPEN`). When many PTYs open at once, opening `/dev/ptmx` can return it
/// instead of retrying.
const REDRIVE_OPEN: i32 = -6;

/// How many times an open of `/dev/ptmx` is retried after [`REDRIVE_OPEN`]. Under heavy
/// contention a retry almost always succeeds the first time; the limit only stops a
/// kernel that kept returning it from hanging the caller.
const REDRIVE_ATTEMPTS: usize = 100;

/// Opens a new PTY: its master, nonblocking, and the terminal the program will use.
/// Both are closed on exec.
fn open_terminal_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut attempts = 1;
    let master = loop {
        let opened = rustix::fs::open(
            "/dev/ptmx",
            OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        );
        match opened {
            Err(error) if error.raw_os_error() == REDRIVE_OPEN && attempts < REDRIVE_ATTEMPTS => {
                attempts += 1;
            }
            opened => break opened?,
        }
    };
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let tty = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok((master, tty))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tracing::{Event, Level, Subscriber};
    use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

    use super::*;

    fn size() -> GridSize {
        GridSize::new(24, 80).expect("nonzero")
    }

    /// Counts the warnings and errors logged while it's the thread's subscriber.
    #[derive(Clone, Default)]
    struct Warnings(Arc<AtomicUsize>);

    impl<S: Subscriber> Layer<S> for Warnings {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            if *event.metadata().level() <= Level::WARN {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    #[test]
    fn terminals_open_while_many_others_are_opening() {
        let threads: Vec<_> = (0..16)
            .map(|_| {
                std::thread::spawn(|| {
                    for _ in 0..1000 {
                        open_terminal_pair().expect("a terminal opens");
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("every terminal opened");
        }
    }

    #[tokio::test]
    async fn a_program_that_exits_on_hangup_terminates_without_warnings() {
        let warnings = Warnings::default();
        let _subscriber =
            tracing::subscriber::set_default(tracing_subscriber::registry().with(warnings.clone()));
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "exec sleep 1000"]).env_clear();
        let (_pty, process) = spawn(command, size()).expect("spawns");
        process.terminate().await;
        assert_eq!(warnings.0.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_descriptor_the_daemon_left_inheritable_is_closed_before_the_program_runs() {
        // As another thread's descriptor is for a moment, before it's marked close-on-exec.
        let mut fds = [0; 2];
        // SAFETY: `pipe` writes two descriptors into the array it's given, which has room
        // for them.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "makes a pipe");
        let write = fds[1];
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &format!("[ ! -e /dev/fd/{write} ]")])
            .env_clear();
        let (_pty, mut process) = spawn(command, size()).expect("spawns");
        let status = process.exited().await.expect("the program exits");
        for fd in fds {
            // SAFETY: the test made these descriptors and nothing else uses them.
            unsafe { libc::close(fd) };
        }
        assert_eq!(
            status,
            ExitStatus::Code(0),
            "the program didn't have fd {write}"
        );
    }

    #[tokio::test]
    async fn input_after_everyone_closed_the_terminal_is_dropped() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "exit 0"]).env_clear();
        let (pty, mut process) = spawn(command, size()).expect("spawns");
        process.exited().await.expect("the program exits");
        let mut buf = [0; 1024];
        while pty.read(&mut buf).await.expect("reads") > 0 {}
        assert_eq!(pty.write(b"lost").await.expect("the write is dropped"), 4);
        process.terminate().await;
    }
}
