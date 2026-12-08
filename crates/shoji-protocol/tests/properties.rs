//! Properties of encoding and framing that hold for any message and any byte stream.

use proptest::prelude::*;
use prost::Message;
use shoji_protocol::{
    ClientMessage, DaemonMessage, FrameReader, GridSize, KeyEvent, Modifiers, Request, Row,
    ScreenRow, ScreenUpdate, SendInput, Style, StyleRun, client_message, daemon_message, event,
    request, send_input, write_frame,
};

fn modifiers() -> impl Strategy<Value = Modifiers> {
    any::<[bool; 6]>().prop_map(|[shift, control, option, command, caps_lock, num_lock]| {
        Modifiers {
            shift,
            control,
            option,
            command,
            caps_lock,
            num_lock,
        }
    })
}

fn input() -> impl Strategy<Value = send_input::Input> {
    prop_oneof![
        (".{0,8}", 0..3_i32, modifiers(), ".{0,4}", any::<bool>()).prop_map(
            |(code, action, modifiers, text, composing)| send_input::Input::Key(KeyEvent {
                code,
                action,
                modifiers: Some(modifiers),
                consumed_modifiers: None,
                text,
                unshifted: String::new(),
                composing,
            })
        ),
        ".{0,64}".prop_map(send_input::Input::Text),
        ".{0,64}".prop_map(send_input::Input::Paste),
    ]
}

fn client_message() -> impl Strategy<Value = ClientMessage> {
    (any::<u64>(), any::<u64>(), input()).prop_map(|(id, pane_id, input)| ClientMessage {
        message: Some(client_message::Message::Request(Request {
            id,
            body: Some(request::Body::SendInput(SendInput {
                pane_id,
                input: Some(input),
            })),
        })),
    })
}

fn row() -> impl Strategy<Value = Row> {
    (
        ".{0,40}",
        prop::collection::vec(0_u32..5, 0..40),
        prop::collection::vec(any::<u32>(), 0..4),
        prop::collection::vec(
            (
                1_u32..40,
                prop::option::of(0_u32..0x100_0000),
                any::<bool>(),
            ),
            0..6,
        ),
    )
        .prop_map(|(text, cell_text_lengths, wide_cells, runs)| Row {
            text,
            cell_text_lengths,
            wide_cells,
            styles: runs
                .into_iter()
                .map(|(cells, foreground, bold)| StyleRun {
                    cells,
                    style: Some(Style {
                        foreground,
                        bold,
                        ..Style::default()
                    }),
                })
                .collect(),
        })
}

fn daemon_message() -> impl Strategy<Value = DaemonMessage> {
    (
        any::<u64>(),
        1_u32..500,
        1_u32..500,
        prop::collection::vec((any::<u32>(), row()), 0..8),
        any::<u64>(),
    )
        .prop_map(
            |(pane_id, rows, columns, screen_rows, top_row)| DaemonMessage {
                message: Some(daemon_message::Message::Event(shoji_protocol::Event {
                    event: Some(event::Event::ScreenUpdate(ScreenUpdate {
                        pane_id,
                        size: Some(GridSize { rows, columns }),
                        rows: screen_rows
                            .into_iter()
                            .map(|(index, row)| ScreenRow {
                                index,
                                row: Some(row),
                            })
                            .collect(),
                        cursor: None,
                        top_row,
                        oldest_row: 0,
                        history_generation: 1,
                    })),
                })),
            },
        )
}

/// Frames `messages` into one stream, splits it at `cuts`, and reads it back.
fn reread<M: Message + Default>(messages: &[M], cuts: &[usize]) -> Vec<M> {
    let mut stream = Vec::new();
    for message in messages {
        write_frame(message, &mut stream).expect("generated messages are small");
    }
    let mut cuts: Vec<usize> = cuts.iter().map(|cut| cut % (stream.len() + 1)).collect();
    cuts.push(0);
    cuts.push(stream.len());
    cuts.sort_unstable();
    let mut reader = FrameReader::new();
    let mut received = Vec::new();
    for pair in cuts.windows(2) {
        reader.push(&stream[pair[0]..pair[1]]);
        while let Some(message) = reader.next_message().expect("valid frames") {
            received.push(message);
        }
    }
    received
}

proptest! {
    #[test]
    fn client_messages_survive_framing_however_the_stream_is_split(
        messages in prop::collection::vec(client_message(), 0..8),
        cuts in prop::collection::vec(any::<usize>(), 0..16),
    ) {
        prop_assert_eq!(reread(&messages, &cuts), messages);
    }

    #[test]
    fn daemon_messages_survive_framing_however_the_stream_is_split(
        messages in prop::collection::vec(daemon_message(), 0..4),
        cuts in prop::collection::vec(any::<usize>(), 0..16),
    ) {
        prop_assert_eq!(reread(&messages, &cuts), messages);
    }

    #[test]
    fn messages_survive_json(client in client_message(), daemon in daemon_message()) {
        let json = serde_json::to_string(&client).expect("serializable");
        prop_assert_eq!(serde_json::from_str::<ClientMessage>(&json).expect("parses"), client);
        let json = serde_json::to_string(&daemon).expect("serializable");
        prop_assert_eq!(serde_json::from_str::<DaemonMessage>(&json).expect("parses"), daemon);
    }

    /// Whatever a peer sends, reading it never panics.
    #[test]
    fn reading_arbitrary_bytes_never_panics(
        chunks in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..64), 0..16),
    ) {
        let mut reader = FrameReader::new();
        for chunk in &chunks {
            reader.push(chunk);
            while let Ok(Some(_)) = reader.next_message::<ClientMessage>() {}
        }
    }
}
