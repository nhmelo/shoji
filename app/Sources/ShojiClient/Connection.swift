import Foundation
import Network

/// One open socket to a daemon: bytes out in order, bytes in as they arrive.
///
/// This is where Network.framework's callbacks become async calls; nothing else in the
/// module touches it.
final class Connection: Sendable {
    /// How much is read from the socket at a time.
    private static let readChunk = 64 * 1024

    /// What came of trying to connect.
    enum Opening {
        case connected(Connection)
        /// No daemon is listening: there's no socket, or one a stopped daemon left behind.
        case nobodyListening
        case failed(reason: String)
    }

    private let connection: NWConnection
    private let queue = DispatchQueue(label: "shoji daemon connection")

    private init(_ connection: NWConnection) {
        self.connection = connection
    }

    /// Connects to the socket at `socket`.
    static func open(_ socket: URL) async -> Opening {
        let connection = NWConnection(to: .unix(path: socket.path), using: .tcp)
        let opened = Connection(connection)
        let opening = await withCheckedContinuation {
            (continuation: CheckedContinuation<Opening, Never>) in
            // The handler runs on `queue`, one call at a time, so this flag needs no lock.
            nonisolated(unsafe) var resumed = false
            connection.stateUpdateHandler = { state in
                let outcome: Opening? =
                    switch state {
                    case .ready:
                        .connected(opened)
                    case .waiting(.posix(.ENOENT)), .waiting(.posix(.ECONNREFUSED)),
                        .failed(.posix(.ENOENT)), .failed(.posix(.ECONNREFUSED)):
                        .nobodyListening
                    case .waiting(let error), .failed(let error):
                        .failed(reason: error.localizedDescription)
                    case .cancelled:
                        .failed(reason: "the connection was cancelled")
                    default:
                        nil
                    }
                guard let outcome, !resumed else { return }
                resumed = true
                continuation.resume(returning: outcome)
            }
            connection.start(queue: opened.queue)
        }
        if case .connected = opening {
            // Later state changes show up as failed sends and receives.
            connection.stateUpdateHandler = nil
        } else {
            connection.cancel()
        }
        return opening
    }

    /// Queues `bytes` to be written after everything queued before. A failed write ends
    /// the connection, which ``receive()`` then reports.
    func send(_ bytes: Data) {
        connection.send(
            content: bytes,
            completion: .contentProcessed { [connection] error in
                if error != nil { connection.cancel() }
            })
    }

    /// Waits for bytes from the daemon. Returns `nil` once the daemon has closed the
    /// connection.
    ///
    /// - Throws: `NWError` when the connection fails or is closed from this side.
    func receive() async throws -> Data? {
        try await withCheckedThrowingContinuation { continuation in
            connection.receive(minimumIncompleteLength: 1, maximumLength: Self.readChunk) {
                data, _, isComplete, error in
                if let data, !data.isEmpty {
                    continuation.resume(returning: data)
                } else if let error {
                    continuation.resume(throwing: error)
                } else if isComplete {
                    continuation.resume(returning: nil)
                } else {
                    continuation.resume(returning: Data())
                }
            }
        }
    }

    /// Closes the connection. A pending ``receive()`` throws.
    func close() {
        connection.cancel()
    }
}
