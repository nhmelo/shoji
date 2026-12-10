import Foundation
import Network
import Testing

@testable import ShojiClient

/// The client against a pretend daemon that accepts connections and never answers.
@Suite struct SilentDaemonTests {
    @Test func stoppingBeforeTheDaemonAnswersClosesTheConnection() async throws {
        let daemon = try SilentDaemon()
        let client = DaemonClient(endpoint: daemon.endpoint, clientName: "test", buildID: "test")
        await client.start()
        try await daemon.wait(for: .accepted)
        await client.stop()
        try await daemon.wait(for: .closed)
    }
}

/// Listens on a socket in a temporary directory, as a daemon stuck before its hello.
private final class SilentDaemon: Sendable {
    enum Happening { case accepted, closed }

    let endpoint: DaemonEndpoint
    private let directory: URL
    private let listener: NWListener
    private let happenings: AsyncStream<Happening>

    init() throws {
        var template = Array("/tmp/shoji-silent.XXXXXX".utf8CString)
        let path = try #require(mkdtemp(&template), "can make a temporary directory")
        directory = URL(fileURLWithPath: String(cString: path))
        let socket = directory.appending(path: "shojid.sock")
        // Nothing should be started: something already listens.
        endpoint = DaemonEndpoint(
            socket: socket, executable: URL(fileURLWithPath: "/usr/bin/false"), arguments: [])
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .unix(path: socket.path)
        listener = try NWListener(using: parameters)
        let (happenings, report) = AsyncStream.makeStream(of: Happening.self)
        self.happenings = happenings
        let queue = DispatchQueue(label: "silent daemon")
        listener.newConnectionHandler = { connection in
            report.yield(.accepted)
            connection.start(queue: queue)
            Self.readUntilClosed(connection) { report.yield(.closed) }
        }
        listener.start(queue: queue)
    }

    deinit {
        listener.cancel()
        try? FileManager.default.removeItem(at: directory)
    }

    /// Waits for `happening`, failing if it doesn't come within 10 seconds.
    func wait(for happening: Happening) async throws {
        let happenings = happenings
        try await withThrowingTaskGroup(of: Void.self) { group in
            group.addTask {
                for await next in happenings where next == happening { return }
            }
            group.addTask {
                try await Task.sleep(for: .seconds(10))
                Issue.record("\(happening) didn't happen in time")
            }
            defer { group.cancelAll() }
            try await group.next()
        }
    }

    /// Reads and drops what `connection` sends, then calls `closed` once it ends.
    private static func readUntilClosed(
        _ connection: NWConnection, closed: @escaping @Sendable () -> Void
    ) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 4096) {
            _, _, isComplete, error in
            if isComplete || error != nil {
                closed()
            } else {
                readUntilClosed(connection, closed: closed)
            }
        }
    }
}
