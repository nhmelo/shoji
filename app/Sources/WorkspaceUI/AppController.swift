import AppKit
import TerminalRendering
import WorkspaceModel

/// The app's delegate: opens the window, starts mirroring the daemon, and carries out
/// the app-wide menu commands (New Session, Quit and End All Sessions).
///
/// Quitting leaves the daemon and its sessions running, so reopening the app shows them
/// again; only Quit and End All Sessions ends them, and Close Pane ends one pane.
public final class AppController: NSObject, NSApplicationDelegate {
    private let store: WorkspaceStore
    private let windowController: WorkspaceWindowController

    /// Creates the app's controller.
    ///
    /// - Parameters:
    ///   - store: The mirror of the daemon. The controller starts it.
    ///   - renderer: Draws the pane on show.
    ///   - appBuildID: This app's build, to say when the daemon is a different one.
    public init(store: WorkspaceStore, renderer: SurfaceRenderer, appBuildID: String) {
        self.store = store
        windowController = WorkspaceWindowController(
            store: store, renderer: renderer, appBuildID: appBuildID)
    }

    /// Shows the window and starts mirroring the daemon.
    public func applicationDidFinishLaunching(_ notification: Notification) {
        windowController.showWindow(nil)
        Task { await store.start() }
    }

    /// Quits with the window, which closes once no pane is left to show.
    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    /// Starts a session and shows it.
    @objc func newSession(_ sender: Any?) {
        Task {
            do {
                try await store.openNewSession()
            } catch {
                await report(error)
            }
        }
    }

    /// Tells the user about `error` in a sheet on the window, leaving the rest of the app
    /// usable.
    private func report(_ error: any Error) async {
        guard let window = windowController.window else { return }
        await NSAlert(error: error).beginSheetModal(for: window)
    }

    /// Ends every session, then quits.
    @objc func quitAndEndAllSessions(_ sender: Any?) {
        Task {
            do {
                try await store.killAllSessions()
                NSApp.terminate(sender)
            } catch {
                await report(error)
            }
        }
    }
}
