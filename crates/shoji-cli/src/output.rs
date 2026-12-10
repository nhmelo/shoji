//! What the CLI shows the user: a command's result on standard output, and why it
//! failed on standard error. Nothing else in the CLI prints; diagnostics go through
//! `tracing`.

use std::fmt::Write as _;
use std::io::{self, Write as _};

use shoji_protocol::{Latency, Pane, Session, Stats, exit_status, reply};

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
            reply::Result::Stats(stats) => serde_json::to_string_pretty(stats),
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
            reply::Result::Stats(stats) => stats_tables(stats),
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
    let rows = sessions.iter().flat_map(|session| {
        session.panes.iter().map(|pane| {
            [
                session.id.to_string(),
                session.name.clone(),
                pane.id.to_string(),
                size(pane),
                status(pane),
                pane.title.clone(),
            ]
        })
    });
    table(["SESSION", "NAME", "PANE", "SIZE", "STATUS", "TITLE"], rows)
}

/// A table of the panes' counters and one of the clients', each with a row per pane or
/// client, separated by a blank line. A table with no rows is left out.
fn stats_tables(stats: &Stats) -> String {
    let panes = stats.panes.iter().map(|pane| {
        let [count, p50, p99, max] = latency(pane.input_latency);
        [
            pane.pane_id.to_string(),
            bytes(pane.output_bytes),
            bytes(pane.input_bytes),
            count,
            p50,
            p99,
            max,
        ]
    });
    let panes = table(
        [
            "PANE",
            "OUTPUT",
            "INPUT",
            "INPUTS",
            "INPUT P50",
            "INPUT P99",
            "INPUT MAX",
        ],
        panes,
    );
    let clients = stats.clients.iter().map(|client| {
        let [_, p50, p99, max] = latency(client.output_latency);
        [
            client.connection.to_string(),
            client.client_name.clone(),
            client.screen_updates.to_string(),
            p50,
            p99,
            max,
        ]
    });
    let clients = table(
        [
            "CLIENT",
            "NAME",
            "UPDATES",
            "OUTPUT P50",
            "OUTPUT P99",
            "OUTPUT MAX",
        ],
        clients,
    );
    [panes, clients]
        .into_iter()
        .filter(|table| !table.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `rows` laid out in columns under `header`, two spaces apart; nothing when there are
/// no rows.
fn table<const COLUMNS: usize>(
    header: [&str; COLUMNS],
    rows: impl IntoIterator<Item = [String; COLUMNS]>,
) -> String {
    let rows: Vec<[String; COLUMNS]> = std::iter::once(header.map(String::from))
        .chain(rows)
        .collect();
    if rows.len() == 1 {
        return String::new();
    }
    let mut widths = [0; COLUMNS];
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

/// A latency's count, p50, p99 and maximum; the last three are "-" if nothing was
/// counted.
fn latency(latency: Option<Latency>) -> [String; 4] {
    let latency = latency.unwrap_or_default();
    if latency.count == 0 {
        return ["0", "-", "-", "-"].map(String::from);
    }
    [
        latency.count.to_string(),
        duration(latency.p50_nanos),
        duration(latency.p99_nanos),
        duration(latency.max_nanos),
    ]
}

/// A duration in the largest unit it has at least one of, to about three digits.
fn duration(nanos: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1_000_000_000, "s"), (1_000_000, "ms"), (1_000, "µs")];
    UNITS.iter().find(|&&(size, _)| nanos >= size).map_or_else(
        || format!("{nanos} ns"),
        |&(size, unit)| scaled(nanos, size, unit),
    )
}

/// A byte count in the largest binary unit it has at least one of, to about three
/// digits.
fn bytes(count: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")];
    UNITS.iter().find(|&&(size, _)| count >= size).map_or_else(
        || format!("{count} B"),
        |&(size, unit)| scaled(count, size, unit),
    )
}

/// `value` in units of `size`: with one decimal below ten, whole above.
fn scaled(value: u64, size: u64, unit: &str) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "shown to about three digits, far coarser than f64"
    )]
    let scaled = value as f64 / size as f64;
    if scaled < 10.0 {
        format!("{scaled:.1} {unit}")
    } else {
        format!("{scaled:.0} {unit}")
    }
}

fn size(pane: &Pane) -> String {
    pane.size.map_or_else(String::new, |size| {
        format!("{}x{}", size.columns, size.rows)
    })
}

/// How the pane's program is doing: "running", followed by the job in the foreground
/// if the program started one, how it ended, or "failed" if the pane did.
fn status(pane: &Pane) -> String {
    if pane.failed {
        return "failed".to_owned();
    }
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
    use shoji_protocol::{ClientStats, ExitStatus, GridSize, PaneStats};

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
            failed: false,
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
                panes: vec![
                    pane(3, Some(exit_status::Status::Signal(9))),
                    Pane {
                        size: None,
                        failed: true,
                        ..pane(4, None)
                    },
                ],
            },
        ];
        insta::assert_snapshot!(sessions_table(&sessions), @r"
        SESSION  NAME          PANE  SIZE   STATUS       TITLE
        1        work          1     80x24  running vim  vim notes.md
        1        work          2     80x24  exited 0
        12       build server  3     80x24  signal 9
        12       build server  4            failed
        ");
    }

    #[test]
    fn stats_have_a_table_for_panes_and_one_for_clients() {
        let stats = Stats {
            panes: vec![
                PaneStats {
                    pane_id: 1,
                    output_bytes: 1_572_864,
                    input_bytes: 312,
                    input_latency: Some(Latency {
                        count: 40,
                        p50_nanos: 18_250,
                        p99_nanos: 52_000,
                        max_nanos: 61_250,
                    }),
                },
                PaneStats {
                    pane_id: 4,
                    output_bytes: 0,
                    input_bytes: 0,
                    input_latency: Some(Latency::default()),
                },
            ],
            clients: vec![
                ClientStats {
                    connection: 3,
                    client_name: "shoji-app".into(),
                    screen_updates: 950,
                    output_latency: Some(Latency {
                        count: 949,
                        p50_nanos: 96_000,
                        p99_nanos: 2_880_000,
                        max_nanos: 1_210_000_000,
                    }),
                },
                ClientStats {
                    connection: 7,
                    client_name: "shoji-cli".into(),
                    screen_updates: 0,
                    output_latency: None,
                },
            ],
        };
        insta::assert_snapshot!(stats_tables(&stats), @r"
        PANE  OUTPUT   INPUT  INPUTS  INPUT P50  INPUT P99  INPUT MAX
        1     1.5 MiB  312 B  40      18 µs      52 µs      61 µs
        4     0 B      0 B    0       -          -          -

        CLIENT  NAME       UPDATES  OUTPUT P50  OUTPUT P99  OUTPUT MAX
        3       shoji-app  950      96 µs       2.9 ms      1.2 s
        7       shoji-cli  0        -           -           -
        ");
    }

    #[test]
    fn small_durations_and_sizes_keep_their_unit() {
        assert_eq!(duration(850), "850 ns");
        assert_eq!(duration(4_250), "4.2 µs");
        assert_eq!(bytes(1_023), "1023 B");
        assert_eq!(bytes(1_024), "1.0 KiB");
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
