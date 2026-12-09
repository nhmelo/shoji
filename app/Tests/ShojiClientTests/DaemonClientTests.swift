import Foundation
import ShojiProtocol
import ShojiTestClocks
import Testing

@testable import ShojiClient

/// The client against a real daemon: the `shojid` in `SHOJI_DAEMON_EXECUTABLE`, which
/// `cargo xtask test` builds, running in a temporary directory of its own.
@Suite struct DaemonClientTests {
    @Test func startsADaemonWhenNoneAnswersAndCarriesOutRequests() async throws {
        let home = try DaemonHome()
        let client = home.client()
        await client.start()
        defer { Task { await client.stop() } }

        let event = try await nextEvent(client)
        guard case .connected(let info) = event else {
            Issue.record("expected to connect, got \(String(describing: event))")
            return
        }
        #expect(info.version == .current)
        #expect(home.daemonID != nil, "the client started a daemon")
        #expect(
            try await client.send(.listSessions(WireListSessions())) == .sessions(WireSessionList())
        )
    }

    @Test func aRequestTheDaemonRefusesThrowsItsError() async throws {
        let home = try DaemonHome()
        let client = try await home.connectedClient()
        defer { Task { await client.stop() } }

        do {
            _ = try await client.send(.killSession(.with { $0.sessionID = 999 }))
            Issue.record("killing a session that never existed succeeded")
        } catch DaemonClientError.daemon(let error) {
            #expect(error.code == .sessionNotFound)
            #expect(error.details["session"] == "999")
        }
    }

    @Test func anAttachedPaneStreamsItsScreen() async throws {
        let home = try DaemonHome()
        let client = try await home.connectedClient()
        defer { Task { await client.stop() } }

        let created = try await client.send(
            .createSession(
                .with {
                    $0.pane = .with {
                        $0.command = ["/bin/sh", "-c", "echo ready; exec sleep 100"]
                        $0.workingDirectory = "/"
                    }
                }))
        guard case .session(let session) = created, let pane = session.panes.first else {
            Issue.record("expected the new session, got \(created)")
            return
        }
        #expect(try await client.send(.attach(.with { $0.paneID = pane.id })) == .done(WireDone()))

        var screen: [UInt32: String] = [:]
        while !screen.values.contains(where: { $0.contains("ready") }) {
            guard case .screenUpdated(let update) = try await nextEvent(client) else { continue }
            #expect(update.paneID == pane.id)
            for row in update.rows { screen[row.index] = row.row.text }
        }
    }

    @Test func reconnectsToANewDaemonOnceTheDelayHasPassed() async throws {
        let home = try DaemonHome()
        let clock = ManualClock()
        let client = try await home.connectedClient(clock: clock)
        defer { Task { await client.stop() } }
        let first = try #require(home.daemonID)

        try await home.stopDaemon()
        guard case .disconnected = try await nextEvent(client) else {
            Issue.record("expected the client to notice the daemon stopped")
            return
        }
        await #expect(throws: DaemonClientError.notConnected) {
            try await client.send(.listSessions(WireListSessions()))
        }

        await clock.sleeperArrives()
        clock.advance(by: DaemonClient.reconnectDelay)
        guard case .connected = try await nextEvent(client) else {
            Issue.record("expected the client to connect again")
            return
        }
        #expect(home.daemonID != first, "a new daemon is serving")
        #expect(
            try await client.send(.listSessions(WireListSessions())) == .sessions(WireSessionList())
        )
    }

    @Test func aDaemonThatDoesNotStartIsReportedWithWhatItSaid() async throws {
        let home = try DaemonHome()
        let endpoint = DaemonEndpoint(
            socket: home.endpoint.socket, executable: URL(fileURLWithPath: "/bin/sh"),
            arguments: ["-c", "echo cannot start >&2; exit 3"])
        let client = DaemonClient(endpoint: endpoint, clientName: "test", buildID: "test")
        await client.start()
        defer { Task { await client.stop() } }

        #expect(
            try await nextEvent(client)
                == .disconnected(.daemonNotStarted(executable: "/bin/sh", stderr: "cannot start")))
    }

    @Test func requestsWithoutAConnectionFail() async throws {
        let home = try DaemonHome()
        let client = home.client()
        await #expect(throws: DaemonClientError.notConnected) {
            try await client.send(.listSessions(WireListSessions()))
        }
    }
}

/// The client's next event, failing the test if none comes within 10 seconds.
private func nextEvent(_ client: DaemonClient) async throws -> DaemonEvent? {
    try await withThrowingTaskGroup(of: DaemonEvent?.self) { group in
        group.addTask {
            var events = client.events.makeAsyncIterator()
            return await events.next()
        }
        group.addTask {
            try await Task.sleep(for: .seconds(10))
            throw TimedOut()
        }
        defer { group.cancelAll() }
        return try await group.next() ?? nil
    }
}

private struct TimedOut: Error {}

/// A temporary directory for one test's daemon, whose socket path is short enough for
/// macOS. Dropping it stops the daemon and removes the directory.
private final class DaemonHome: Sendable {
    let directory: URL
    let endpoint: DaemonEndpoint

    init() throws {
        let executable = try #require(
            ProcessInfo.processInfo.environment["SHOJI_DAEMON_EXECUTABLE"],
            "SHOJI_DAEMON_EXECUTABLE isn't set; run the tests with `cargo xtask test`")
        var template = Array("/tmp/shoji-client.XXXXXX".utf8CString)
        let path = try #require(mkdtemp(&template), "can make a temporary directory")
        directory = URL(fileURLWithPath: String(cString: path))
        endpoint = .isolated(in: directory, executable: URL(fileURLWithPath: executable))
    }

    deinit {
        if let pid = daemonID { kill(pid, SIGTERM) }
        // Best effort: a daemon still stopping may recreate nothing here, and the
        // directory is in /tmp either way.
        try? FileManager.default.removeItem(at: directory)
    }

    /// The process id of the daemon holding the lock, from its lock file.
    var daemonID: pid_t? {
        let lock = directory.appending(path: "state/shojid.lock")
        // No lock file means no daemon has started here.
        guard let text = try? String(contentsOf: lock, encoding: .utf8) else { return nil }
        return pid_t(text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    func client(clock: any Clock<Duration> = ContinuousClock()) -> DaemonClient {
        DaemonClient(endpoint: endpoint, clientName: "test", buildID: "test", clock: clock)
    }

    /// A started client that has connected.
    func connectedClient(clock: any Clock<Duration> = ContinuousClock()) async throws
        -> DaemonClient
    {
        let client = client(clock: clock)
        await client.start()
        let event = try await nextEvent(client)
        guard case .connected = event else {
            throw ConnectFailed(event: event)
        }
        return client
    }

    /// Stops the daemon and waits for its process to end.
    func stopDaemon() async throws {
        let pid = try #require(daemonID)
        kill(pid, SIGTERM)
        let deadline = ContinuousClock.now + .seconds(10)
        while kill(pid, 0) == 0 {
            guard ContinuousClock.now < deadline else { throw TimedOut() }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}

private struct ConnectFailed: Error {
    let event: DaemonEvent?
}
