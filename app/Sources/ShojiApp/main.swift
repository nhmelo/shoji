// The app's entry point: creates the long-lived objects and wires them together. Feature
// logic belongs in the modules, never here. See docs/swift/modules-and-packages.md.

import AppKit
import Metal
import ShojiClient
import TerminalRendering
import WorkspaceModel
import WorkspaceUI

let bundle = Bundle.main
guard
    var endpoint = DaemonEndpoint.bundled(bundle),
    let buildID = bundle.object(forInfoDictionaryKey: "ShojiBuildID") as? String,
    let appName = bundle.object(forInfoDictionaryKey: "CFBundleName") as? String
else {
    fatalError("shoji runs from its app bundle: build and open it with `cargo xtask run`")
}
// A daemon of the app's own, away from the channel's sessions (docs/workflow/build.md).
if let directory = ProcessInfo.processInfo.environment["SHOJI_DAEMON_DIR"] {
    endpoint = .isolated(in: URL(filePath: directory), executable: endpoint.executable)
}
guard let device = MTLCreateSystemDefaultDevice() else {
    fatalError("shoji needs a Metal GPU")
}
let renderer: SurfaceRenderer
do {
    renderer = try SurfaceRenderer(
        device: device, shaderLibrary: device.makeDefaultLibrary(bundle: bundle),
        font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular))
} catch {
    fatalError("shoji's shaders didn't load: \(error)")
}
let client = DaemonClient(endpoint: endpoint, clientName: "app", buildID: buildID)
let store = WorkspaceStore(client: client)
let controller = AppController(store: store, renderer: renderer, appBuildID: buildID)

let app = NSApplication.shared
MainMenu.install(in: app, appName: appName)
app.delegate = controller
app.setActivationPolicy(.regular)
app.run()
