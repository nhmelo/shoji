import ShojiClient
import ShojiProtocol
import TerminalRendering
import Testing

@testable import WorkspaceModel

@MainActor
struct WorkspaceStoreTests {
    private let daemon = FakeDaemonClient()
    private let store: WorkspaceStore

    init() {
        store = WorkspaceStore(client: daemon)
    }

    /// Waits until `condition` holds, as the store applies events on its own time.
    private func eventually(
        _ condition: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        while !condition() {
            guard ContinuousClock.now < deadline else {
                Issue.record("timed out waiting", sourceLocation: sourceLocation)
                return
            }
            try await Task.sleep(for: .milliseconds(1))
        }
    }

    /// The text of the store's screen, row by row.
    private var lines: [String]? {
        store.screen.map { snapshot in
            (0..<snapshot.size.rows).map { row in
                String((0..<snapshot.size.columns).map { snapshot[row, $0].character })
            }
        }
    }

    /// Starts the store with one session, `work`, whose pane 7 is 2×4, and shows pane 7.
    private func showWork() async throws {
        await daemon.addSession(id: 1, name: "work", pane: 7, size: size(2, 4))
        await store.start()
        await daemon.connect()
        try await eventually { !store.sessions.isEmpty }
        try await store.show(PaneID(7))
        daemon.post(.screenUpdated(fullScreen(pane: 7, size: size(2, 4), ["$ ls", "a b"])))
        try await eventually { lines == ["$ ls", "a b "] }
    }

    @Test func `connecting mirrors the daemon's sessions`() async throws {
        await daemon.addSession(id: 1, name: "work", pane: 7, size: size(24, 80))
        await store.start()
        #expect(await daemon.started)
        #expect(store.connection == .connecting)

        await daemon.connect()
        try await eventually { !store.sessions.isEmpty }
        #expect(
            store.connection == .connected(DaemonInfo(buildID: "0.1.0+test", version: .current)))
        let pane = try #require(store.sessions.first?.panes.first)
        #expect(store.sessions.map(\.name) == ["work"])
        #expect(pane.id == PaneID(7) && pane.size == GridSize(rows: 24, columns: 80))
        #expect(pane.title == nil && pane.exitStatus == nil)
    }

    @Test func `a shown pane's updates become its screen`() async throws {
        try await showWork()
        #expect(await daemon.attached == [7])

        daemon.post(
            .screenUpdated(update(pane: 7, size: size(2, 4), rows: [1: row("ok", columns: 4)])))
        try await eventually { lines == ["$ ls", "ok  "] }
    }

    @Test func `showing another pane detaches the last and ignores its late updates`() async throws
    {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        try await showWork()

        try await store.show(PaneID(8))
        #expect(store.shownPane == PaneID(8) && store.screen == nil)
        #expect(await daemon.detached == [7])
        daemon.post(
            .screenUpdated(update(pane: 7, size: size(2, 4), rows: [0: row("late", columns: 4)])))
        daemon.post(.screenUpdated(fullScreen(pane: 8, size: size(1, 3), ["log"])))
        try await eventually { lines == ["log"] }

        try await store.show(nil)
        #expect(store.shownPane == nil && store.screen == nil)
    }

    @Test func `a pane that can't be attached isn't shown`() async throws {
        try await showWork()
        await #expect(throws: DaemonClientError.self) { try await store.show(PaneID(99)) }
        #expect(store.shownPane == nil && store.screen == nil)
    }

    @Test func `resizing a pane asks the daemon, and its next update has the new size`()
        async throws
    {
        try await showWork()
        try await store.resize(PaneID(7), to: GridSize(rows: 3, columns: 2))
        #expect(store.sessions[0].panes[0].size == GridSize(rows: 3, columns: 2))
        let sent = await daemon.resizes
        #expect(sent.map(\.paneID) == [7] && sent.map(\.size) == [size(3, 2)])

        daemon.post(.screenUpdated(fullScreen(pane: 7, size: size(3, 2), ["a", "b", "c"])))
        try await eventually { lines == ["a ", "b ", "c "] }
    }

    @Test func `a pane resized elsewhere takes the size its update says`() async throws {
        try await showWork()
        daemon.post(.screenUpdated(fullScreen(pane: 7, size: size(1, 5), ["wide"])))
        try await eventually { lines == ["wide "] }
        #expect(store.sessions[0].panes[0].size == GridSize(rows: 1, columns: 5))
    }

    @Test func `after reconnecting the store lists sessions again and shows the same pane`()
        async throws
    {
        try await showWork()
        await daemon.disconnect()
        try await eventually {
            store.connection == .disconnected(.disconnected(reason: "the test hung up"))
        }
        #expect(lines == ["$ ls", "a b "], "the last screen stays while the daemon is away")

        await daemon.addSession(id: 2, name: "new", pane: 8, size: size(1, 1))
        await daemon.connect()
        try await eventually { store.sessions.count == 2 }
        #expect(await daemon.attached == [7, 7])
        daemon.post(.screenUpdated(fullScreen(pane: 7, size: size(2, 4), ["back", ""])))
        try await eventually { lines == ["back", "    "] }
    }

    @Test func `after reconnecting to a daemon without the pane, nothing is shown`() async throws {
        try await showWork()
        await daemon.disconnect()
        await daemon.removeAllSessions()
        await daemon.connect()
        try await eventually { store.sessions.isEmpty }
        #expect(store.shownPane == nil && store.screen == nil)
    }

    @Test func `titles and exits update the pane`() async throws {
        try await showWork()
        daemon.post(
            .titleChanged(
                .with {
                    $0.paneID = 7
                    $0.title = "vim"
                }))
        try await eventually { store.sessions[0].panes[0].title == "vim" }
        daemon.post(
            .paneExited(
                .with {
                    $0.paneID = 7
                    $0.status = .with { $0.code = 3 }
                }))
        try await eventually { store.sessions[0].panes[0].exitStatus == .code(3) }
    }

    @Test func `creating and ending sessions`() async throws {
        try await showWork()
        let created = try await store.createSession(
            named: "build", size: GridSize(rows: 10, columns: 20))
        #expect(store.sessions.map(\.name) == ["work", "build"])
        #expect(created.panes.map(\.size) == [GridSize(rows: 10, columns: 20)])

        try await store.killSession(created.id)
        #expect(store.sessions.map(\.name) == ["work"])
        #expect(store.shownPane == PaneID(7))

        try await store.killSession(SessionID(1))
        #expect(store.sessions.isEmpty)
        #expect(store.shownPane == nil && store.screen == nil)
        await #expect(throws: DaemonClientError.self) { try await store.killSession(SessionID(1)) }
    }
}
