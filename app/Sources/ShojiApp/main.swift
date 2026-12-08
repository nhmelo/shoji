// The app's entry point: creates the long-lived objects and wires them together. Feature
// logic belongs in the modules, never here. See docs/swift/modules-and-packages.md.

import AppKit
import WorkspaceUI

let app = NSApplication.shared
// Falls back to "shoji" when run outside a bundle (for example with `swift run`).
let appName = Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "shoji"
app.mainMenu = MainMenu.make(appName: appName)
app.setActivationPolicy(.regular)
app.run()
