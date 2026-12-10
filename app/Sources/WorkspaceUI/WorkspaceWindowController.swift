import AppKit
import Observation
import TerminalRendering
import WorkspaceModel

/// The window that shows the pane on show: its screen, its title, and what's wrong
/// when it can't be used.
///
/// When the store connects with no pane on show, the window opens one (see
/// ``WorkspaceStore/open()``). Closing the window, with ⌘W (File ▸ Close Pane) or its
/// close button, closes the pane on show instead, as Terminal closes a tab: the pane's
/// program ends, after asking if it's running a job such as `vim`, and the next running
/// pane is shown. The window closes once no pane is left.
final class WorkspaceWindowController: NSWindowController, NSWindowDelegate {
    private let store: WorkspaceStore
    private let renderer: SurfaceRenderer
    private let appBuildID: String
    private let problemLabel = NSTextField(wrappingLabelWithString: "")
    /// The rounded panel ``problemLabel`` sits in, over the pane's screen.
    private let problemPanel = NSView()
    private var observing: [Task<Void, Never>] = []
    /// Whether the pane on show is being closed. Once the last one is, this stays set,
    /// so no new pane is opened while the window closes.
    private var closingPane = false

    /// Creates the window, showing what `store` mirrors with `renderer`.
    init(store: WorkspaceStore, renderer: SurfaceRenderer, appBuildID: String) {
        self.store = store
        self.renderer = renderer
        self.appBuildID = appBuildID
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 500),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false)
        window.title = "shoji"
        window.tabbingMode = .disallowed
        super.init(window: window)
        window.delegate = self

        let terminal = TerminalView(renderer: renderer, store: store)
        window.contentView = terminal
        window.initialFirstResponder = terminal
        problemLabel.alignment = .center
        problemLabel.translatesAutoresizingMaskIntoConstraints = false
        problemPanel.isHidden = true
        problemPanel.wantsLayer = true
        problemPanel.layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
        problemPanel.layer?.cornerRadius = 10
        problemPanel.layer?.borderWidth = 1
        problemPanel.layer?.borderColor = NSColor.separatorColor.cgColor
        problemPanel.translatesAutoresizingMaskIntoConstraints = false
        problemPanel.addSubview(problemLabel)
        terminal.addSubview(problemPanel)
        NSLayoutConstraint.activate([
            problemLabel.leadingAnchor.constraint(
                equalTo: problemPanel.leadingAnchor, constant: 20),
            problemLabel.trailingAnchor.constraint(
                equalTo: problemPanel.trailingAnchor, constant: -20),
            problemLabel.topAnchor.constraint(equalTo: problemPanel.topAnchor, constant: 14),
            problemLabel.bottomAnchor.constraint(equalTo: problemPanel.bottomAnchor, constant: -14),
            problemPanel.centerXAnchor.constraint(equalTo: terminal.centerXAnchor),
            problemPanel.centerYAnchor.constraint(equalTo: terminal.centerYAnchor),
            problemPanel.widthAnchor.constraint(
                lessThanOrEqualTo: terminal.widthAnchor, multiplier: 0.8),
        ])
        window.center()
        observe()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WorkspaceWindowController isn't loaded from archives")
    }

    isolated deinit {
        for task in observing { task.cancel() }
    }

    /// Follows the store: draws each new screen and scroll position, tells the store when
    /// it was drawn, keeps the title and status current, and says when input was refused.
    private func observe() {
        let store = store
        renderer.frameDrawn = { store.screenDrawn() }
        observing.append(
            Task { [renderer] in
                var shown: Int?
                for await screen in Observations({ store.screen }) {
                    guard let screen else { continue }
                    // A new offset alone only moves what's drawn.
                    if screen.snapshotID != shown {
                        renderer.show(screen.snapshot)
                        shown = screen.snapshotID
                    }
                    renderer.scrollOffset = screen.offset * renderer.rowHeight
                    inputSignposter.emitEvent(
                        "Offset", "\(screen.offset, format: .fixed(precision: 2)) rows")
                }
            })
        observing.append(
            Task { [weak self] in
                for await (connection, pane) in Observations({
                    (store.connection, store.shownPane.flatMap(store.pane))
                }) {
                    self?.update(connection: connection, pane: pane)
                }
            })
        observing.append(
            Task { [weak self] in
                for await refused in Observations({ store.refusedInput }) {
                    guard let refused, let window = self?.window else { continue }
                    await NSAlert(error: refused).beginSheetModal(for: window)
                    store.dismissRefusedInput()
                }
            })
    }

    private func update(connection: ConnectionState, pane: Pane?) {
        let status = WorkspaceStatus(connection: connection, pane: pane, appBuildID: appBuildID)
        showProblem(status.problem)
        window?.subtitle = status.note ?? ""
        window?.title = pane?.title ?? "shoji"
        if case .connected = connection, store.shownPane == nil, !closingPane {
            Task {
                do {
                    try await store.open()
                } catch {
                    showProblem(error.localizedDescription)
                }
            }
        }
    }

    /// Closes the pane on show rather than the window; the window closes only when there's
    /// no pane on show.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard store.shownPane != nil else { return true }
        guard !closingPane else { return false }
        closingPane = true
        Task {
            if await closeShownPane(), store.shownPane == nil {
                window?.close()
            } else {
                closingPane = false
            }
        }
        return false
    }

    /// Closes the pane on show, after asking if a job runs in it, and returns whether it
    /// was closed.
    private func closeShownPane() async -> Bool {
        do {
            if let job = try await store.foregroundJobInShownPane() {
                guard await confirmEnding(job) else { return false }
            }
            try await store.closeShownPane()
            return true
        } catch {
            if let window { await NSAlert(error: error).beginSheetModal(for: window) }
            return false
        }
    }

    /// Asks whether to close the pane on show and end `job`, running in it.
    private func confirmEnding(_ job: String) async -> Bool {
        guard let window else { return false }
        let alert = NSAlert()
        alert.messageText = "Close this pane?"
        alert.informativeText = "\(job) is still running in it. Closing the pane ends it."
        alert.addButton(withTitle: "Close").hasDestructiveAction = true
        alert.addButton(withTitle: "Cancel")
        return await alert.beginSheetModal(for: window) == .alertFirstButtonReturn
    }

    /// Shows `problem` over the pane's screen, or hides the panel for `nil`.
    private func showProblem(_ problem: String?) {
        problemLabel.stringValue = problem ?? ""
        problemPanel.isHidden = problem == nil
    }
}
