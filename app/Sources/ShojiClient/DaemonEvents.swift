import ShojiProtocol
import Synchronization

/// Something the client learned from or about its daemon.
public enum DaemonEvent: Sendable, Equatable {
    /// The client connected to a daemon, its first or a new one after losing the last.
    /// Nothing from an earlier connection carries over: list the sessions and attach to
    /// panes again.
    case connected(DaemonInfo)

    /// The client lost its daemon, or couldn't reach one, and will try again shortly.
    /// Requests fail with ``DaemonClientError/notConnected`` until the next `connected`.
    case disconnected(DaemonClientError)

    /// The latest state of an attached pane's screen. Rows not listed are unchanged since
    /// the pane's previous update; every row is listed in the first update after
    /// attaching and whenever the size changes.
    case screenUpdated(WireScreenUpdate)

    /// An attached pane's program set its title.
    case titleChanged(WireTitleChanged)

    /// An attached pane's program ended.
    case paneExited(WirePaneExited)

    /// An attached pane is gone, killed or failed, and no more events come for it.
    case paneClosed(WirePaneClosed)
}

/// The daemon a client connected to.
public struct DaemonInfo: Sendable, Equatable {
    /// The daemon's build, such as `0.1.0+e70ff51af28a`.
    public let buildID: String

    /// The protocol version it speaks. Its major version is this build's.
    public let version: WireProtocolVersion

    /// Describes a daemon, such as one a stand-in for ``DaemonClient`` pretends to reach.
    public init(buildID: String, version: WireProtocolVersion) {
        self.buildID = buildID
        self.version = version
    }
}

/// The events of one client, in order, for one consumer at a time.
///
/// Events wait here until they're consumed, and how many can wait is bounded by the
/// panes attached rather than by time: a pane's waiting screen updates merge into one
/// with the latest contents of every row that changed, and its waiting title changes into
/// the latest. So a consumer that falls behind gets the latest state, never a backlog.
/// Losing the daemon drops the pane events still waiting, since they describe panes that
/// are gone.
public struct DaemonEvents: AsyncSequence, Sendable {
    let mailbox: EventMailbox

    /// Makes events that the returned continuation posts, merged as described above,
    /// such as for a stand-in for ``DaemonClient`` in tests.
    public static func makeStream() -> (events: DaemonEvents, continuation: Continuation) {
        let mailbox = EventMailbox()
        return (DaemonEvents(mailbox: mailbox), Continuation(mailbox: mailbox))
    }

    /// Posts events to a ``DaemonEvents``.
    public struct Continuation: Sendable {
        let mailbox: EventMailbox

        /// Adds `event`, merging it into a waiting event of the same pane where it can.
        public func yield(_ event: DaemonEvent) {
            mailbox.post(event)
        }

        /// Ends the events, dropping any still waiting: the consumer gets `nil` from now on.
        public func finish() {
            mailbox.finish()
        }
    }

    /// An iterator over the events. Iterators share the events: each event goes to one.
    public func makeAsyncIterator() -> Iterator {
        Iterator(mailbox: mailbox)
    }

    /// Waits for the next event.
    public struct Iterator: AsyncIteratorProtocol {
        let mailbox: EventMailbox

        /// The next event, or `nil` once the client has stopped or the waiting task is
        /// cancelled.
        public mutating func next() async -> DaemonEvent? {
            await mailbox.next()
        }

        /// The next event, as ``next()``, waiting on the caller's actor.
        public mutating func next(isolation actor: isolated (any Actor)?) async -> DaemonEvent? {
            await mailbox.next()
        }
    }
}

/// Where a client posts events and its consumer takes them. See ``DaemonEvents``.
final class EventMailbox: Sendable {
    private struct State {
        var waiting: [DaemonEvent] = []
        var consumer: CheckedContinuation<DaemonEvent?, Never>?
        var finished = false
    }

    private let state = Mutex(State())

    /// Adds `event`, merging it into a waiting event of the same pane where it can.
    func post(_ event: DaemonEvent) {
        let consumer: CheckedContinuation<DaemonEvent?, Never>? = state.withLock { state in
            guard !state.finished else { return nil }
            if let consumer = state.consumer {
                state.consumer = nil
                return consumer
            }
            state.waiting.add(event)
            return nil
        }
        consumer?.resume(returning: event)
    }

    /// Ends the events: the consumer's `next()` returns `nil` from now on.
    func finish() {
        let consumer = state.withLock { state in
            state.finished = true
            state.waiting.removeAll()
            defer { state.consumer = nil }
            return state.consumer
        }
        consumer?.resume(returning: nil)
    }

    /// The oldest waiting event, waiting for one if there's none.
    func next() async -> DaemonEvent? {
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                let ready: DaemonEvent?? = state.withLock { state in
                    if !state.waiting.isEmpty { return .some(state.waiting.removeFirst()) }
                    if state.finished || Task.isCancelled { return .some(nil) }
                    precondition(state.consumer == nil, "DaemonEvents has one consumer at a time")
                    state.consumer = continuation
                    return .none
                }
                if case .some(let event) = ready { continuation.resume(returning: event) }
            }
        } onCancel: {
            let consumer = state.withLock { state in
                defer { state.consumer = nil }
                return state.consumer
            }
            consumer?.resume(returning: nil)
        }
    }
}

extension [DaemonEvent] {
    /// Appends `event`, or merges it into the waiting event it supersedes.
    fileprivate mutating func add(_ event: DaemonEvent) {
        switch event {
        case .screenUpdated(let update):
            if let index = firstIndex(where: { $0.screenUpdate?.paneID == update.paneID }),
                case .screenUpdated(let waiting) = self[index]
            {
                self[index] = .screenUpdated(waiting.merged(with: update))
                return
            }
        case .titleChanged(let change):
            if let index = firstIndex(where: { $0.titleChange?.paneID == change.paneID }) {
                self[index] = event
                return
            }
        case .disconnected:
            removeAll { $0.isAboutAPane }
        case .connected, .paneExited, .paneClosed:
            break
        }
        append(event)
    }
}

extension DaemonEvent {
    fileprivate var screenUpdate: WireScreenUpdate? {
        if case .screenUpdated(let update) = self { update } else { nil }
    }

    fileprivate var titleChange: WireTitleChanged? {
        if case .titleChanged(let change) = self { change } else { nil }
    }

    fileprivate var isAboutAPane: Bool {
        switch self {
        case .screenUpdated, .titleChanged, .paneExited, .paneClosed: true
        case .connected, .disconnected: false
        }
    }
}

extension WireScreenUpdate {
    /// This update followed by `later`, as one: `later`'s size, cursor and row numbers,
    /// and the latest contents of every row either lists.
    fileprivate func merged(with later: WireScreenUpdate) -> WireScreenUpdate {
        // A new size lists every row, so nothing from before it is current.
        guard size == later.size else { return later }
        var rows = Dictionary(rows.map { ($0.index, $0) }, uniquingKeysWith: { _, last in last })
        for row in later.rows {
            rows[row.index] = row
        }
        var merged = later
        merged.rows = rows.values.sorted { $0.index < $1.index }
        return merged
    }
}
