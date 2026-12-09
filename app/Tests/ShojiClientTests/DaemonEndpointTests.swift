import Foundation
import Testing

@testable import ShojiClient

@Suite struct DaemonEndpointTests {
    @Test func aChannelsDaemonListensInItsStateDirectory() {
        let home = URL(fileURLWithPath: "/Users/someone")
        let executable = URL(fileURLWithPath: "/Applications/shoji.app/Contents/Helpers/shojid")
        let endpoint = DaemonEndpoint.channel(.release, executable: executable, home: home)
        #expect(
            endpoint.socket.path
                == "/Users/someone/Library/Application Support/shoji/release/shojid.sock")
        #expect(endpoint.executable == executable)
        #expect(endpoint.arguments == ["--channel", "release"])
    }

    @Test func anAppBundleStartsItsHelperOnItsChannel() throws {
        let bundleURL = try makeBundle(info: [
            "CFBundleIdentifier": "io.shoji.test", "ShojiChannel": "dev",
        ])
        defer { try? FileManager.default.removeItem(at: bundleURL.deletingLastPathComponent()) }
        let bundle = try #require(Bundle(url: bundleURL))
        let endpoint = try #require(DaemonEndpoint.bundled(bundle))
        #expect(endpoint.executable.path == bundleURL.path + "/Contents/Helpers/shojid")
        #expect(endpoint.arguments == ["--channel", "dev"])
    }

    @Test func aBundleWithoutAChannelIsNotShojis() throws {
        let bundleURL = try makeBundle(info: ["CFBundleIdentifier": "io.shoji.other"])
        defer { try? FileManager.default.removeItem(at: bundleURL.deletingLastPathComponent()) }
        let bundle = try #require(Bundle(url: bundleURL))
        #expect(DaemonEndpoint.bundled(bundle) == nil)
    }

    /// Writes an app bundle holding only an `Info.plist` into a new temporary directory.
    private func makeBundle(info: [String: String]) throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        let bundle = directory.appending(path: "Test.app")
        let contents = bundle.appending(path: "Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let plist = try PropertyListSerialization.data(
            fromPropertyList: info, format: .xml, options: 0)
        try plist.write(to: contents.appending(path: "Info.plist"))
        return bundle
    }
}
