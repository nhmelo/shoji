//! Decodes arbitrary bytes as a stream of frames, the way the daemon reads a client and a
//! client reads the daemon, and checks that nothing panics and that every message it
//! decodes survives encoding again, in binary and, where it has one, in JSON.
//!
//! The first byte picks how the rest is split into reads; the rest is the stream.

#![no_main]

use libfuzzer_sys::fuzz_target;
use prost::Message;
use serde::Serialize;
use serde::de::DeserializeOwned;
use shoji_protocol::{ClientMessage, DaemonMessage, FrameReader, write_frame};

fuzz_target!(|input: &[u8]| {
    let Some((&chunk, stream)) = input.split_first() else {
        return;
    };
    let chunk = usize::from(chunk).max(1);
    read_all::<ClientMessage>(stream, chunk);
    read_all::<DaemonMessage>(stream, chunk);
});

/// Reads `stream` in reads of `chunk` bytes, checking every message decoded.
fn read_all<M>(stream: &[u8], chunk: usize)
where
    M: Message + Default + PartialEq + Serialize + DeserializeOwned,
{
    let mut reader = FrameReader::new();
    for read in stream.chunks(chunk) {
        reader.push(read);
        loop {
            match reader.next_message::<M>() {
                Ok(Some(message)) => check_round_trip(&message),
                Ok(None) => break,
                Err(shoji_protocol::FrameError::Malformed(_)) => {}
                // The stream is broken for good; a real reader closes the connection.
                Err(shoji_protocol::FrameError::TooLarge { .. }) => return,
            }
        }
    }
}

fn check_round_trip<M>(message: &M)
where
    M: Message + Default + PartialEq + Serialize + DeserializeOwned,
{
    let mut frame = Vec::new();
    write_frame(message, &mut frame).expect("a decoded message fits in a frame again");
    let mut reader = FrameReader::new();
    reader.push(&frame);
    let decoded = reader
        .next_message::<M>()
        .expect("re-encoded message decodes");
    assert!(
        decoded.as_ref() == Some(message),
        "binary round trip changed the message"
    );

    // Messages holding an enum value this build doesn't know have no JSON form; see the
    // crate docs. Every other message must survive JSON unchanged.
    if let Ok(json) = serde_json::to_string(message) {
        let parsed: M = serde_json::from_str(&json).expect("JSON from a message parses");
        assert!(parsed == *message, "JSON round trip changed the message");
    }
}
