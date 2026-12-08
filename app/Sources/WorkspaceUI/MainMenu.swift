import AppKit

/// The app's menu bar.
///
/// Every app command lives in a menu, so it's discoverable and can be remapped in System
/// Settings. See docs/swift/appkit-ui.md.
public enum MainMenu {
    /// Builds the menu bar for an app named `appName`.
    ///
    /// - Parameter appName: The name shown in items such as "Quit shoji".
    /// - Returns: A menu bar to assign to `NSApplication.mainMenu`.
    public static func make(appName: String) -> NSMenu {
        let menuBar = NSMenu()
        let appMenuItem = NSMenuItem()
        appMenuItem.submenu = appMenu(appName: appName)
        menuBar.addItem(appMenuItem)
        return menuBar
    }

    /// The standard application menu: About, Hide, Show All and Quit.
    private static func appMenu(appName: String) -> NSMenu {
        let menu = NSMenu(title: appName)
        menu.addItem(
            withTitle: "About \(appName)",
            action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
            keyEquivalent: ""
        )
        menu.addItem(.separator())
        menu.addItem(
            withTitle: "Hide \(appName)",
            action: #selector(NSApplication.hide(_:)),
            keyEquivalent: "h"
        )
        let hideOthers = menu.addItem(
            withTitle: "Hide Others",
            action: #selector(NSApplication.hideOtherApplications(_:)),
            keyEquivalent: "h"
        )
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        menu.addItem(
            withTitle: "Show All",
            action: #selector(NSApplication.unhideAllApplications(_:)),
            keyEquivalent: ""
        )
        menu.addItem(.separator())
        menu.addItem(
            withTitle: "Quit \(appName)",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        return menu
    }
}
