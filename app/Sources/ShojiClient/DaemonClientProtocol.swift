import ShojiProtocol

/// What the app needs of its connection to the daemon. ``DaemonClient`` is the real one;
/// tests of the app's model put a stand-in in its place.
public protocol DaemonClientProtocol: Sendable {
    /// What the daemon and attached panes do, in order. See ``DaemonEvents``.
    var events: DaemonEvents { get }

    /// Starts connecting, and keeps a connection from then on.
    func start() async

    /// Sends a request and waits for the daemon's answer.
    ///
    /// - Throws: ``DaemonClientError``: the daemon's refusal, or why the request
    ///   couldn't reach it.
    func send(_ body: WireRequest.OneOf_Body) async throws -> WireReply.OneOf_Result
}
