import Foundation

/// Which installation a daemon belongs to. Each channel has its own daemon, socket and
/// logs, so a development build never touches the daemon holding the user's real shells.
public enum Channel: String, Sendable, CaseIterable {
    /// Development builds.
    case dev
    /// Release builds.
    case release
}

/// Where a daemon listens, and how to start one when nothing answers there.
public struct DaemonEndpoint: Sendable, Equatable {
    /// The daemon's socket.
    public let socket: URL

    /// The daemon executable to start when nothing answers on ``socket``.
    public let executable: URL

    /// The arguments to start it with.
    public let arguments: [String]

    /// Creates an endpoint from its parts.
    public init(socket: URL, executable: URL, arguments: [String]) {
        self.socket = socket
        self.executable = executable
        self.arguments = arguments
    }

    /// The daemon of `channel`, listening in its usual place, the state directory
    /// `~/Library/Application Support/shoji/<channel>/`.
    ///
    /// This is the Swift twin of `DaemonPaths::for_channel` in the `shoji-protocol` crate,
    /// which the daemon and the CLI use; change both together.
    public static func channel(
        _ channel: Channel, executable: URL,
        home: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> DaemonEndpoint {
        let socket = home.appending(
            path: "Library/Application Support/shoji/\(channel.rawValue)/shojid.sock")
        return DaemonEndpoint(
            socket: socket, executable: executable, arguments: ["--channel", channel.rawValue])
    }

    /// A daemon of its own, keeping its lock and socket in `directory/state` and its logs
    /// in `directory/logs`, such as for a test.
    ///
    /// The socket's path must stay within macOS's limit of 103 bytes, so keep `directory`
    /// short.
    public static func isolated(in directory: URL, executable: URL) -> DaemonEndpoint {
        let state = directory.appending(path: "state")
        return DaemonEndpoint(
            socket: state.appending(path: "shojid.sock"),
            executable: executable,
            arguments: [
                "--state-dir", state.path,
                "--log-dir", directory.appending(path: "logs").path,
            ])
    }

    /// The daemon of the app `bundle`: its `Contents/Helpers/shojid`, on the channel the
    /// bundle was built for (`ShojiChannel` in its `Info.plist`).
    ///
    /// Returns `nil` for a bundle `cargo xtask build` didn't make, which has no channel.
    public static func bundled(_ bundle: Bundle) -> DaemonEndpoint? {
        guard
            let name = bundle.object(forInfoDictionaryKey: "ShojiChannel") as? String,
            let channel = Channel(rawValue: name)
        else { return nil }
        let executable = bundle.bundleURL.appending(path: "Contents/Helpers/shojid")
        return .channel(channel, executable: executable)
    }
}
