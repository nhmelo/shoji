import AppKit

/// The app's menu bar.
///
/// Every app command lives in a menu, so it's discoverable and can be remapped in System
/// Settings. See docs/swift/appkit-ui.md.
public enum MainMenu {
    /// Makes the menu bar of an app named `appName` the app's, with AppKit listing the
    /// app's windows in its Window menu.
    ///
    /// - Parameters:
    ///   - app: The app to give the menu bar.
    ///   - appName: The name shown in items such as "Quit shoji".
    public static func install(in app: NSApplication, appName: String) {
        let windowMenu = windowMenu()
        app.mainMenu = make(appName: appName, windowMenu: windowMenu)
        app.windowsMenu = windowMenu
    }

    /// The menu bar for an app named `appName`, ending with `windowMenu`.
    static func make(appName: String, windowMenu: NSMenu = windowMenu()) -> NSMenu {
        let menuBar = NSMenu()
        for menu in [appMenu(appName: appName), fileMenu(), editMenu(), windowMenu] {
            let item = NSMenuItem()
            item.submenu = menu
            menuBar.addItem(item)
        }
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
        let quitAndEnd = menu.addItem(
            withTitle: "Quit and End All Sessions",
            action: #selector(AppController.quitAndEndAllSessions(_:)),
            keyEquivalent: "q"
        )
        quitAndEnd.keyEquivalentModifierMask = [.command, .option]
        return menu
    }

    /// File: New Session, and Close Pane, which closes the window as its close button
    /// does (see ``WorkspaceWindowController``).
    private static func fileMenu() -> NSMenu {
        let menu = NSMenu(title: "File")
        menu.addItem(
            withTitle: "New Session",
            action: #selector(AppController.newSession(_:)),
            keyEquivalent: "n"
        )
        menu.addItem(
            withTitle: "Close Pane",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        return menu
    }

    /// Edit: Paste, into the pane on show.
    private static func editMenu() -> NSMenu {
        let menu = NSMenu(title: "Edit")
        menu.addItem(
            withTitle: "Paste",
            action: #selector(NSText.paste(_:)),
            keyEquivalent: "v"
        )
        return menu
    }

    /// The standard Window menu: Minimize, Zoom, full screen and Bring All to Front.
    private static func windowMenu() -> NSMenu {
        let menu = NSMenu(title: "Window")
        menu.addItem(
            withTitle: "Minimize",
            action: #selector(NSWindow.performMiniaturize(_:)),
            keyEquivalent: "m"
        )
        menu.addItem(
            withTitle: "Zoom",
            action: #selector(NSWindow.performZoom(_:)),
            keyEquivalent: ""
        )
        let fullScreen = menu.addItem(
            withTitle: "Enter Full Screen",
            action: #selector(NSWindow.toggleFullScreen(_:)),
            keyEquivalent: "f"
        )
        fullScreen.keyEquivalentModifierMask = [.command, .control]
        menu.addItem(.separator())
        menu.addItem(
            withTitle: "Bring All to Front",
            action: #selector(NSApplication.arrangeInFront(_:)),
            keyEquivalent: ""
        )
        return menu
    }
}
