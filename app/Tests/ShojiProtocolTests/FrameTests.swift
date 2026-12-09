import Foundation
import Testing

@testable import ShojiProtocol

@Suite struct FrameTests {
    private func hello(_ name: String) -> WireClientMessage {
        .with {
            $0.hello = .with {
                $0.version = .current
                $0.clientName = name
            }
        }
    }

    @Test func aFrameIsTheBigEndianLengthThenTheMessage() throws {
        let message = hello("app")
        let body: Data = try message.serializedBytes()
        let frame = try encodeFrame(message)
        #expect(frame.prefix(4) == Data([0, 0, 0, UInt8(body.count)]))
        #expect(frame.dropFirst(4) == body)
    }

    @Test func aFrameSplitAcrossReadsDecodesOnceComplete() throws {
        let frame = try encodeFrame(hello("app"))
        var reader = FrameReader()
        for byte in frame.dropLast() {
            reader.push(Data([byte]))
            #expect(try reader.next(WireClientMessage.self) == nil)
        }
        reader.push(frame.suffix(1))
        #expect(try reader.next(WireClientMessage.self) == hello("app"))
        #expect(try reader.next(WireClientMessage.self) == nil)
    }

    @Test func severalFramesInOneReadDecodeInOrder() throws {
        var reader = FrameReader()
        let first = try encodeFrame(hello("first"))
        let second = try encodeFrame(hello("second"))
        reader.push(first + second.prefix(3))
        #expect(try reader.next(WireClientMessage.self) == hello("first"))
        #expect(try reader.next(WireClientMessage.self) == nil)
        reader.push(second.dropFirst(3))
        #expect(try reader.next(WireClientMessage.self) == hello("second"))
    }

    @Test func aFrameAnnouncingMoreThanTheLimitIsRefusedBeforeItArrives() {
        var reader = FrameReader()
        let length = UInt32(maxFrameBytes + 1)
        reader.push(withUnsafeBytes(of: length.bigEndian) { Data($0) })
        #expect(throws: FrameError.tooLarge(bytes: maxFrameBytes + 1)) {
            try reader.next(WireClientMessage.self)
        }
    }

    @Test func aFrameAtTheLimitIsWaitedFor() throws {
        var reader = FrameReader()
        let length = UInt32(maxFrameBytes)
        reader.push(withUnsafeBytes(of: length.bigEndian) { Data($0) })
        #expect(try reader.next(WireClientMessage.self) == nil)
    }

    @Test func aMalformedFrameIsReportedAndSkipped() throws {
        var reader = FrameReader()
        // Field 1 as a length-delimited field claiming 9 bytes, with only 1 present.
        reader.push(Data([0, 0, 0, 3, 0x0A, 0x09, 0x00]))
        reader.push(try encodeFrame(hello("after")))
        #expect(throws: FrameError.malformed) { try reader.next(WireClientMessage.self) }
        #expect(try reader.next(WireClientMessage.self) == hello("after"))
    }

    @Test func aMessageOverTheLimitIsNotEncoded() {
        let paste = WireClientMessage.with {
            $0.request = .with {
                $0.sendInput = .with { $0.paste = String(repeating: "x", count: maxFrameBytes) }
            }
        }
        #expect(throws: FrameError.self) { try encodeFrame(paste) }
    }
}
