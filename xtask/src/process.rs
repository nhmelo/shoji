//! Running external programs as build steps.
//!
//! Every program the build runs goes through [`Invocation`], so they all echo their
//! command line before running and report failures the same way.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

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

    /// Runs the program quietly with `input` as its standard input, and returns its
    /// standard output.
    ///
    /// Standard error still goes to the terminal, so failures explain themselves.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), plus [`Error::Spawn`] if writing the input fails.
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
            .map_err(|source| self.spawn_error(source))?;
        writer
            .join()
            .expect("the stdin writer doesn't panic")
            .map_err(|source| self.spawn_error(source))?;
        if !result.status.success() {
            return Err(Error::CommandFailed {
                command: self.display,
                status: result.status,
            });
        }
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
            program: self.command.get_program().to_string_lossy().into_owned(),
            source,
        }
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
    fn missing_program_is_a_spawn_error() {
        let error = Invocation::new("/nonexistent/tool").run().unwrap_err();
        assert!(matches!(error, Error::Spawn { .. }));
    }
}
