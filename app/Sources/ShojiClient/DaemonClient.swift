import Foundation
import ShojiProtocol

/// The app's connection to its daemon, kept up for as long as the client runs.
///
/// ``start()`` connects to the endpoint's socket, starting the daemon when nothing answers
/// there, and introduces the client. From then on, ``send(_:)`` carries out requests and
/// ``events`` reports what attached panes do. When the connection ends (the daemon
/// stopped, crashed or was upgraded), the client reports it, waits a moment and connects
/// again, starting a new daemon if it has to; requests in flight fail, and so do requests
/// sent before it's back.
///
/// Requests go to the daemon in the order they're sent, so input reaches a pane in order.
public actor DaemonClient: DaemonClientProtocol {
    /// How long a started daemon gets to answer on its socket.
    private static let startTimeout = Duration.seconds(5)
    /// How much of that is left once the started daemon exits: another client's daemon
    /// may have won the race to start and still be coming up.
    private static let afterExitTimeout = Duration.seconds(1)
    /// How often the socket is tried while a daemon starts.
    private static let connectInterval = Duration.milliseconds(10)
    /// The wait before connecting again after losing a connection, doubled after each
    /// failed attempt up to ``maximumReconnectDelay``.
    static let reconnectDelay = Duration.milliseconds(250)
    private static let maximumReconnectDelay = Duration.seconds(8)

    /// What the daemon and attached panes do, in order. See ``DaemonEvents``.
    public nonisolated let events: DaemonEvents

    private let endpoint: DaemonEndpoint
    private let hello: WireClientHello
    private let clock: any Clock<Duration>
    private let continuation: DaemonEvents.Continuation

    private var connection: Connection?
    /// A connection open but not yet introduced, so ``stop()`` can close it.
    private var introducing: Connection?
    private var replies: [UInt64: CheckedContinuation<WireReply.OneOf_Result?, any Error>] = [:]
    private var lastRequestID: UInt64 = 0
    private var running: Task<Void, Never>?

    /// Creates a client for the daemon at `endpoint`. It does nothing until ``start()``.
    ///
    /// - Parameters:
    ///   - endpoint: Where the daemon listens, and how to start it.
    ///   - clientName: Who the client is, such as `app`, for the daemon's log.
    ///   - buildID: The client's build, so either side can say "the daemon is a different
    ///     build" in plain words.
    ///   - clock: Times the waits before reconnecting.
    public init(
        endpoint: DaemonEndpoint, clientName: String, buildID: String,
        clock: any Clock<Duration> = ContinuousClock()
    ) {
        self.endpoint = endpoint
        self.clock = clock
        hello = .with {
            $0.version = .current
            $0.buildID = buildID
            $0.clientName = clientName
        }
        (events, continuation) = DaemonEvents.makeStream()
    }

    /// Starts connecting, and keeps a connection until ``stop()``. Starting a client again
    /// does nothing.
    public func start() {
        guard running == nil else { return }
        running = Task { await self.keepConnected() }
    }

    /// Closes the connection for good. Requests waiting for a reply fail, and ``events``
    /// ends. The daemon keeps running.
    public func stop() {
        running?.cancel()
        introducing?.close()
        connection?.close()
        disconnect(because: .notConnected)
        continuation.finish()
    }

    /// Sends a request and waits for the daemon's answer.
    ///
    /// - Throws: ``DaemonClientError/daemon(_:)`` with the daemon's error if it refused
    ///   the request; ``DaemonClientError/notConnected`` or
    ///   ``DaemonClientError/disconnected(reason:)`` if there's no connection to send it
    ///   on or it ended before the answer came; and
    ///   ``DaemonClientError/requestTooLarge(bytes:)``.
    public func send(_ body: WireRequest.OneOf_Body) async throws -> WireReply.OneOf_Result {
        guard let connection else { throw DaemonClientError.notConnected }
        lastRequestID += 1
        let id = lastRequestID
        let message = WireClientMessage.with {
            $0.request = .with {
                $0.id = id
                $0.body = body
            }
        }
        let frame = try Self.frame(message)
        // The reply can't arrive before the request is registered: both happen here,
        // before this actor suspends.
        let result = try await withCheckedThrowingContinuation { continuation in
            replies[id] = continuation
            connection.send(frame)
        }
        switch result {
        case .error(let error):
            throw DaemonClientError.daemon(DaemonError(error))
        case .some(let result):
            return result
        case nil:
            throw DaemonClientError.disconnected(reason: "the daemon sent an empty reply")
        }
    }

    /// Connects, serves the connection until it ends, and does it again, until cancelled.
    private func keepConnected() async {
        var failures = 0
        while !Task.isCancelled {
            do {
                let (connection, reader, info) = try await connect()
                // Stopped while the daemon answered.
                guard !Task.isCancelled else {
                    connection.close()
                    return
                }
                failures = 0
                self.connection = connection
                continuation.yield(.connected(info))
                let reason = await serve(connection, reader: reader)
                connection.close()
                disconnect(because: .disconnected(reason: reason))
            } catch is CancellationError {
                return
            } catch {
                failures += 1
                // `connect` throws only DaemonClientError and CancellationError.
                let error = error as? DaemonClientError ?? .disconnected(reason: "\(error)")
                disconnect(because: error)
            }
            guard !Task.isCancelled else { return }
            let delay = min(
                Self.reconnectDelay * (1 << min(failures, 5)), Self.maximumReconnectDelay)
            do {
                try await clock.sleep(for: delay)
            } catch {
                return
            }
        }
    }

    /// Forgets the connection, fails the requests waiting on it, and reports `error`.
    private func disconnect(because error: DaemonClientError) {
        connection = nil
        let waiting = replies
        replies.removeAll()
        for continuation in waiting.values {
            continuation.resume(throwing: error)
        }
        continuation.yield(.disconnected(error))
    }

    /// Connects to the daemon, starting one if nothing answers, and introduces the client.
    /// Returns the connection, the reader holding any bytes that came after the daemon's
    /// hello, and who the daemon is.
    private func connect() async throws -> (Connection, FrameReader, DaemonInfo) {
        var started: LaunchedDaemon?
        var deadline: ContinuousClock.Instant?
        while true {
            try Task.checkCancellation()
            switch await Connection.open(endpoint.socket) {
            case .connected(let connection):
                guard !Task.isCancelled else {
                    connection.close()
                    throw CancellationError()
                }
                introducing = connection
                defer { introducing = nil }
                let (reader, info) = try await introduce(connection)
                return (connection, reader, info)
            case .failed(let reason):
                throw DaemonClientError.unreachable(socket: endpoint.socket.path, reason: reason)
            case .nobodyListening:
                break
            }
            // These waits poll a real process as it starts, so they're in real time.
            let now = ContinuousClock.now
            guard let daemon = started else {
                started = try LaunchedDaemon(
                    executable: endpoint.executable, arguments: endpoint.arguments)
                deadline = now + Self.startTimeout
                continue
            }
            if daemon.hasExited, let current = deadline {
                deadline = min(current, now + Self.afterExitTimeout)
            }
            if let deadline, now >= deadline {
                daemon.kill()
                throw DaemonClientError.daemonNotStarted(
                    executable: endpoint.executable.path, stderr: daemon.stderr)
            }
            try await Task.sleep(for: Self.connectInterval)
        }
    }

    /// Says hello on a new connection and checks the daemon's answer.
    private func introduce(_ connection: Connection) async throws -> (FrameReader, DaemonInfo) {
        connection.send(try Self.frame(WireClientMessage.with { $0.hello = hello }))
        var reader = FrameReader()
        while let bytes = try await receive(connection) {
            reader.push(bytes)
            guard let message = try decode(&reader) else { continue }
            guard case .hello(let answer) = message.message else {
                connection.close()
                throw DaemonClientError.disconnected(reason: "the daemon didn't answer the hello")
            }
            if answer.hasRefusal {
                connection.close()
                throw DaemonClientError.refused(DaemonError(answer.refusal))
            }
            precondition(
                answer.version.isCompatible(with: .current),
                "the daemon accepted a client of another major version")
            return (reader, DaemonInfo(buildID: answer.buildID, version: answer.version))
        }
        throw DaemonClientError.disconnected(reason: "the daemon closed the connection")
    }

    /// Hands out the connection's replies and events until it ends, and says why it did.
    /// `reader` holds what was read from it so far.
    private func serve(_ connection: Connection, reader: FrameReader) async -> String {
        var reader = reader
        do {
            while true {
                while let message = try decode(&reader) {
                    switch message.message {
                    case .reply(let reply):
                        replies.removeValue(forKey: reply.requestID)?.resume(
                            returning: reply.result)
                    case .event(let event):
                        if let event = DaemonEvent(event) { continuation.yield(event) }
                    case .hello, nil:
                        return "the daemon sent a message out of turn"
                    }
                }
                guard let bytes = try await receive(connection) else {
                    return "the daemon closed the connection"
                }
                reader.push(bytes)
            }
        } catch let error as DaemonClientError {
            if case .disconnected(let reason) = error { return reason }
            return error.localizedDescription
        } catch {
            return "\(error)"
        }
    }

    private static func frame(_ message: WireClientMessage) throws(DaemonClientError) -> Data {
        do {
            return try encodeFrame(message)
        } catch .tooLarge(let bytes) {
            throw .requestTooLarge(bytes: bytes)
        } catch {
            preconditionFailure("encoding a message fails only for its size: \(error)")
        }
    }

    private func receive(_ connection: Connection) async throws -> Data? {
        do {
            return try await connection.receive()
        } catch {
            throw DaemonClientError.disconnected(reason: error.localizedDescription)
        }
    }

    private func decode(_ reader: inout FrameReader) throws -> WireDaemonMessage? {
        do {
            return try reader.next(WireDaemonMessage.self)
        } catch {
            throw DaemonClientError.disconnected(reason: "the daemon sent a garbled message")
        }
    }
}

extension DaemonEvent {
    /// The event `event` reports, or `nil` for a kind this build doesn't know.
    fileprivate init?(_ event: WireEvent) {
        switch event.event {
        case .screenUpdate(let update): self = .screenUpdated(update)
        case .titleChanged(let change): self = .titleChanged(change)
        case .paneExited(let exit): self = .paneExited(exit)
        case .paneClosed(let closed): self = .paneClosed(closed)
        case nil: return nil
        }
    }
}
