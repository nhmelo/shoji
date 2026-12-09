import Observation
import ShojiClient
import ShojiProtocol
import TerminalRendering

/// The app's mirror of its daemon: the sessions, the pane on show and its screen.
///
/// The store changes only to follow the daemon: its events, and its answers to the
/// requests the intents below send. Views read it and call the intents; they never
/// change it themselves. The daemon tells clients about the panes they attach to, not
/// about sessions, so the session list is refreshed on connecting and after this
/// store's own changes, and changes other clients make show up at the next refresh.
///
/// Screen updates become snapshots off the main thread, one per update the client
/// hands over; a store that falls behind gets fewer, merged updates, never a backlog.
@MainActor
@Observable
public final class WorkspaceStore {
    /// Whether there is a daemon to mirror.
    public private(set) var connection: ConnectionState = .connecting

    /// The daemon's sessions, in the order it lists them, as of the last refresh.
    public private(set) var sessions: [Session] = []

    /// The pane on show, whose screen ``screen`` holds, or `nil` for none.
    public private(set) var shownPane: PaneID?

    /// The latest screen of ``shownPane``, or `nil` until its first update arrives.
    public private(set) var screen: ScreenSnapshot?

    @ObservationIgnored private let client: any DaemonClientProtocol
    @ObservationIgnored private let colors: TerminalColors
    @ObservationIgnored private var mirroring: Task<Void, Never>?

    /// Creates a store that mirrors the daemon `client` connects to. It does nothing
    /// until ``start()``.
    ///
    /// - Parameters:
    ///   - client: The connection to the daemon. The store is its events' only reader.
    ///   - colors: The colors screens use where their programs set none.
    public init(client: any DaemonClientProtocol, colors: TerminalColors = .standard) {
        self.client = client
        self.colors = colors
    }

    /// Starts the client and mirrors its daemon until the client stops. Starting again
    /// does nothing.
    public func start() async {
        guard mirroring == nil else { return }
        let events = client.events
        let colors = colors
        mirroring = Task { await Self.mirror(events, into: self, colors: colors) }
        await client.start()
    }

    // MARK: - Intents

    /// Creates a session running the user's login shell, and adds it to ``sessions``.
    ///
    /// - Parameters:
    ///   - name: Its name, or `nil` to let the daemon name it after its id.
    ///   - size: Its pane's size.
    /// - Returns: The new session.
    /// - Throws: ``DaemonClientError``, such as the daemon's `NAME_TAKEN` refusal.
    @discardableResult
    public func createSession(named name: String? = nil, size: GridSize) async throws -> Session {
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
            screen = nil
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
        screen = nil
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
                if await store.take(snapshot, of: pane, size: GridSize(update.size)) {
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
            }
        }
    }

    /// Shows `snapshot` if it's of the pane on show, and returns whether it was.
    private func take(_ snapshot: ScreenSnapshot, of pane: PaneID, size: GridSize) -> Bool {
        guard pane == shownPane else { return false }
        screen = snapshot
        // Only when it changed: every write to `sessions` notifies whoever observes it.
        if !sessions.contains(where: { $0.panes.contains { $0.id == pane && $0.size == size } }) {
            updatePane(pane) { $0.size = size }
        }
        return true
    }

    /// Mirrors a newly connected daemon: lists its sessions, and attaches to the pane on
    /// show again if it's still there. Events wait meanwhile, so the pane's first update
    /// finds it shown.
    private func connected(to info: DaemonInfo) async {
        connection = .connected(info)
        do {
            try await refreshSessions()
            if let shownPane {
                if sessions.contains(where: { $0.panes.contains { $0.id == shownPane } }) {
                    try await attach(shownPane)
                } else {
                    self.shownPane = nil
                    screen = nil
                }
            }
        } catch {
            // The connection was lost again; the next `connected` tries again.
        }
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
        let result = try await client.send(.attach(.with { $0.paneID = pane.rawValue }))
        guard case .done = result else { unexpected(result, for: "attaching to a pane") }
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
