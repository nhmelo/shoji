import Observation
import ShojiClient
import ShojiProtocol
import TerminalRendering

/// The app's mirror of its daemon: the sessions, the pane on show and its screen.
///
/// The store changes only to follow the daemon: its events, and its answers to the
/// requests the intents below send. Views read it and call the intents; they never
/// change it themselves. The daemon tells clients about the panes they attach to, not
/// about sessions, so the session list is fetched on connecting and before acting on
/// all of it, and otherwise follows this store's own changes and the events of the pane
/// on show; changes other clients make show up at the next fetch.
///
/// Screen updates become snapshots off the main thread, one per update the client
/// hands over; a store that falls behind gets fewer, merged updates, never a backlog.
/// While the view is scrolled back, what it draws is composed on the main thread from the
/// latest snapshot and the fetched rows (decoded off it): a copy of a few screens of
/// cells, made when the view moves a screen's worth or the pane updates.
/// The daemon paces the pane on show to the view: after each update it sends no more
/// until the view says with ``screenDrawn()`` that it drew it.
///
/// The view tells the store its size in cells with ``fit(_:)``; the pane on show is
/// resized to it once the size settles, and new sessions start at it. It scrolls the
/// pane on show back through its scrollback with ``scroll(by:)``; the store fetches the
/// rows around the view from the daemon ahead of time, and ``screen`` says what to draw.
@MainActor
@Observable
public final class WorkspaceStore {
    /// Whether there is a daemon to mirror.
    public private(set) var connection: ConnectionState = .connecting

    /// The daemon's sessions, in the order it lists them, as of the last refresh.
    public private(set) var sessions: [Session] = []

    /// The pane on show, whose screen ``screen`` holds, or `nil` for none.
    public private(set) var shownPane: PaneID?

    /// What to draw of ``shownPane``: its latest screen, or the part of its scrollback the
    /// view is scrolled to. `nil` until the pane's first update arrives.
    public private(set) var screen: ScrolledScreen?

    /// Why the daemon refused input it should have taken, such as a paste too large to
    /// send, until ``dismissRefusedInput()``. Input lost because its program ended or the
    /// daemon was away isn't reported.
    public private(set) var refusedInput: DaemonClientError?

    /// The pane `id` as the daemon last described it, or `nil` if it isn't listed.
    public func pane(_ id: PaneID) -> Pane? {
        sessions.lazy.flatMap(\.panes).first { $0.id == id }
    }

    /// How long the view's size must stay the same before the pane on show is resized
    /// to it: programs redraw on every resize, so none is sent mid-drag.
    public static let resizeDelay = Duration.milliseconds(100)

    /// The size new sessions start at before the view has told its own.
    public static let defaultSize = GridSize(rows: 24, columns: 80)

    @ObservationIgnored private let client: any DaemonClientProtocol
    @ObservationIgnored private let colors: TerminalColors
    @ObservationIgnored private let clock: any Clock<Duration>
    @ObservationIgnored private var mirroring: Task<Void, Never>?
    @ObservationIgnored private let inputs: AsyncStream<(PaneID, PaneInput)>.Continuation
    @ObservationIgnored private let inputStream: AsyncStream<(PaneID, PaneInput)>
    @ObservationIgnored private var viewSize: GridSize?
    @ObservationIgnored private var fitting: Task<Void, Never>?
    @ObservationIgnored private var scrollback: Scrollback
    /// Fetches rows for `scrollback`, one request at a time.
    @ObservationIgnored private var fetching: Task<Void, Never>?
    /// Whether the last fetch failed, so the next waits for something to change.
    @ObservationIgnored private var fetchFailed = false
    /// Whether an update of the pane on show was taken since the view last drew.
    @ObservationIgnored private var updateUndrawn = false
    /// The ``open()`` under way, which later calls wait for rather than open another.
    @ObservationIgnored private var opening: Task<Void, any Error>?

    /// Creates a store that mirrors the daemon `client` connects to. It does nothing
    /// until ``start()``.
    ///
    /// - Parameters:
    ///   - client: The connection to the daemon. The store is its events' only reader.
    ///   - colors: The colors screens use where their programs set none.
    ///   - clock: Times the wait before resizing (see ``fit(_:)``).
    public init(
        client: any DaemonClientProtocol, colors: TerminalColors = .standard,
        clock: any Clock<Duration> = ContinuousClock()
    ) {
        self.client = client
        self.colors = colors
        self.clock = clock
        scrollback = Scrollback(colors: colors)
        // Unbounded: input is small, and dropping a keystroke is never right.
        (inputStream, inputs) = AsyncStream.makeStream()
    }

    /// Starts the client and mirrors its daemon until the client stops. Starting again
    /// does nothing.
    public func start() async {
        guard mirroring == nil else { return }
        let events = client.events
        let colors = colors
        mirroring = Task { await Self.mirror(events, into: self, colors: colors) }
        Task { [weak self, client, inputStream] in
            // One at a time, so the program gets input in the order it was typed.
            for await (pane, input) in inputStream {
                do {
                    _ = try await client.send(
                        .sendInput(
                            .with {
                                $0.paneID = pane.rawValue
                                $0.input = input.wire
                            }))
                } catch let error as DaemonClientError {
                    if !Self.isExpectedLoss(error) { self?.refusedInput = error }
                } catch {
                    preconditionFailure("the client threw \(error), not a DaemonClientError")
                }
            }
        }
        await client.start()
    }

    // MARK: - Intents

    /// Shows a pane if none is shown: the first of the daemon's panes whose program
    /// still runs, or else a new session's. A call while another is under way waits for
    /// it instead, so only one session is ever opened.
    ///
    /// - Throws: ``DaemonClientError`` if the daemon couldn't be asked, or refused.
    public func open() async throws {
        if let opening { return try await opening.value }
        guard shownPane == nil else { return }
        let opening = Task {
            if let running = firstRunningPane {
                try await show(running.id)
            } else {
                try await openNewSession()
            }
        }
        self.opening = opening
        defer { self.opening = nil }
        try await opening.value
    }

    /// The first of the daemon's panes whose program still runs, or `nil` for none.
    private var firstRunningPane: Pane? {
        sessions.lazy.flatMap(\.panes).first { $0.exitStatus == nil && !$0.failed }
    }

    /// Creates a session running the user's login shell, at the view's size, and shows
    /// its pane.
    ///
    /// - Throws: ``DaemonClientError`` if the daemon couldn't be asked, or refused.
    public func openNewSession() async throws {
        let session = try await createSession()
        try await show(session.panes[0].id)
    }

    /// Creates a session running the user's login shell, and adds it to ``sessions``.
    ///
    /// - Parameters:
    ///   - name: Its name, or `nil` to let the daemon name it after its id.
    ///   - size: Its pane's size, or `nil` for the view's (``defaultSize`` until
    ///     ``fit(_:)``).
    /// - Returns: The new session.
    /// - Throws: ``DaemonClientError``, such as the daemon's `NAME_TAKEN` refusal.
    @discardableResult
    public func createSession(named name: String? = nil, size: GridSize? = nil) async throws
        -> Session
    {
        let size = size ?? viewSize ?? Self.defaultSize
        let result = try await client.send(
            .createSession(
                .with {
                    $0.name = name ?? ""
                    $0.size = size.wire
                }))
        guard case .session(let wire) = result else {
            unexpected(result, for: "creating a session")
        }
        let session = Session(wire)
        sessions.append(session)
        return session
    }

    /// Ends a session, its panes and their programs, and removes it from ``sessions``.
    ///
    /// - Throws: ``DaemonClientError``, such as `SESSION_NOT_FOUND` if it already ended.
    public func killSession(_ session: SessionID) async throws {
        let result = try await client.send(.killSession(.with { $0.sessionID = session.rawValue }))
        guard case .done = result else { unexpected(result, for: "ending a session") }
        guard let index = sessions.firstIndex(where: { $0.id == session }) else { return }
        let removed = sessions.remove(at: index)
        if removed.panes.contains(where: { $0.id == shownPane }) {
            shownPane = nil
            clearScreen()
        }
    }

    /// The job running in the foreground of the pane on show, which closing the pane
    /// would end, as the daemon says now. `nil` if there's none, or no pane is shown.
    ///
    /// - Throws: ``DaemonClientError`` if the daemon couldn't be asked.
    public func foregroundJobInShownPane() async throws -> String? {
        guard shownPane != nil else { return nil }
        try await refreshSessions()
        return shownPane.flatMap(pane)?.foregroundJob
    }

    /// Ends the pane on show and its program, removes it from ``sessions`` (with its
    /// session, if it was the last pane there), and shows the first other pane whose
    /// program still runs, or none. A pane that ended meanwhile is just removed. Does
    /// nothing if no pane is shown.
    ///
    /// - Throws: ``DaemonClientError`` if the daemon couldn't be asked; the pane stays
    ///   on show then.
    public func closeShownPane() async throws {
        guard let closing = shownPane else { return }
        do {
            let result = try await client.send(.killPane(.with { $0.paneID = closing.rawValue }))
            guard case .done = result else { unexpected(result, for: "ending a pane") }
        } catch DaemonClientError.daemon(let error)
            where error.code == .paneNotFound || error.code == .paneExited
        {
            // Another client ended it first.
        }
        remove(closing)
        // Shown directly, so the store never shows no pane while another runs.
        try await show(firstRunningPane?.id)
    }

    /// Ends every session the daemon has, as "Quit and End All Sessions" does, including
    /// those other clients made. Sessions that ended meanwhile are skipped.
    ///
    /// - Throws: ``DaemonClientError`` if the daemon couldn't be asked.
    public func killAllSessions() async throws {
        try await refreshSessions()
        for session in sessions.map(\.id) {
            do {
                try await killSession(session)
            } catch DaemonClientError.daemon(let error) where error.code == .sessionNotFound {
                sessions.removeAll { $0.id == session }
            }
        }
    }

    /// Shows `pane`: attaches to it, and detaches from the pane shown before. ``screen``
    /// is `nil` until the pane's first update arrives.
    ///
    /// - Parameter pane: The pane to show, or `nil` to show none.
    /// - Throws: ``DaemonClientError`` if attaching failed; nothing is shown then.
    public func show(_ pane: PaneID?) async throws {
        guard pane != shownPane else { return }
        let previous = shownPane
        // Set first, so the pane's first update counts even if it overtakes the reply.
        shownPane = pane
        clearScreen()
        if let previous {
            // The pane may have ended, or the connection with it; either way it's detached.
            _ = try? await client.send(.detach(.with { $0.paneID = previous.rawValue }))
        }
        guard let pane else { return }
        do {
            try await attach(pane)
        } catch {
            if shownPane == pane { shownPane = nil }
            throw error
        }
        guard shownPane == pane else {
            // Another pane was shown meanwhile, and its `show` may have detached this one
            // before it was attached.
            _ = try? await client.send(.detach(.with { $0.paneID = pane.rawValue }))
            return
        }
        await resizeShownPaneToView()
    }

    /// Sends `input` to the program of the pane on show, after any input sent before it,
    /// and scrolls to the bottom to show where it goes. Does nothing if no pane is shown.
    /// Input a pane can't take, because its program ended, is dropped.
    public func send(_ input: PaneInput) {
        guard let shownPane else { return }
        inputs.yield((shownPane, input))
        scrollToBottom()
    }

    /// Forgets ``refusedInput``, once the user has been told.
    public func dismissRefusedInput() {
        refusedInput = nil
    }

    /// Whether `error` lost input in a way the user expects: the program ended, or the
    /// daemon was away.
    private static func isExpectedLoss(_ error: DaemonClientError) -> Bool {
        switch error {
        case .notConnected, .disconnected: true
        case .daemon(let error): error.code == .paneExited || error.code == .paneNotFound
        case .refused, .daemonNotStarted, .unreachable, .requestTooLarge: false
        }
    }

    /// Tells the daemon the view drew the latest screen of the pane on show, so it sends
    /// the next update. The view calls it after each frame it draws; it does nothing if
    /// no update was taken since the last call.
    public func screenDrawn() {
        guard updateUndrawn, let shownPane else { return }
        updateUndrawn = false
        Task {
            // Failing only when the daemon is gone; attaching again on reconnecting starts
            // the updates afresh.
            _ = try? await client.send(.screenShown(.with { $0.paneID = shownPane.rawValue }))
        }
    }

    /// Scrolls the pane on show by `rows` rows, fractions included: positive goes back
    /// through the scrollback toward older rows. Scrolling stops at the oldest row the
    /// pane keeps, and at the bottom, where the view follows the screen again.
    public func scroll(by rows: Double) {
        scrollback.scroll(by: rows)
        showScrollback()
    }

    /// Scrolls the pane on show to the bottom, where the view follows the screen.
    public func scrollToBottom() {
        scrollback.scrollToBottom()
        showScrollback()
    }

    /// Tells the store the view's size in cells. Once it has stayed the same for
    /// ``resizeDelay``, the pane on show is resized to it.
    public func fit(_ size: GridSize) {
        guard size != viewSize else { return }
        viewSize = size
        fitting?.cancel()
        fitting = Task { [clock] in
            do {
                try await clock.sleep(for: Self.resizeDelay)
            } catch {
                return  // A newer size replaced this one.
            }
            await resizeShownPaneToView()
        }
    }

    /// Resizes a pane's screen. Its program learns the new size, and the pane's next
    /// update has every row at that size.
    ///
    /// - Throws: ``DaemonClientError``, such as `PANE_NOT_FOUND` if the pane is gone.
    public func resize(_ pane: PaneID, to size: GridSize) async throws {
        let result = try await client.send(
            .resizePane(
                .with {
                    $0.paneID = pane.rawValue
                    $0.size = size.wire
                }))
        guard case .done = result else { unexpected(result, for: "resizing a pane") }
        updatePane(pane) { $0.size = size }
    }

    /// Resizes the pane on show to the view's size, if they differ.
    private func resizeShownPaneToView() async {
        guard let shownPane, let viewSize, pane(shownPane)?.size != viewSize else { return }
        // Failing is fine: the pane ended, or the daemon went away and the size is
        // sent again on showing the pane after reconnecting.
        try? await resize(shownPane, to: viewSize)
    }

    // MARK: - Mirroring

    /// Reads `events` until they end, building screens off the main thread and handing
    /// everything else to `store`.
    @concurrent
    private static func mirror(
        _ events: DaemonEvents, into store: WorkspaceStore, colors: TerminalColors
    ) async {
        // A screen per pane whose updates the store took. A pane's first update after
        // attaching lists every row, so a screen dropped here is rebuilt in full.
        var screens: [PaneID: PaneScreen] = [:]
        for await event in events {
            switch event {
            case .screenUpdated(let update):
                let pane = PaneID(update.paneID)
                var screen = screens.removeValue(forKey: pane) ?? PaneScreen(colors: colors)
                let snapshot = screen.apply(update)
                let taken = await store.take(
                    snapshot, history: RowHistory(update), of: pane, size: GridSize(update.size))
                if taken {
                    screens[pane] = screen
                }
            case .connected(let info):
                await store.connected(to: info)
            case .disconnected(let error):
                screens.removeAll()
                await store.disconnected(because: error)
            case .titleChanged(let change):
                await store.updatePane(PaneID(change.paneID)) {
                    $0.title = change.title.isEmpty ? nil : change.title
                }
            case .paneExited(let exit):
                screens[PaneID(exit.paneID)] = nil
                await store.updatePane(PaneID(exit.paneID)) {
                    $0.exitStatus = ExitStatus(exit.status)
                }
            case .paneClosed(let closed):
                screens[PaneID(closed.paneID)] = nil
                await store.closed(PaneID(closed.paneID), failed: closed.failed)
            }
        }
    }

    /// Shows `snapshot` if it's of the pane on show, and returns whether it was.
    private func take(
        _ snapshot: ScreenSnapshot, history: RowHistory, of pane: PaneID, size: GridSize
    ) -> Bool {
        guard pane == shownPane else { return false }
        updateUndrawn = true
        scrollback.show(snapshot, history: history)
        fetchFailed = false
        showScrollback()
        // Only when it changed: every write to `sessions` notifies whoever observes it.
        if self.pane(pane)?.size != size {
            updatePane(pane) { $0.size = size }
        }
        return true
    }

    /// Follows the daemon in closing `pane`: marks it failed, as the daemon lists failed
    /// panes, or else removes it, with its session if it was the last pane there. If it
    /// was on show, shows the first other pane whose program still runs, or none.
    private func closed(_ pane: PaneID, failed: Bool) async {
        if failed {
            updatePane(pane) { $0.failed = true }
        } else {
            remove(pane)
        }
        guard pane == shownPane else { return }
        // Failing leaves no pane on show, as when there's none left to show.
        try? await show(firstRunningPane?.id)
    }

    /// Mirrors a newly connected daemon: lists its sessions, and attaches to the pane on
    /// show again if it's still there. Events wait meanwhile, so the pane's first update
    /// finds it shown. ``connection`` says `connected` only once that's done, so whoever
    /// acts on it sees the daemon's sessions.
    private func connected(to info: DaemonInfo) async {
        do {
            try await refreshSessions()
            if let shownPane, try await !reattach(shownPane) {
                self.shownPane = nil
                clearScreen()
            }
            connection = .connected(info)
            await resizeShownPaneToView()
        } catch {
            // The connection was lost again; the next `connected` tries again.
        }
    }

    /// Attaches to `pane` again after reconnecting, and returns whether it's still there
    /// to show.
    private func reattach(_ pane: PaneID) async throws -> Bool {
        guard self.pane(pane) != nil else { return false }
        do {
            try await attach(pane)
            return true
        } catch DaemonClientError.daemon(let error)
            where error.code == .paneNotFound || error.code == .paneExited
        {
            // Killed just after the listing; list again without it.
            try await refreshSessions()
            return false
        }
    }

    /// Forgets the screen and scrollback of the pane that was on show.
    private func clearScreen() {
        scrollback = Scrollback(colors: colors)
        fetching?.cancel()
        fetching = nil
        fetchFailed = false
        screen = nil
    }

    /// Shows what ``scrollback`` has for the view, and fetches the rows it needs next.
    private func showScrollback() {
        screen = scrollback.screen
        fetchRows()
    }

    /// Fetches the rows ``scrollback`` needs next, unless a fetch is under way or the
    /// last one failed; each fetch that arrives starts the next.
    private func fetchRows() {
        guard fetching == nil, !fetchFailed, let pane = shownPane,
            let (generation, rows) = scrollback.rowsToFetch()
        else { return }
        fetching = Task {
            let result = try? await client.send(
                .fetchRows(
                    .with {
                        $0.paneID = pane.rawValue
                        $0.historyGeneration = generation
                        $0.firstRow = rows.lowerBound
                        $0.count = UInt32(rows.count)
                    }))
            // A cancelled fetch belongs to a pane no longer on show; leave the state, which
            // is the next pane's, alone.
            guard !Task.isCancelled else { return }
            // A renumbering (HISTORY_CHANGED) is followed by an update with the new
            // generation; other failures wait for the next change too.
            guard case .rows(let fetched) = result else {
                fetching = nil
                fetchFailed = true
                return
            }
            let rows = await Self.decode(fetched.rows, colors: colors)
            guard !Task.isCancelled else { return }
            scrollback.insert(rows, from: fetched.firstRow, generation: fetched.historyGeneration)
            fetching = nil
            showScrollback()
        }
    }

    /// The cells of `rows`, decoded off the main thread.
    @concurrent
    private static func decode(_ rows: [WireRow], colors: TerminalColors) async -> [[Cell]] {
        let decoder = RowDecoder(colors: colors)
        return rows.map(decoder.cells(of:))
    }

    private func disconnected(because error: DaemonClientError) {
        connection = .disconnected(error)
    }

    /// Replaces ``sessions`` with the daemon's list.
    private func refreshSessions() async throws {
        let result = try await client.send(.listSessions(.init()))
        guard case .sessions(let list) = result else { unexpected(result, for: "listing sessions") }
        sessions = list.sessions.map(Session.init)
    }

    private func attach(_ pane: PaneID) async throws {
        let result = try await client.send(
            .attach(
                .with {
                    $0.paneID = pane.rawValue
                    $0.paced = true
                }))
        guard case .done = result else { unexpected(result, for: "attaching to a pane") }
    }

    /// Removes `pane` from ``sessions``, with its session if it was the last pane there.
    private func remove(_ pane: PaneID) {
        for session in sessions.indices {
            sessions[session].panes.removeAll { $0.id == pane }
        }
        sessions.removeAll { $0.panes.isEmpty }
    }

    /// Applies `change` to `pane` in ``sessions``, if it's listed.
    private func updatePane(_ pane: PaneID, _ change: (inout Pane) -> Void) {
        for session in sessions.indices {
            if let index = sessions[session].panes.firstIndex(where: { $0.id == pane }) {
                change(&sessions[session].panes[index])
                return
            }
        }
    }

    /// Stops the app on an answer the protocol doesn't allow for a request: a bug in the
    /// daemon or in this store.
    private func unexpected(_ result: WireReply.OneOf_Result, for action: String) -> Never {
        preconditionFailure("the daemon answered \(result) to \(action)")
    }
}
