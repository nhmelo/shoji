//! Frames: how messages are delimited on the socket.
//!
//! A frame is the message's encoded length as a 4-byte big-endian unsigned integer,
//! followed by the encoded message.

use prost::Message;

/// The largest message, in bytes, either side sends or accepts.
///
/// A full screen update of a 100×400 pane is about 100 KB, so this leaves ample room
/// while bounding what a broken or hostile peer can make the other side buffer.
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// The largest body of a reply or an event, in bytes, that still fits in a frame once
/// wrapped: the envelope around it (field tags, lengths, a request id) adds a few dozen
/// bytes at most. A sender that can shorten what it sends, such as by sending fewer rows,
/// keeps the body within this.
pub const MAX_BODY_BYTES: usize = MAX_FRAME_BYTES - 64;

/// The length prefix.
const PREFIX_BYTES: usize = 4;

/// A message too large to fit in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a {len}-byte message exceeds the {MAX_FRAME_BYTES}-byte frame limit")]
pub struct FrameTooLarge {
    /// The message's encoded length.
    pub len: usize,
}

/// Appends `message` to `out` as one frame.
///
/// # Errors
///
/// Returns [`FrameTooLarge`], appending nothing, if the message is larger than
/// [`MAX_FRAME_BYTES`].
pub fn write_frame(message: &impl Message, out: &mut Vec<u8>) -> Result<(), FrameTooLarge> {
    let len = message.encoded_len();
    let prefix = u32::try_from(len)
        .ok()
        .filter(|_| len <= MAX_FRAME_BYTES)
        .ok_or(FrameTooLarge { len })?;
    out.reserve(PREFIX_BYTES + len);
    out.extend_from_slice(&prefix.to_be_bytes());
    // Encoding fails only when the buffer can't grow to fit, and a Vec always can.
    let _ = message.encode(out);
    Ok(())
}

/// Why a frame couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// The peer announced a frame larger than [`MAX_FRAME_BYTES`]. Nothing after it can
    /// be trusted: close the connection.
    #[error("the peer announced a {len}-byte frame, over the {MAX_FRAME_BYTES}-byte limit")]
    TooLarge {
        /// The announced length.
        len: usize,
    },
    /// A complete frame didn't hold a valid message. The frame has been skipped, so the
    /// stream can go on with the next one.
    #[error("a frame didn't hold a valid message: {0}")]
    Malformed(#[from] prost::DecodeError),
}

/// Splits the bytes read from a socket into frames, and decodes their messages.
///
/// It doesn't do any I/O: [`FrameReader::push`] what you read, then call
/// [`FrameReader::next_message`] until it returns `Ok(None)`. Between those calls it holds
/// at most one incomplete frame, so its memory stays bounded by [`MAX_FRAME_BYTES`] plus
/// one read.
#[derive(Debug, Default)]
pub struct FrameReader {
    buffer: Vec<u8>,
    /// Where the next frame starts in `buffer`. Bytes before it have been decoded and are
    /// dropped on the next push, so decoding many frames from one read stays linear.
    start: usize,
}

impl FrameReader {
    /// A reader that has seen no bytes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds bytes read from the socket.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.drain(..self.start);
        self.start = 0;
        self.buffer.extend_from_slice(bytes);
    }

    /// Decodes the next message, or returns `Ok(None)` if no complete frame has arrived.
    ///
    /// # Errors
    ///
    /// Returns [`FrameError::TooLarge`] when the next frame announces more than
    /// [`MAX_FRAME_BYTES`], and on every call after that. Returns
    /// [`FrameError::Malformed`] when a frame doesn't hold an `M`; the next call reads the
    /// frame after it.
    pub fn next_message<M: Message + Default>(&mut self) -> Result<Option<M>, FrameError> {
        let pending = &self.buffer[self.start..];
        let Some(prefix) = pending.first_chunk::<PREFIX_BYTES>() else {
            return Ok(None);
        };
        let len = usize::try_from(u32::from_be_bytes(*prefix)).unwrap_or(usize::MAX);
        if len > MAX_FRAME_BYTES {
            return Err(FrameError::TooLarge { len });
        }
        let Some(body) = pending.get(PREFIX_BYTES..PREFIX_BYTES + len) else {
            return Ok(None);
        };
        let message = M::decode(body);
        self.start += PREFIX_BYTES + len;
        Ok(Some(message?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientHello, ProtocolVersion};

    fn hello(client_name: &str) -> ClientHello {
        ClientHello {
            version: Some(ProtocolVersion { major: 1, minor: 0 }),
            build_id: "0.1.0+test".into(),
            client_name: client_name.into(),
        }
    }

    fn frame(message: &impl Message) -> Vec<u8> {
        let mut out = Vec::new();
        write_frame(message, &mut out).expect("test messages are small");
        out
    }

    #[test]
    fn a_frame_is_the_big_endian_length_then_the_message() {
        let message = hello("cli");
        let bytes = frame(&message);
        let len = message.encoded_len();
        assert_eq!(bytes[..4], u32::try_from(len).expect("small").to_be_bytes());
        assert_eq!(bytes[4..], message.encode_to_vec());
    }

    #[test]
    fn frames_split_across_reads_are_reassembled() {
        let mut bytes = frame(&hello("first"));
        bytes.extend(frame(&hello("second")));
        let mut reader = FrameReader::new();
        let mut received = Vec::new();
        for byte in bytes {
            reader.push(&[byte]);
            while let Some(message) = reader.next_message::<ClientHello>().expect("valid") {
                received.push(message.client_name);
            }
        }
        assert_eq!(received, ["first", "second"]);
    }

    #[test]
    fn an_empty_message_is_a_frame_of_length_zero() {
        let mut reader = FrameReader::new();
        reader.push(&frame(&crate::Done {}));
        assert_eq!(
            reader.next_message::<crate::Done>(),
            Ok(Some(crate::Done {}))
        );
        assert_eq!(reader.next_message::<crate::Done>(), Ok(None));
    }

    #[test]
    fn an_oversized_frame_is_refused_before_it_is_buffered() {
        let mut reader = FrameReader::new();
        let announced = u32::try_from(MAX_FRAME_BYTES + 1).expect("fits");
        reader.push(&announced.to_be_bytes());
        let error = Err(FrameError::TooLarge {
            len: MAX_FRAME_BYTES + 1,
        });
        assert_eq!(reader.next_message::<ClientHello>(), error);
        assert_eq!(
            reader.next_message::<ClientHello>(),
            error,
            "the stream stays broken"
        );
    }

    #[test]
    fn a_malformed_frame_is_skipped() {
        let mut reader = FrameReader::new();
        // A length-delimited field (tag 3) claiming more bytes than the frame holds.
        reader.push(&[0, 0, 0, 2, 0x1a, 0x05]);
        reader.push(&frame(&hello("after")));
        assert!(matches!(
            reader.next_message::<ClientHello>(),
            Err(FrameError::Malformed(_))
        ));
        let next = reader.next_message::<ClientHello>().expect("valid");
        assert_eq!(
            next.map(|hello| hello.client_name).as_deref(),
            Some("after")
        );
    }

    #[test]
    fn writing_an_oversized_message_appends_nothing() {
        let message = crate::CapturedText {
            text: "x".repeat(MAX_FRAME_BYTES),
        };
        let mut out = vec![1, 2, 3];
        assert!(write_frame(&message, &mut out).is_err());
        assert_eq!(out, [1, 2, 3]);
    }
}
