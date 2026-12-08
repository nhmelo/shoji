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
