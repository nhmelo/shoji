import AppKit
import Testing

@testable import WorkspaceUI

struct MainMenuTests {
    @Test func quitIsInTheAppMenuWithCommandQ() throws {
        let appMenu = try #require(MainMenu.make(appName: "shoji").items.first?.submenu)
        let quit = try #require(
            appMenu.items.first { $0.action == #selector(NSApplication.terminate(_:)) }
        )

        #expect(quit.title == "Quit shoji")
        #expect(quit.keyEquivalent == "q")
        #expect(quit.keyEquivalentModifierMask == .command)
    }
}

extension MainMenuTests {
    /// The item in `menuBar` whose action is `action`.
    private func item(_ action: Selector, in menuBar: NSMenu) -> NSMenuItem? {
        menuBar.items.lazy.compactMap(\.submenu).flatMap(\.items).first { $0.action == action }
    }

    @Test func everyCommandHasItsMenuItemAndShortcut() throws {
        let menuBar = MainMenu.make(appName: "shoji")
        let expected: [(Selector, String, String, NSEvent.ModifierFlags)] = [
            (
                #selector(AppController.quitAndEndAllSessions(_:)), "Quit and End All Sessions",
                "q", [.command, .option]
            ),
            (#selector(AppController.newSession(_:)), "New Session", "n", .command),
            (#selector(NSWindow.performClose(_:)), "Close Pane", "w", .command),
            (#selector(NSText.paste(_:)), "Paste", "v", .command),
            (#selector(NSWindow.performMiniaturize(_:)), "Minimize", "m", .command),
            (
                #selector(NSWindow.toggleFullScreen(_:)), "Enter Full Screen", "f",
                [.command, .control]
            ),
        ]
        for (action, title, key, modifiers) in expected {
            let item = try #require(item(action, in: menuBar), "no item for \(action)")
            #expect(item.title == title)
            #expect(item.keyEquivalent == key && item.keyEquivalentModifierMask == modifiers)
        }
    }

    @Test func installingMakesTheWindowMenuTheAppsWindowsMenu() {
        let app = NSApplication.shared
        MainMenu.install(in: app, appName: "shoji")
        #expect(app.windowsMenu?.title == "Window")
        #expect(app.mainMenu?.items.last?.submenu === app.windowsMenu)
    }
}
