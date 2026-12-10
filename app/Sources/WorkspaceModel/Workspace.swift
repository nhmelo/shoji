import ShojiClient
import ShojiProtocol
import TerminalRendering

/// Identifies a session. The daemon assigns it and never reuses it while it runs.
public struct SessionID: Hashable, Sendable {
    /// The daemon's number for the session.
    public let rawValue: UInt64

    /// Wraps the daemon's number for a session.
    public init(_ rawValue: UInt64) {
        self.rawValue = rawValue
    }
}

/// Identifies a pane. The daemon assigns it and never reuses it while it runs.
public struct PaneID: Hashable, Sendable {
    /// The daemon's number for the pane.
    public let rawValue: UInt64

    /// Wraps the daemon's number for a pane.
    public init(_ rawValue: UInt64) {
        self.rawValue = rawValue
    }
}

/// A session as the daemon last described it.
public struct Session: Hashable, Sendable, Identifiable {
    /// Which session it is.
    public let id: SessionID
    /// Its name, unique among the daemon's sessions.
    public var name: String
    /// Its panes, in the order the daemon lists them. Never empty: a session ends with
    /// its last pane.
    public var panes: [Pane]

    init(_ wire: WireSession) {
        id = SessionID(wire.id)
        name = wire.name
        panes = wire.panes.map(Pane.init)
    }
}

/// A pane as the daemon last described it.
public struct Pane: Hashable, Sendable, Identifiable {
    /// Which pane it is.
    public let id: PaneID
    /// Its screen's rows and columns.
    public var size: GridSize
    /// The title its program set, or `nil` if it set none.
    public var title: String?
    /// How its program ended, or `nil` while it runs.
    public var exitStatus: ExitStatus?
    /// The name of a job its program started that runs in the foreground, such as `vim`
    /// started from a shell, or `nil` for none. It changes without the daemon saying so,
    /// so it's as of the last time the sessions were listed.
    public var foregroundJob: String?
    /// Whether the pane failed: the daemon stopped it on a bug of its own, ending its
    /// program. It stays listed so the failure can be seen.
    public var failed: Bool

    init(_ wire: WirePane) {
        id = PaneID(wire.id)
        size = GridSize(wire.size)
        title = wire.title.isEmpty ? nil : wire.title
        exitStatus = wire.hasExitStatus ? ExitStatus(wire.exitStatus) : nil
        foregroundJob = wire.foregroundJob.isEmpty ? nil : wire.foregroundJob
        failed = wire.failed
    }
}

/// How a pane's program ended.
public enum ExitStatus: Hashable, Sendable {
    /// It exited with this code.
    case code(Int32)
    /// A signal ended it, with this number.
    case signal(Int32)
    /// It ended in a way this build doesn't know, which a newer daemon described.
    case unknown

    init(_ wire: WireExitStatus) {
        switch wire.status {
        case .code(let code): self = .code(code)
        case .signal(let signal): self = .signal(signal)
        case nil: self = .unknown
        }
    }
}

/// Whether the app has a daemon to mirror.
public enum ConnectionState: Equatable, Sendable {
    /// Connecting for the first time.
    case connecting
    /// Connected to this daemon; the workspace mirrors it.
    case connected(DaemonInfo)
    /// The daemon was lost or couldn't be reached, for this reason, and the client is
    /// trying again. The workspace shows what the daemon last said.
    case disconnected(DaemonClientError)
}

extension GridSize {
    init(_ wire: WireGridSize) {
        self.init(rows: Int(wire.rows), columns: Int(wire.columns))
    }

    var wire: WireGridSize {
        .with {
            $0.rows = UInt32(rows)
            $0.columns = UInt32(columns)
        }
    }
}
