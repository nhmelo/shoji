//! The golden fixtures: one sample of every message, encoded as a frame (`.binpb`) and as
//! JSON (`.json`), in `fixtures/`.
//!
//! These tests check that this crate encodes each sample exactly as the committed files
//! say. The app's tests decode the same files, so the two sides can't drift apart. After
//! a deliberate change to the schema or the samples, regenerate the files with
//! `cargo xtask codegen`, which runs these tests with `SHOJI_WRITE_FIXTURES` set.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use shoji_protocol::{
    Attach, CapturePane, CapturedText, ClientHello, ClientMessage, ClientStats, CreateSession,
    Cursor, CursorPosition, CursorShape, DaemonHello, DaemonMessage, Detach, Done, Error,
    ErrorCode, Event, ExitStatus, FetchRows, FrameReader, GetStats, GridSize, KeyAction, KeyEvent,
    KillPane, KillSession, Latency, ListSessions, Modifiers, PROTOCOL_VERSION, Pane, PaneClosed,
    PaneExited, PaneSpec, PaneStats, Reply, Request, ResizePane, Row, Rows, ScreenRow, ScreenShown,
    ScreenUpdate, SendInput, Session, SessionList, Stats, Style, StyleRun, TitleChanged, Underline,
    client_message, daemon_message, event, exit_status, reply, request, send_input, write_frame,
};

/// A sample message, from one side or the other.
enum Sample {
    Client(ClientMessage),
    Daemon(DaemonMessage),
}

impl Sample {
    fn frame(&self) -> Vec<u8> {
        let mut frame = Vec::new();
        match self {
            Self::Client(message) => write_frame(message, &mut frame),
            Self::Daemon(message) => write_frame(message, &mut frame),
        }
        .expect("samples are small");
        frame
    }

    fn json(&self) -> String {
        let json = match self {
            Self::Client(message) => serde_json::to_string_pretty(message),
            Self::Daemon(message) => serde_json::to_string_pretty(message),
        };
        json.expect("every message has a JSON form") + "\n"
    }

    /// Checks that `frame` and `json` both decode to this sample.
    fn assert_decodes(&self, name: &str, frame: &[u8], json: &str) {
        let mut reader = FrameReader::new();
        reader.push(frame);
        match self {
            Self::Client(message) => {
                let decoded = reader.next_message::<ClientMessage>();
                assert_eq!(
                    decoded.as_ref().ok().and_then(Option::as_ref),
                    Some(message),
                    "{name}"
                );
                let parsed: ClientMessage = serde_json::from_str(json).expect("valid JSON");
                assert_eq!(&parsed, message, "{name}");
            }
            Self::Daemon(message) => {
                let decoded = reader.next_message::<DaemonMessage>();
                assert_eq!(
                    decoded.as_ref().ok().and_then(Option::as_ref),
                    Some(message),
                    "{name}"
                );
                let parsed: DaemonMessage = serde_json::from_str(json).expect("valid JSON");
                assert_eq!(&parsed, message, "{name}");
            }
        }
    }
}

fn request(id: u64, body: request::Body) -> Sample {
    Sample::Client(ClientMessage {
        message: Some(client_message::Message::Request(Request {
            id,
            body: Some(body),
        })),
    })
}

fn reply(request_id: u64, result: reply::Result) -> Sample {
    Sample::Daemon(DaemonMessage {
        message: Some(daemon_message::Message::Reply(Reply {
            request_id,
            result: Some(result),
        })),
    })
}

fn event(event: event::Event) -> Sample {
    Sample::Daemon(DaemonMessage {
        message: Some(daemon_message::Message::Event(Event { event: Some(event) })),
    })
}

fn size(rows: u32, columns: u32) -> GridSize {
    GridSize { rows, columns }
}

fn pane() -> Pane {
    Pane {
        id: 7,
        size: Some(size(24, 80)),
        title: "vim README.md".into(),
        exit_status: None,
        foreground_job: "vim".into(),
        failed: false,
    }
}

fn session() -> Session {
    Session {
        id: 3,
        name: "work".into(),
        panes: vec![pane()],
    }
}

/// An unnamed session whose one pane failed.
fn failed_session() -> Session {
    Session {
        id: 4,
        name: "4".into(),
        panes: vec![Pane {
            id: 9,
            failed: true,
            ..Pane::default()
        }],
    }
}

/// A row of `a日本` then two blank cells, in seven columns: `a` bold red on the default
/// background, then the wide `日` and `本` with a curly blue underline, then blanks.
fn row() -> Row {
    Row {
        text: "a日本".into(),
        cell_text_lengths: vec![1, 3, 0, 3, 0, 0, 0],
        wide_cells: vec![1, 3],
        styles: vec![
            StyleRun {
                cells: 1,
                style: Some(Style {
                    foreground: Some(0xcc_66_66),
                    bold: true,
                    ..Style::default()
                }),
            },
            StyleRun {
                cells: 4,
                style: Some(Style {
                    underline_color: Some(0x00_00_ff),
                    underline: Underline::Curly.into(),
                    ..Style::default()
                }),
            },
            StyleRun {
                cells: 2,
                style: Some(Style::default()),
            },
        ],
    }
}

/// Every sample, by fixture name. Add one for every new message or `oneof` case.
fn samples() -> BTreeMap<&'static str, Sample> {
    [
        hello_samples(),
        control_samples(),
        pane_samples(),
        reply_samples(),
        event_samples(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The handshake.
fn hello_samples() -> Vec<(&'static str, Sample)> {
    vec![
        (
            "client-hello",
            Sample::Client(ClientMessage {
                message: Some(client_message::Message::Hello(ClientHello {
                    version: Some(PROTOCOL_VERSION),
                    build_id: "0.1.0+e70ff51af28a".into(),
                    client_name: "shoji-cli".into(),
                })),
            }),
        ),
        (
            "daemon-hello",
            Sample::Daemon(DaemonMessage {
                message: Some(daemon_message::Message::Hello(DaemonHello {
                    version: Some(PROTOCOL_VERSION),
                    build_id: "0.1.0+e70ff51af28a".into(),
                    refusal: None,
                })),
            }),
        ),
        (
            "daemon-hello-refused",
            Sample::Daemon(DaemonMessage {
                message: Some(daemon_message::Message::Hello(DaemonHello {
                    version: Some(PROTOCOL_VERSION),
                    build_id: "0.1.0+e70ff51af28a".into(),
                    refusal: Some(Error {
                        code: ErrorCode::VersionMismatch.into(),
                        message: "the daemon speaks protocol 1, the client 2".into(),
                        details: [("client_major".into(), "2".into())].into(),
                    }),
                })),
            }),
        ),
    ]
}

/// Requests that create, end or reshape sessions and panes.
fn control_samples() -> Vec<(&'static str, Sample)> {
    use request::Body as B;

    vec![
        (
            "request-list-sessions",
            request(1, B::ListSessions(ListSessions {})),
        ),
        (
            "request-create-session",
            request(
                2,
                B::CreateSession(CreateSession {
                    name: "work".into(),
                    pane: Some(PaneSpec {
                        command: vec!["vim".into(), "README.md".into()],
                        working_directory: "/Users/someone/project".into(),
                        environment: [("EDITOR".into(), "vim".into())].into(),
                    }),
                    size: Some(size(24, 80)),
                }),
            ),
        ),
        (
            "request-kill-session",
            request(3, B::KillSession(KillSession { session_id: 3 })),
        ),
        (
            "request-kill-pane",
            request(4, B::KillPane(KillPane { pane_id: 7 })),
        ),
        (
            "request-resize-pane",
            request(
                5,
                B::ResizePane(ResizePane {
                    pane_id: 7,
                    size: Some(size(50, 200)),
                }),
            ),
        ),
    ]
}

/// Requests about a pane's contents and input.
fn pane_samples() -> Vec<(&'static str, Sample)> {
    use request::Body as B;

    let key = KeyEvent {
        code: "KeyC".into(),
        action: KeyAction::Press.into(),
        modifiers: Some(Modifiers {
            control: true,
            ..Modifiers::default()
        }),
        consumed_modifiers: Some(Modifiers::default()),
        text: String::new(),
        unshifted: "c".into(),
        composing: false,
    };
    let send = |id, input| {
        request(
            id,
            B::SendInput(SendInput {
                pane_id: 7,
                input: Some(input),
            }),
        )
    };

    vec![
        (
            "request-attach",
            request(
                6,
                B::Attach(Attach {
                    pane_id: 7,
                    paced: true,
                }),
            ),
        ),
        (
            "request-detach",
            request(7, B::Detach(Detach { pane_id: 7 })),
        ),
        ("request-send-key", send(8, send_input::Input::Key(key))),
        (
            "request-send-text",
            send(9, send_input::Input::Text("ls -la\r".into())),
        ),
        (
            "request-send-paste",
            send(10, send_input::Input::Paste("echo one\necho two\n".into())),
        ),
        (
            "request-capture-pane",
            request(
                11,
                B::CapturePane(CapturePane {
                    pane_id: 7,
                    scrollback_lines: 200,
                }),
            ),
        ),
        (
            "request-fetch-rows",
            request(
                12,
                B::FetchRows(FetchRows {
                    pane_id: 7,
                    history_generation: 2,
                    first_row: 1_000,
                    count: 100,
                }),
            ),
        ),
        ("request-get-stats", request(13, B::GetStats(GetStats {}))),
        (
            "request-screen-shown",
            request(14, B::ScreenShown(ScreenShown { pane_id: 7 })),
        ),
    ]
}

/// A reply of every kind.
fn reply_samples() -> Vec<(&'static str, Sample)> {
    use reply::Result as R;

    vec![
        (
            "reply-error",
            reply(
                4,
                R::Error(Error {
                    code: ErrorCode::PaneNotFound.into(),
                    message: "pane 9 not found".into(),
                    details: [("pane".into(), "9".into())].into(),
                }),
            ),
        ),
        (
            "reply-error-unsupported",
            reply(
                6,
                R::Error(Error {
                    code: ErrorCode::Unsupported.into(),
                    message: "this daemon doesn't support that request".into(),
                    details: [].into(),
                }),
            ),
        ),
        (
            "reply-error-name-taken",
            reply(
                7,
                R::Error(Error {
                    code: ErrorCode::NameTaken.into(),
                    message: "a session named \"work\" already exists".into(),
                    details: [("name".into(), "work".into())].into(),
                }),
            ),
        ),
        ("reply-done", reply(5, R::Done(Done {}))),
        (
            "reply-sessions",
            reply(
                1,
                R::Sessions(SessionList {
                    sessions: vec![session(), failed_session()],
                }),
            ),
        ),
        ("reply-session", reply(2, R::Session(session()))),
        (
            "reply-captured-text",
            reply(
                11,
                R::CapturedText(CapturedText {
                    text: "$ ls\nREADME.md  src\n$".into(),
                }),
            ),
        ),
        (
            "reply-rows",
            reply(
                12,
                R::Rows(Rows {
                    history_generation: 2,
                    first_row: 1_000,
                    rows: vec![row()],
                }),
            ),
        ),
        (
            "reply-stats",
            reply(
                13,
                R::Stats(Stats {
                    panes: vec![PaneStats {
                        pane_id: 7,
                        output_bytes: 1_048_576,
                        input_bytes: 312,
                        input_latency: Some(Latency {
                            count: 40,
                            p50_nanos: 18_000,
                            p99_nanos: 52_000,
                            max_nanos: 61_250,
                        }),
                    }],
                    clients: vec![ClientStats {
                        connection: 3,
                        client_name: "shoji-app".into(),
                        screen_updates: 950,
                        output_latency: Some(Latency {
                            count: 950,
                            p50_nanos: 96_000,
                            p99_nanos: 288_000,
                            max_nanos: 1_210_000,
                        }),
                    }],
                }),
            ),
        ),
    ]
}

/// An event of every kind.
fn event_samples() -> Vec<(&'static str, Sample)> {
    vec![
        (
            "event-screen-update",
            event(event::Event::ScreenUpdate(ScreenUpdate {
                pane_id: 7,
                size: Some(size(24, 7)),
                rows: vec![ScreenRow {
                    index: 3,
                    row: Some(row()),
                }],
                cursor: Some(Cursor {
                    position: Some(CursorPosition { row: 3, column: 5 }),
                    visible: true,
                    blinking: true,
                    shape: CursorShape::Bar.into(),
                }),
                top_row: 1_200,
                oldest_row: 40,
                history_generation: 2,
            })),
        ),
        (
            "event-title-changed",
            event(event::Event::TitleChanged(TitleChanged {
                pane_id: 7,
                title: "vim README.md".into(),
            })),
        ),
        (
            "event-pane-exited",
            event(event::Event::PaneExited(PaneExited {
                pane_id: 7,
                status: Some(ExitStatus {
                    status: Some(exit_status::Status::Code(1)),
                }),
            })),
        ),
        (
            "event-pane-closed",
            event(event::Event::PaneClosed(PaneClosed {
                pane_id: 9,
                failed: true,
            })),
        ),
        (
            "event-pane-killed",
            event(event::Event::PaneExited(PaneExited {
                pane_id: 7,
                status: Some(ExitStatus {
                    status: Some(exit_status::Status::Signal(15)),
                }),
            })),
        ),
    ]
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Writes every fixture into the directory `SHOJI_WRITE_FIXTURES` names (used by
/// `cargo xtask codegen`), replacing what's there.
#[test]
fn write_fixtures_when_asked() {
    let Some(dir) = std::env::var_os("SHOJI_WRITE_FIXTURES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("the fixtures directory can be replaced");
    }
    fs::create_dir_all(&dir).expect("the fixtures directory can be created");
    for (name, sample) in samples() {
        fs::write(dir.join(format!("{name}.binpb")), sample.frame()).expect("writable");
        fs::write(dir.join(format!("{name}.json")), sample.json()).expect("writable");
    }
}

#[test]
fn committed_fixtures_match_the_samples() {
    if std::env::var_os("SHOJI_WRITE_FIXTURES").is_some() {
        return;
    }
    let samples = samples();
    let dir = fixtures_dir();
    let committed: BTreeSet<String> = fs::read_dir(&dir)
        .expect("fixtures/ exists; run `cargo xtask codegen`")
        .map(|entry| {
            entry
                .expect("readable")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let expected: BTreeSet<String> = samples
        .keys()
        .flat_map(|name| [format!("{name}.binpb"), format!("{name}.json")])
        .collect();
    assert_eq!(
        committed, expected,
        "run `cargo xtask codegen` to update fixtures/"
    );

    for (name, sample) in &samples {
        let frame = fs::read(dir.join(format!("{name}.binpb"))).expect("readable");
        let json = fs::read_to_string(dir.join(format!("{name}.json"))).expect("readable");
        assert!(
            frame == sample.frame() && json == sample.json(),
            "fixtures/{name} is out of date; run `cargo xtask codegen`"
        );
        sample.assert_decodes(name, &frame, &json);
    }
}
