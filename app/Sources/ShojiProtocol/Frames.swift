import Foundation
import SwiftProtobuf

// Frames: how messages are delimited on the socket. A frame is the message's encoded
// length as a 4-byte big-endian unsigned integer, followed by the encoded message. The
// Rust side of the same format is `frame.rs` in the `shoji-protocol` crate.

/// The largest message, in bytes, either side sends or accepts.
///
/// The Swift twin of `MAX_FRAME_BYTES` in the `shoji-protocol` crate; change both together.
/// It bounds what a broken or hostile peer can make the other side buffer.
public let maxFrameBytes = 4 * 1024 * 1024

/// The length prefix.
private let prefixBytes = 4

/// Why bytes from the socket couldn't be read as a message.
public enum FrameError: Error, Equatable {
    /// A frame announced, or a message needed, more than ``maxFrameBytes``.
    case tooLarge(bytes: Int)
    /// A frame doesn't hold a message of the expected type.
    case malformed
}

/// Encodes `message` as one frame.
///
/// - Throws: ``FrameError/tooLarge(bytes:)`` if the message is larger than
///   ``maxFrameBytes``.
public func encodeFrame(_ message: some SwiftProtobuf.Message) throws(FrameError) -> Data {
    let body: Data
    do {
        body = try message.serializedBytes()
    } catch {
        // Encoding fails only on a required field left unset, which proto3 doesn't have.
        preconditionFailure("a proto3 message always encodes: \(error)")
    }
    guard body.count <= maxFrameBytes else { throw .tooLarge(bytes: body.count) }
    var frame = Data(capacity: prefixBytes + body.count)
    withUnsafeBytes(of: UInt32(body.count).bigEndian) { frame.append(contentsOf: $0) }
    frame.append(body)
    return frame
}

/// Splits the bytes read from a socket into frames, and decodes their messages.
///
/// It doesn't do any I/O: ``push(_:)`` what you read, then call ``next(_:)`` until it
/// returns `nil`. Between those calls it holds at most one incomplete frame, so its memory
/// stays bounded by ``maxFrameBytes`` plus one read.
public struct FrameReader: Sendable {
    private var buffer = Data()

    /// A reader that has seen no bytes.
    public init() {}

    /// Adds bytes read from the socket.
    public mutating func push(_ bytes: Data) {
        if buffer.startIndex != 0 {
            // Copy what's left (at most one incomplete frame) to new storage, so the
            // frames already decoded don't stay in memory behind it.
            buffer = Data(buffer)
        }
        buffer.append(bytes)
    }

    /// Decodes the next message, or returns `nil` if no complete frame has arrived.
    ///
    /// - Throws: ``FrameError/tooLarge(bytes:)`` when the next frame announces more than
    ///   ``maxFrameBytes``, and on every call after that. ``FrameError/malformed`` when a
    ///   frame doesn't hold an `M`; the next call reads the frame after it.
    public mutating func next<M: SwiftProtobuf.Message>(_: M.Type) throws(FrameError) -> M? {
        guard buffer.count >= prefixBytes else { return nil }
        let start = buffer.startIndex
        let length = buffer[start..<start + prefixBytes].reduce(0) { $0 << 8 | Int($1) }
        guard length <= maxFrameBytes else { throw .tooLarge(bytes: length) }
        let end = start + prefixBytes + length
        guard buffer.count >= prefixBytes + length else { return nil }
        let body = buffer[start + prefixBytes..<end]
        // O(1): the slice's start moves past the frame, and `push` reclaims the space.
        buffer = buffer[end...]
        do {
            return try M(serializedBytes: body)
        } catch {
            throw .malformed
        }
    }
}
