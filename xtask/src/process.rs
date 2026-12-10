//! Running external programs as build steps.
//!
//! Every program the build runs goes through [`Invocation`], so they all echo their
//! command line before running and report failures the same way.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};

use crate::Error;
use crate::output;

/// One run of an external program.
pub(crate) struct Invocation {
    command: Command,
    /// The command line as the user would type it, for echoing and error messages.
    display: String,
}

impl Invocation {
    /// Prepares to run `program`, found on `PATH` unless it's a path.
    pub(crate) fn new(program: impl AsRef<OsStr>) -> Self {
        let program = program.as_ref();
        Self {
            command: Command::new(program),
            display: quoted(program),
        }
    }

    /// Appends one argument.
    pub(crate) fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        let arg = arg.as_ref();
        self.display.push(' ');
        self.display.push_str(&quoted(arg));
        self.command.arg(arg);
        self
    }

    /// Appends several arguments.
    pub(crate) fn args<I>(self, args: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<OsStr>,
    {
        args.into_iter().fold(self, Self::arg)
    }

    /// Sets an environment variable for the program, on top of the inherited environment.
    pub(crate) fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
        self.command.env(key, value);
        self
    }

    /// Runs the program in `dir` instead of the current directory.
    pub(crate) fn current_dir(mut self, dir: &Path) -> Self {
        self.command.current_dir(dir);
        self
    }

    /// Echoes the command line, then runs the program with its output going to the terminal.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Spawn`] if it can't start, and [`Error::CommandFailed`] if it
    /// exits unsuccessfully.
    pub(crate) fn run(mut self) -> Result<(), Error> {
        output::command(&self.display);
        let status = self
            .command
            .status()
            .map_err(|source| self.spawn_error(source))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error::CommandFailed {
                command: self.display,
                status,
            })
        }
    }

    /// Like [`run`](Self::run), but stops the program if it's still running after `limit`.
    ///
    /// A hung program would otherwise stall the build with no output. Stopping it
    /// interrupts it first, as Ctrl-C does, so it can take its own child processes
    /// down. A program that ignores that for [`INTERRUPT_GRACE`] is killed, but any
    /// children it has are not.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), plus [`Error::TimedOut`] if the limit passes.
    pub(crate) fn run_within(mut self, limit: Duration) -> Result<(), Error> {
        output::command(&self.display);
        let mut child = self
            .command
            .spawn()
            .map_err(|source| self.spawn_error(source))?;
        let finished = wait_until(&mut child, Instant::now() + limit)
            .map_err(|source| self.supervise_error("wait for", source))?;
        let Some(status) = finished else {
            self.stop(&mut child)?;
            return Err(Error::TimedOut {
                command: self.display,
                limit,
            });
        };
        if status.success() {
            Ok(())
        } else {
            Err(Error::CommandFailed {
                command: self.display,
                status,
            })
        }
    }

    /// Interrupts `child`, then kills it if it hasn't exited after [`INTERRUPT_GRACE`].
    fn stop(&self, child: &mut Child) -> Result<(), Error> {
        let pid = Pid::from_child(child);
        // It may exit between the last poll and now; then there's nothing to interrupt.
        if let Err(errno) = rustix::process::kill_process(pid, Signal::INT)
            && errno != rustix::io::Errno::SRCH
        {
            return Err(self.supervise_error("stop", errno.into()));
        }
        let exited = wait_until(child, Instant::now() + INTERRUPT_GRACE)
            .map_err(|source| self.supervise_error("stop", source))?;
        if exited.is_none() {
            child
                .kill()
                .map_err(|source| self.supervise_error("stop", source))?;
            child
                .wait()
                .map_err(|source| self.supervise_error("stop", source))?;
        }
        Ok(())
    }

    /// Runs the program quietly with `input` as its standard input, and returns its
    /// standard output.
    ///
    /// Standard error still goes to the terminal, so failures explain themselves.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), plus [`Error::Supervise`] if waiting for the program or
    /// writing its input fails while it succeeds.
    pub(crate) fn exchange(mut self, input: &[u8]) -> Result<Vec<u8>, Error> {
        let mut child = self
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|source| self.spawn_error(source))?;
        let mut stdin = child.stdin.take().expect("stdin was piped");
        // Write from another thread: a program that writes output before it has read all
        // its input would otherwise deadlock against us.
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let result = child
            .wait_with_output()
            .map_err(|source| self.supervise_error("wait for", source))?;
        let written = writer.join().expect("the stdin writer doesn't panic");
        // A program that fails without reading its input breaks the pipe; its failure
        // is the news, not the broken pipe.
        if !result.status.success() {
            return Err(Error::CommandFailed {
                command: self.display,
                status: result.status,
            });
        }
        written.map_err(|source| self.supervise_error("write input to", source))?;
        Ok(result.stdout)
    }

    /// Runs the program quietly and returns its standard output, trimmed.
    ///
    /// Standard error still goes to the terminal, so failures explain themselves.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), plus [`Error::UnexpectedOutput`] if the output isn't UTF-8.
    pub(crate) fn read(mut self) -> Result<String, Error> {
        let result = self
            .command
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|source| self.spawn_error(source))?;
        if !result.status.success() {
            return Err(Error::CommandFailed {
                command: self.display,
                status: result.status,
            });
        }
        match String::from_utf8(result.stdout) {
            Ok(stdout) => Ok(stdout.trim().to_owned()),
            Err(_) => Err(Error::UnexpectedOutput {
                command: self.display,
                detail: "output is not UTF-8".into(),
            }),
        }
    }

    fn spawn_error(&self, source: std::io::Error) -> Error {
        Error::Spawn {
            program: self.program(),
            source,
        }
    }

    fn supervise_error(&self, action: &'static str, source: std::io::Error) -> Error {
        Error::Supervise {
            program: self.program(),
            action,
            source,
        }
    }

    fn program(&self) -> String {
        self.command.get_program().to_string_lossy().into_owned()
    }
}

/// How long a program [`Invocation::run_within`] interrupts has to exit before it's killed.
const INTERRUPT_GRACE: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(10)
};

/// Waits for `child` to exit, giving up at `deadline`.
///
/// Returns how it exited, or `None` if it's still running at the deadline.
fn wait_until(child: &mut Child, deadline: Instant) -> std::io::Result<Option<ExitStatus>> {
    const POLL_INTERVAL: Duration = Duration::from_millis(50);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        thread::sleep(POLL_INTERVAL.min(deadline - now));
    }
}

/// Renders an argument for display, quoting it if it contains spaces.
fn quoted(arg: &OsStr) -> String {
    let text = arg.to_string_lossy();
    if text.contains(' ') {
        format!("'{text}'")
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_quotes_arguments_with_spaces() {
        let invocation = Invocation::new("open")
            .arg("target/shoji Dev.app")
            .arg("--fresh");
        assert_eq!(invocation.display, "open 'target/shoji Dev.app' --fresh");
    }

    #[test]
    fn read_returns_trimmed_output() {
        let output = Invocation::new("/bin/echo")
            .arg("  hello  ")
            .read()
            .unwrap();
        assert_eq!(output, "hello");
    }

    #[test]
    fn failing_program_reports_its_command_line() {
        let error = Invocation::new("/usr/bin/false").read().unwrap_err();
        assert!(matches!(
            error,
            Error::CommandFailed { ref command, .. } if command == "/usr/bin/false"
        ));
    }

    #[test]
    fn run_within_lets_a_quick_program_finish() {
        Invocation::new("/usr/bin/true")
            .run_within(Duration::from_secs(10))
            .unwrap();
    }

    #[test]
    fn run_within_stops_a_program_that_outlives_its_limit() {
        let started = Instant::now();
        let error = Invocation::new("/bin/sleep")
            .arg("60")
            .run_within(Duration::from_millis(200))
            .unwrap_err();
        assert!(matches!(error, Error::TimedOut { ref command, .. } if command == "/bin/sleep 60"));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "an interrupted program stops without waiting out the grace period"
        );
    }

    #[test]
    fn run_within_kills_a_program_that_ignores_interrupts() {
        let started = Instant::now();
        let error = Invocation::new("/bin/sh")
            .args(["-c", "trap '' INT; exec sleep 60"])
            .run_within(Duration::from_millis(200))
            .unwrap_err();
        assert!(matches!(error, Error::TimedOut { .. }));
        assert!(started.elapsed() < INTERRUPT_GRACE + Duration::from_secs(5));
    }

    #[test]
    fn run_within_reports_a_failure_as_a_failure() {
        let error = Invocation::new("/usr/bin/false")
            .run_within(Duration::from_secs(10))
            .unwrap_err();
        assert!(matches!(error, Error::CommandFailed { .. }));
    }

    #[test]
    fn exchange_reports_a_program_that_fails_without_reading_its_input_as_failed() {
        // Far more than a pipe holds, so writing it breaks the pipe once the program exits.
        let input = vec![b'x'; 1 << 20];
        let error = Invocation::new("/bin/sh")
            .args(["-c", "exit 3"])
            .exchange(&input)
            .unwrap_err();
        assert!(matches!(error, Error::CommandFailed { .. }), "{error:?}");
    }

    #[test]
    fn missing_program_is_a_spawn_error() {
        let error = Invocation::new("/nonexistent/tool").run().unwrap_err();
        assert!(matches!(error, Error::Spawn { .. }));
    }
}
