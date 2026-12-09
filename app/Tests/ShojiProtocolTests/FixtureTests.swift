import Foundation
import SwiftProtobuf
import Testing

@testable import ShojiProtocol

/// The contract with the daemon: the golden fixtures in `crates/shoji-protocol/fixtures/`,
/// which the Rust tests write and check, decode here to the same messages.
///
/// Each sample is a frame (`.binpb`) and its proto3 JSON (`.json`). Samples named
/// `client-…` or `request-…` are messages from a client; the rest are from the daemon.
@Suite struct FixtureTests {
    static let directory = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // ShojiProtocolTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // app
        .deletingLastPathComponent()  // the repository
        .appendingPathComponent("crates/shoji-protocol/fixtures")

    static let names: [String] = {
        // A missing directory gives no names, which `everySampleIsHere` reports.
        let files = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        return files.filter { $0.hasSuffix(".binpb") }.map { String($0.dropLast(6)) }.sorted()
    }()

    private func decode<M: SwiftProtobuf.Message>(_ name: String, as _: M.Type) throws -> (
        frame: M, json: M
    ) {
        let frame = try Data(contentsOf: Self.directory.appendingPathComponent("\(name).binpb"))
        let json = try String(
            contentsOf: Self.directory.appendingPathComponent("\(name).json"), encoding: .utf8)
        var reader = FrameReader()
        reader.push(frame)
        let fromFrame = try #require(try reader.next(M.self), "\(name).binpb holds a whole frame")
        #expect(try reader.next(M.self) == nil, "\(name).binpb holds one frame")
        return (fromFrame, try M(jsonString: json))
    }

    @Test func everySampleIsHere() {
        // The Rust tests check the set is complete; this catches a wrong directory.
        #expect(Self.names.count >= 25, "fixtures in \(Self.directory.path)")
    }

    @Test(arguments: names)
    func aSampleDecodesTheSameFromItsFrameAndItsJSON(name: String) throws {
        if name.hasPrefix("client-") || name.hasPrefix("request-") {
            let decoded = try decode(name, as: WireClientMessage.self)
            #expect(decoded.frame == decoded.json)
            #expect(decoded.frame.message != nil)
        } else {
            let decoded = try decode(name, as: WireDaemonMessage.self)
            #expect(decoded.frame == decoded.json)
            #expect(decoded.frame.message != nil)
        }
    }

    @Test func thisBuildSpeaksTheVersionTheDaemonDoes() throws {
        let hello = try decode("client-hello", as: WireClientMessage.self).frame.hello
        #expect(hello.version == WireProtocolVersion.current)
    }
}
