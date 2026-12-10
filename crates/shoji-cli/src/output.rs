//! What the CLI shows the user: a command's result on standard output, and why it
//! failed on standard error. Nothing else in the CLI prints; diagnostics go through
//! `tracing`.

use std::fmt::Write as _;
use std::io::{self, Write as _};

use shoji_protocol::{Pane, Session, exit_status, reply};

use crate::error::Error;

/// Prints a command's result: as JSON, or for people.
///
/// # Errors
///
/// Fails if the result has no JSON form, the daemon answered with something no
/// command asks for, or standard output can't be written.
pub(crate) fn result(json: bool, result: &reply::Result) -> Result<(), Error> {
    let text = if json {
        let mut text = match result {
            reply::Result::Done(done) => serde_json::to_string_pretty(done),
            reply::Result::Sessions(sessions) => serde_json::to_string_pretty(sessions),
            reply::Result::Session(session) => serde_json::to_string_pretty(session),
            reply::Result::CapturedText(captured) => serde_json::to_string_pretty(captured),
            reply::Result::Error(_) | reply::Result::Rows(_) => return Err(unasked(result)),
        }?;
        text.push('\n');
        text
    } else {
        match result {
            reply::Result::Done(_) => String::new(),
            reply::Result::Sessions(list) => sessions_table(&list.sessions),
            reply::Result::Session(session) => sessions_table(std::slice::from_ref(session)),
            reply::Result::CapturedText(captured) => lines(&captured.text),
            reply::Result::Error(_) | reply::Result::Rows(_) => return Err(unasked(result)),
        }
    };
    match io::stdout().lock().write_all(text.as_bytes()) {
        // A reader that stopped early, such as `head`, already has what it wanted.
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(Error::Io(error)),
        _ => Ok(()),
    }
}

/// Prints why a command failed: as JSON (the protocol's `Error`), or as a sentence.
pub(crate) fn failure(json: bool, error: Error) {
    let text = if json {
        let error = error.into_wire();
        serde_json::to_string_pretty(&error).unwrap_or_else(|_| {
            // Only an unknown error code has no JSON form; the message still helps.
            format!("{{\"message\": {:?}}}", error.message)
        })
    } else {
        format!("shoji: {error}")
    };
    // Nowhere is left to report a failure to write a failure.
    let _ = writeln!(io::stderr().lock(), "{text}");
}

fn unasked(result: &reply::Result) -> Error {
    Error::Protocol(format!("a reply no command asks for: {result:?}"))
}

/// Text that ends with a newline unless it's empty, so the shell prompt that follows
/// starts on a line of its own.
fn lines(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_owned()
    } else {
        format!("{text}\n")
    }
}

/// A table with a row per pane, headed by the column names; nothing when there are no
/// sessions.
fn sessions_table(sessions: &[Session]) -> String {
    const HEADER: [&str; 6] = ["SESSION", "NAME", "PANE", "SIZE", "STATUS", "TITLE"];
    let mut rows = vec![HEADER.map(String::from)];
    for session in sessions {
        for pane in &session.panes {
            rows.push([
                session.id.to_string(),
                session.name.clone(),
                pane.id.to_string(),
                size(pane),
                status(pane),
                pane.title.clone(),
            ]);
        }
    }
    if rows.len() == 1 {
        return String::new();
    }
    let mut widths = [0; HEADER.len()];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut table = String::new();
    for row in &rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            let _ = write!(line, "{cell:width$}  ");
        }
        table.push_str(line.trim_end());
        table.push('\n');
    }
    table
}

fn size(pane: &Pane) -> String {
    pane.size.map_or_else(String::new, |size| {
        format!("{}x{}", size.columns, size.rows)
    })
}

/// How the pane's program is doing: "running", followed by the job in the foreground
/// if the program started one, or how it ended.
fn status(pane: &Pane) -> String {
    match pane.exit_status.and_then(|exit| exit.status) {
        None if pane.foreground_job.is_empty() => "running".to_owned(),
        None => format!("running {}", pane.foreground_job),
        Some(exit_status::Status::Code(code)) => format!("exited {code}"),
        Some(exit_status::Status::Signal(signal)) => format!("signal {signal}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shoji_protocol::{ExitStatus, GridSize};

    fn pane(id: u64, exit: Option<exit_status::Status>) -> Pane {
        Pane {
            id,
            size: Some(GridSize {
                rows: 24,
                columns: 80,
            }),
            title: String::new(),
            exit_status: exit.map(|status| ExitStatus {
                status: Some(status),
            }),
            foreground_job: String::new(),
        }
    }

    #[test]
    fn the_table_has_a_row_per_pane() {
        let sessions = [
            Session {
                id: 1,
                name: "work".into(),
                panes: vec![
                    Pane {
                        title: "vim notes.md".into(),
                        foreground_job: "vim".into(),
                        ..pane(1, None)
                    },
                    pane(2, Some(exit_status::Status::Code(0))),
                ],
            },
            Session {
                id: 12,
                name: "build server".into(),
                panes: vec![pane(3, Some(exit_status::Status::Signal(9)))],
            },
        ];
        insta::assert_snapshot!(sessions_table(&sessions), @r"
        SESSION  NAME          PANE  SIZE   STATUS       TITLE
        1        work          1     80x24  running vim  vim notes.md
        1        work          2     80x24  exited 0
        12       build server  3     80x24  signal 9
        ");
    }

    #[test]
    fn no_sessions_print_nothing() {
        assert_eq!(sessions_table(&[]), "");
    }

    #[test]
    fn captured_text_ends_its_last_line() {
        assert_eq!(lines("a\nb"), "a\nb\n");
        assert_eq!(lines("a\n"), "a\n");
        assert_eq!(lines(""), "");
    }
}
