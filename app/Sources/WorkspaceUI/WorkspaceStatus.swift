import ShojiClient
import WorkspaceModel

/// What the window says beyond the pane's screen: a problem that stops the pane
/// working, shown over it, and a note for the window's subtitle.
struct WorkspaceStatus: Equatable {
    /// Why the pane can't be used, or `nil` when it can.
    var problem: String?
    /// Something worth knowing that doesn't stop anything, or `nil`.
    var note: String?

    /// The status for a store in `connection`, showing `pane`, in an app of build
    /// `appBuildID`.
    init(connection: ConnectionState, pane: Pane?, appBuildID: String) {
        switch connection {
        case .connecting:
            break
        case .disconnected(.refused(let error)):
            problem = "The shoji daemon refused this app: \(error.message) It's a different build."
        case .disconnected(let error):
            problem = "\(error.localizedDescription) Trying again…"
        case .connected(let daemon) where daemon.buildID != appBuildID:
            note = "The daemon is build \(daemon.buildID); this app is \(appBuildID)."
        case .connected:
            break
        }
        guard problem == nil, let exitStatus = pane?.exitStatus else { return }
        let ended =
            switch exitStatus {
            case .code(let code): "The program exited with code \(code)."
            case .signal(let signal): "The program was ended by signal \(signal)."
            case .unknown: "The program ended."
            }
        problem = "\(ended) Close the pane with ⌘W, or choose File ▸ New Session to start another."
    }
}
