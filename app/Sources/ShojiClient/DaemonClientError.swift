import Foundation
import ShojiProtocol

/// An error the daemon sent: a request it refused, or a connection it turned away.
public struct DaemonError: Error, Sendable, Equatable {
    /// What went wrong, for programs to match on.
    public let code: WireErrorCode

    /// What went wrong, in words for people.
    public let message: String

    /// Facts about it, such as the pane's id under `pane`.
    public let details: [String: String]

    /// Wraps an error the daemon sent, or one a stand-in for it makes up.
    public init(_ error: WireError) {
        code = error.code
        message = error.message
        details = error.details
    }
}

/// Why the client couldn't carry out a request or reach a daemon.
public enum DaemonClientError: Error, Sendable, Equatable {
    /// The client has no connection right now. It's connecting, or reconnecting after
    /// losing one, and reports `.connected` when it can send again.
    case notConnected

    /// The connection ended before the reply came, or the daemon broke the protocol.
    case disconnected(reason: String)

    /// The daemon answered with an error.
    case daemon(DaemonError)

    /// The daemon turned the connection away, such as for speaking another major version
    /// of the protocol.
    case refused(DaemonError)

    /// A daemon was started but never answered. `stderr` is what it wrote there, if
    /// anything; its log has the rest.
    case daemonNotStarted(executable: String, stderr: String)

    /// The socket couldn't be reached for a reason starting a daemon wouldn't fix, such as
    /// its directory's permissions.
    case unreachable(socket: String, reason: String)

    /// The request is larger than a frame can hold, such as a paste of over 4 MiB.
    case requestTooLarge(bytes: Int)
}

extension DaemonClientError: LocalizedError {
    /// The error in words for people, to show in the app.
    public var errorDescription: String? {
        switch self {
        case .notConnected:
            "shoji isn't connected to its daemon."
        case .disconnected(let reason):
            "The connection to the shoji daemon was lost: \(reason)."
        case .daemon(let error), .refused(let error):
            error.message
        case .daemonNotStarted(let executable, let stderr):
            stderr.isEmpty
                ? "The shoji daemon (\(executable)) didn't start."
                : "The shoji daemon (\(executable)) didn't start: \(stderr)"
        case .unreachable(let socket, let reason):
            "Can't reach the shoji daemon at \(socket): \(reason)."
        case .requestTooLarge(let bytes):
            "That's too much to send at once (\(bytes) bytes)."
        }
    }
}
