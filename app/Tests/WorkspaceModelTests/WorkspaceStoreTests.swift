import ShojiClient
import ShojiProtocol
import ShojiTestClocks
import TerminalRendering
import Testing

@testable import WorkspaceModel

@MainActor
struct WorkspaceStoreTests {
    private let daemon = FakeDaemonClient()
    private let clock = ManualClock()
    private let store: WorkspaceStore

    init() {
        store = WorkspaceStore(client: daemon, clock: clock)
    }

    /// Waits until `condition` holds, as the store applies events on its own time.
    private func eventually(
        _ condition: () async -> Bool, sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        while await !condition() {
            guard ContinuousClock.now < deadline else {
                Issue.record("timed out waiting", sourceLocation: sourceLocation)
                return
            }
            try await Task.sleep(for: .milliseconds(1))
        }
    }

    /// The text of the store's screen, row by row.
    private var lines: [String]? {
        store.screen.map { screen in
            let snapshot = screen.snapshot
            return (0..<snapshot.size.rows).map { row in
                String((0..<snapshot.size.columns).map { snapshot[row, $0].character })
            }
        }
    }

    /// The text of the `count` rows in view, trimmed.
    private func rowsInView(_ count: Int) -> [String]? {
        guard let screen = store.screen, let lines else { return nil }
        let first = Int(screen.offset.rounded(.down))
        return lines[first..<first + count].map { $0.trimmingCharacters(in: .whitespaces) }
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

    @Test func `scrolling back shows the scrollback, fetched ahead`() async throws {
        try await showWork()
        await daemon.setHistory(generation: 1, oldestRow: 0, topRow: 10)
        daemon.post(
            .screenUpdated(
                fullScreen(pane: 7, size: size(2, 4), ["$ ls", "a b"], history: (1, 0, 10))))
        // Three screens above the screen, before any scrolling.
        try await eventually { await daemon.fetches == [4..<10] }
        store.scroll(by: 2)
        // The fetch was sent; its rows show once they're decoded.
        try await eventually { rowsInView(2) == ["h8", "h9"] }
        // Then three screens above the view.
        try await eventually { await daemon.fetches == [4..<10, 2..<4] }
        store.scroll(by: 8)
        try await eventually { rowsInView(2) == ["h0", "h1"] }
        #expect(await daemon.fetches == [4..<10, 2..<4, 0..<2])
    }

    @Test func `typing brings the view back to the bottom`() async throws {
        try await showWork()
        await daemon.setHistory(generation: 1, oldestRow: 0, topRow: 10)
        daemon.post(
            .screenUpdated(
                fullScreen(pane: 7, size: size(2, 4), ["$ ls", "a b"], history: (1, 0, 10))))
        try await eventually { await daemon.fetches.count == 1 }
        store.scroll(by: 2)
        store.send(.text("q"))
        #expect(store.screen?.offset == 0)
        #expect(rowsInView(2) == ["$ ls", "a b"])
    }

    @Test func `a refused fetch waits for the next update`() async throws {
        try await showWork()
        // The daemon has moved on to generation 2 since this update.
        await daemon.setHistory(generation: 2, oldestRow: 0, topRow: 10)
        daemon.post(
            .screenUpdated(
                fullScreen(pane: 7, size: size(2, 4), ["$ ls", "a b"], history: (1, 0, 10))))
        try await eventually { await daemon.fetches.count == 1 }
        store.scroll(by: 1)
        try await Task.sleep(for: .milliseconds(20))
        #expect(await daemon.fetches.count == 1)

        daemon.post(
            .screenUpdated(
                fullScreen(pane: 7, size: size(2, 4), ["$ ls", "a b"], history: (2, 0, 10))))
        // The new generation starts the view at the bottom.
        try await eventually { await daemon.fetches.count == 2 }
        store.scroll(by: 1)
        try await eventually { rowsInView(2) == ["h9", "$ ls"] }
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

    @Test func `the daemon hears once per update that the view drew it`() async throws {
        try await showWork()
        #expect(await daemon.pacedAttachments == [true])

        store.screenDrawn()
        try await eventually { await daemon.screensShown == [7] }
        // Frames drawn for anything else, such as scrolling, don't say it again.
        store.screenDrawn()
        try await Task.sleep(for: .milliseconds(20))
        #expect(await daemon.screensShown == [7])

        daemon.post(
            .screenUpdated(update(pane: 7, size: size(2, 4), rows: [1: row("ok", columns: 4)])))
        try await eventually { lines == ["$ ls", "ok  "] }
        store.screenDrawn()
        try await eventually { await daemon.screensShown == [7, 7] }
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

    @Test func `a pane ended just before reattaching isn't shown, and the store still connects`()
        async throws
    {
        try await showWork()
        await daemon.disconnect()
        let lost = ConnectionState.disconnected(.disconnected(reason: "the test hung up"))
        try await eventually { store.connection == lost }
        await daemon.endAfterListing(7)
        await daemon.connect()
        try await eventually { store.connection != lost }
        #expect(
            store.connection == .connected(DaemonInfo(buildID: "0.1.0+test", version: .current)))
        #expect(store.shownPane == nil && store.screen == nil)
        #expect(store.sessions.isEmpty, "listed again without the pane")
    }

    @Test func `showing panes over each other leaves only the one on show attached`() async throws {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        await daemon.addSession(id: 3, name: "build", pane: 9, size: size(1, 3))
        try await showWork()
        for _ in 0..<20 {
            async let logs: Void = store.show(PaneID(8))
            async let build: Void = store.show(PaneID(9))
            _ = try await (logs, build)
        }
        let shown = try #require(store.shownPane)
        #expect(await daemon.attachments == [shown.rawValue])
    }

    @Test func `a killed pane on show is removed and the next running pane shown`() async throws {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        try await showWork()
        daemon.post(
            .paneClosed(
                .with {
                    $0.paneID = 7
                    $0.failed = false
                }))
        // The pane on show changes first, then the attachments.
        try await eventually { await daemon.attachments == [8] }
        #expect(store.shownPane == PaneID(8))
        #expect(store.sessions.map(\.name) == ["logs"])
    }

    @Test func `a failed pane stays listed as failed and isn't opened`() async throws {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        try await showWork()
        daemon.post(
            .paneClosed(
                .with {
                    $0.paneID = 7
                    $0.failed = true
                }))
        try await eventually { store.shownPane == PaneID(8) }
        #expect(store.pane(PaneID(7))?.failed == true)
        try await store.show(nil)
        try await store.open()
        #expect(store.shownPane == PaneID(8), "the failed pane is passed over")
    }

    @Test func `opening twice at once opens one session`() async throws {
        await store.start()
        await daemon.connect()
        try await eventually { store.connection != .connecting }
        async let first: Void = store.open()
        async let second: Void = store.open()
        _ = try await (first, second)
        #expect(await daemon.sessions.count == 1)
    }

    @Test func `an exit status this build doesn't know still says the program ended`() {
        #expect(ExitStatus(WireExitStatus()) == .unknown)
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

    @Test func `closing the pane on show ends it and shows the next running pane`() async throws {
        await daemon.addSession(id: 2, name: "done", pane: 8, size: size(2, 4))
        await daemon.addSession(id: 3, name: "logs", pane: 9, size: size(2, 4))
        try await showWork()
        daemon.post(
            .paneExited(
                .with {
                    $0.paneID = 8
                    $0.status = .with { $0.code = 0 }
                }))
        try await eventually { store.pane(PaneID(8))?.exitStatus != nil }

        try await store.closeShownPane()
        #expect(await daemon.sessions.map(\.name) == ["done", "logs"])
        #expect(store.sessions.map(\.name) == ["done", "logs"])
        #expect(store.shownPane == PaneID(9))
        #expect(await daemon.attached.last == 9)
    }

    @Test func `closing the last running pane shows none`() async throws {
        try await showWork()
        try await store.closeShownPane()
        #expect(await daemon.sessions.isEmpty)
        #expect(store.sessions.isEmpty)
        #expect(store.shownPane == nil && store.screen == nil)
        try await store.closeShownPane()  // Nothing left to close.
    }

    @Test func `closing a pane another client ended just removes it`() async throws {
        try await showWork()
        await daemon.removeAllSessions()
        try await store.closeShownPane()
        #expect(store.sessions.isEmpty && store.shownPane == nil)
    }

    @Test func `the job in the foreground is asked for when it's needed`() async throws {
        try await showWork()
        #expect(try await store.foregroundJobInShownPane() == nil)
        await daemon.setForegroundJob("vim", in: 7)
        #expect(try await store.foregroundJobInShownPane() == "vim")
    }

    @Test func `opening shows the first pane whose program still runs`() async throws {
        await daemon.addSession(id: 1, name: "done", pane: 7, size: size(2, 4))
        await daemon.addSession(id: 2, name: "live", pane: 8, size: size(2, 4))
        await store.start()
        await daemon.connect()
        try await eventually { store.connection != .connecting }
        daemon.post(
            .paneExited(
                .with {
                    $0.paneID = 7
                    $0.status = .with { $0.code = 0 }
                }))
        try await eventually { store.sessions[0].panes[0].exitStatus != nil }

        try await store.open()
        #expect(store.shownPane == PaneID(8))
        try await store.open()
        #expect(await daemon.attached == [8], "opening again keeps the pane on show")
    }

    @Test func `opening with no running pane starts a session at the view's size`() async throws {
        await store.start()
        await daemon.connect()
        try await eventually { store.connection != .connecting }
        store.fit(GridSize(rows: 30, columns: 100))

        try await store.open()
        let pane = try #require(store.sessions.first?.panes.first)
        #expect(pane.size == GridSize(rows: 30, columns: 100))
        #expect(store.shownPane == pane.id)
    }

    @Test func `input goes to the pane on show, in order`() async throws {
        store.send(.text("dropped: nothing is shown"))
        try await showWork()
        store.send(.text("ls"))
        store.send(.key(KeyEvent(code: "Enter", action: .press, text: "\r")))
        store.send(.paste("echo hi"))
        try await eventually { await daemon.inputs.count == 3 }
        #expect(await daemon.inputs == ["7: text ls", "7: key Enter \r", "7: paste echo hi"])
    }

    @Test func `refused input is reported unless its program just ended`() async throws {
        try await showWork()
        await daemon.refuseNextInput(with: .daemon(DaemonError(.with { $0.code = .paneExited })))
        store.send(.text("after the end"))
        try await eventually { await daemon.inputs.count == 1 }
        #expect(store.refusedInput == nil)
        await daemon.refuseNextInput(with: .requestTooLarge(bytes: 5_000_000))
        store.send(.paste("a large paste"))
        try await eventually { store.refusedInput != nil }
        #expect(store.refusedInput == .requestTooLarge(bytes: 5_000_000))
        store.dismissRefusedInput()
        #expect(store.refusedInput == nil)
    }

    @Test func `the pane on show takes the view's size once it settles`() async throws {
        try await showWork()
        store.fit(GridSize(rows: 10, columns: 40))
        await clock.sleeperArrives()
        store.fit(GridSize(rows: 12, columns: 50))
        clock.advance(by: WorkspaceStore.resizeDelay / 2)
        await clock.sleeperArrives()
        #expect(await daemon.resizes.isEmpty, "nothing is sent while the size changes")

        clock.advance(by: WorkspaceStore.resizeDelay)
        try await eventually { await !daemon.resizes.isEmpty }
        #expect(await daemon.resizes.map(\.size) == [size(12, 50)])
        #expect(store.sessions[0].panes[0].size == GridSize(rows: 12, columns: 50))
    }

    @Test func `a pane shown after fitting is resized to the view at once`() async throws {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        try await showWork()
        store.fit(GridSize(rows: 2, columns: 4))
        try await store.show(PaneID(8))
        #expect(await daemon.resizes.map(\.paneID) == [8])
    }

    @Test func `ending all sessions`() async throws {
        await daemon.addSession(id: 2, name: "logs", pane: 8, size: size(1, 3))
        try await showWork()
        await daemon.addSession(id: 3, name: "elsewhere", pane: 9, size: size(1, 3))
        try await store.killAllSessions()
        #expect(store.sessions.isEmpty && store.shownPane == nil)
        #expect(await daemon.sessions.isEmpty)
    }
}
