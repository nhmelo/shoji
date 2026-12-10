import ShojiClient
import ShojiProtocol
import Testing

/// A stand-in for ``DaemonClient`` with a pretend daemon: it answers the requests the
/// store sends from a list of sessions, and the test posts events and connects and
/// disconnects it.
actor FakeDaemonClient: DaemonClientProtocol {
    nonisolated let events: DaemonEvents
    private let continuation: DaemonEvents.Continuation

    /// The pretend daemon's sessions.
    var sessions: [WireSession] = []
    /// Every request sent, in order.
    private(set) var requests: [WireRequest.OneOf_Body] = []
    /// The panes attached to and not detached from since.
    private(set) var attachments: Set<UInt64> = []
    /// A pane to end just after the next listing, as another client might.
    private var endingAfterListing: UInt64?
    /// The panes that were ended, which the daemon tells from panes that never were.
    private var ended: Set<UInt64> = []
    /// What to refuse the next input with, if anything.
    private var inputRefusal: DaemonClientError?
    private(set) var started = false
    private var isConnected = false
    private var lastID: UInt64 = 0
    /// Every pane's history: its generation, oldest row and top row. Its scrollback rows
    /// read `h` and their number.
    private var history = (generation: UInt64(1), oldestRow: UInt64(0), topRow: UInt64(0))

    init() {
        (events, continuation) = DaemonEvents.makeStream()
    }

    func start() {
        started = true
    }

    func send(_ body: WireRequest.OneOf_Body) throws -> WireReply.OneOf_Result {
        requests.append(body)
        guard isConnected else { throw DaemonClientError.notConnected }
        switch body {
        case .listSessions:
            let listed = sessions
            if let ending = endingAfterListing {
                endingAfterListing = nil
                end(ending)
            }
            return .sessions(.with { $0.sessions = listed })
        case .createSession(let create):
            lastID = max(lastID, sessions.map(\.id).max() ?? 0) + 1
            let session = WireSession.with { session in
                session.id = lastID
                session.name = create.name.isEmpty ? "\(lastID)" : create.name
                session.panes = [
                    .with {
                        $0.id = 100 + lastID
                        $0.size = create.size
                    }
                ]
            }
            sessions.append(session)
            return .session(session)
        case .killSession(let kill):
            guard let session = sessions.first(where: { $0.id == kill.sessionID }) else {
                throw Self.error(.sessionNotFound)
            }
            for pane in session.panes { end(pane.id) }
            return .done(.init())
        case .killPane(let kill):
            guard pane(kill.paneID) != nil else { throw missing(kill.paneID) }
            end(kill.paneID)
            return .done(.init())
        case .attach(let attach):
            guard pane(attach.paneID) != nil else { throw missing(attach.paneID) }
            attachments.insert(attach.paneID)
            return .done(.init())
        case .detach(let detach):
            attachments.remove(detach.paneID)
            return .done(.init())
        case .sendInput:
            if let refusal = inputRefusal {
                inputRefusal = nil
                throw refusal
            }
            return .done(.init())
        case .screenShown:
            return .done(.init())
        case .fetchRows(let fetch):
            guard let (session, index) = pane(fetch.paneID) else { throw missing(fetch.paneID) }
            guard fetch.historyGeneration == history.generation else {
                throw Self.error(.historyChanged)
            }
            let columns = Int(sessions[session].panes[index].size.columns)
            let first = max(fetch.firstRow, history.oldestRow)
            let end = min(fetch.firstRow + UInt64(fetch.count), history.topRow)
            return .rows(
                .with {
                    $0.historyGeneration = history.generation
                    $0.firstRow = first
                    $0.rows = (first..<max(first, end)).map { row("h\($0)", columns: columns) }
                })
        case .resizePane(let resize):
            guard let (session, index) = pane(resize.paneID) else { throw missing(resize.paneID) }
            sessions[session].panes[index].size = resize.size
            return .done(.init())
        default:
            Issue.record("the store sent an unexpected request: \(body)")
            throw DaemonClientError.notConnected
        }
    }

    /// Adds a session with one pane of `size` to the pretend daemon.
    func addSession(id: UInt64, name: String, pane: UInt64, size: WireGridSize) {
        sessions.append(
            .with { session in
                session.id = id
                session.name = name
                session.panes = [
                    .with {
                        $0.id = pane
                        $0.size = size
                    }
                ]
            })
    }

    /// Says `job` runs in the foreground of `pane`, without telling the store, as the
    /// daemon does.
    func setForegroundJob(_ job: String, in pane: UInt64) {
        guard let (session, index) = self.pane(pane) else { return }
        sessions[session].panes[index].foregroundJob = job
    }

    /// Sets every pane's history (see ``history``).
    func setHistory(generation: UInt64, oldestRow: UInt64, topRow: UInt64) {
        history = (generation, oldestRow, topRow)
    }

    /// The rows fetched, in order.
    var fetches: [Range<UInt64>] {
        requests.compactMap {
            guard case .fetchRows(let fetch) = $0 else { return nil }
            return fetch.firstRow..<fetch.firstRow + UInt64(fetch.count)
        }
    }

    /// Refuses the next input with `error`.
    func refuseNextInput(with error: DaemonClientError) {
        inputRefusal = error
    }

    /// Ends `pane` just after the next listing, so the listing still has it.
    func endAfterListing(_ pane: UInt64) {
        endingAfterListing = pane
    }

    /// Ends every session, as another client might while this one isn't looking.
    func removeAllSessions() {
        for pane in sessions.flatMap(\.panes) { end(pane.id) }
    }

    /// Connects, as the real client does on reaching a daemon.
    func connect() {
        isConnected = true
        continuation.yield(.connected(DaemonInfo(buildID: "0.1.0+test", version: .current)))
    }

    /// Loses the daemon, as the real client does when its connection ends.
    func disconnect() {
        isConnected = false
        continuation.yield(.disconnected(.disconnected(reason: "the test hung up")))
    }

    /// Posts an event, as the real client does for attached panes.
    nonisolated func post(_ event: DaemonEvent) {
        continuation.yield(event)
    }

    /// The panes attached to, in order.
    var attached: [UInt64] {
        requests.compactMap { if case .attach(let attach) = $0 { attach.paneID } else { nil } }
    }

    /// Whether each attachment was paced, in order.
    var pacedAttachments: [Bool] {
        requests.compactMap { if case .attach(let attach) = $0 { attach.paced } else { nil } }
    }

    /// The panes the store said it had shown the latest updates of, in order.
    var screensShown: [UInt64] {
        requests.compactMap { if case .screenShown(let shown) = $0 { shown.paneID } else { nil } }
    }

    /// The panes detached from, in order.
    var detached: [UInt64] {
        requests.compactMap { if case .detach(let detach) = $0 { detach.paneID } else { nil } }
    }

    /// The input sent, in order, as `pane: input`.
    var inputs: [String] {
        requests.compactMap { request in
            guard case .sendInput(let send) = request, let input = send.input else { return nil }
            return switch input {
            case .key(let key): "\(send.paneID): key \(key.code) \(key.text)"
            case .text(let text): "\(send.paneID): text \(text)"
            case .paste(let text): "\(send.paneID): paste \(text)"
            }
        }
    }

    /// The resize requests, in order.
    var resizes: [WireResizePane] {
        requests.compactMap { if case .resizePane(let resize) = $0 { resize } else { nil } }
    }

    /// Removes `pane`, with its session if it was the last pane there.
    private func end(_ pane: UInt64) {
        guard let (session, index) = self.pane(pane) else { return }
        ended.insert(pane)
        sessions[session].panes.remove(at: index)
        if sessions[session].panes.isEmpty { sessions.remove(at: session) }
    }

    /// The daemon's refusal of a request for `pane`, which isn't there.
    private func missing(_ pane: UInt64) -> DaemonClientError {
        Self.error(ended.contains(pane) ? .paneExited : .paneNotFound)
    }

    private func pane(_ id: UInt64) -> (Int, Int)? {
        for (session, entry) in sessions.enumerated() {
            if let index = entry.panes.firstIndex(where: { $0.id == id }) {
                return (session, index)
            }
        }
        return nil
    }

    private static func error(_ code: WireErrorCode) -> DaemonClientError {
        .daemon(
            DaemonError(
                .with {
                    $0.code = code
                    $0.message = "not found"
                }))
    }
}
